//! SSH-туннели — новое для Tauri-версии. Работают поверх уже открытой SSH-сессии:
//!
//!  - **local** (`ssh -L`): порт на этом компьютере → адрес, видимый с сервера.
//!    Пример: `127.0.0.1:3307` → `127.0.0.1:3306` (MySQL сервера без открытия порта наружу);
//!  - **remote** (`ssh -R`): порт на сервере → адрес, видимый с этого компьютера.
//!    Сервер должен разрешать проброс (`AllowTcpForwarding`, для внешних адресов — `GatewayPorts`);
//!  - **dynamic** (`ssh -D`): SOCKS5-прокси на этом компьютере, весь трафик — через сервер.
//!
//! По умолчанию всё слушает только `127.0.0.1`. Описания туннелей хранятся в SSH-профиле
//! (`ssh_save_tunnels`), туннели с `autoStart` поднимаются сразу после подключения.

use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use russh::client::{Handle, Msg};
use russh::Channel;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;

use super::ssh::{ClientHandler, SshState};
use crate::error::{AppError, AppResult};

pub const TUNNELS_EVENT: &str = "ssh:tunnels";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TunnelKind {
    Local,
    Remote,
    Dynamic,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelSpec {
    pub id: String,
    pub kind: TunnelKind,
    /// Где слушать: для local/dynamic — на этом компьютере, для remote — на сервере.
    #[serde(default = "loopback")]
    pub bind_host: String,
    /// 0 — выбрать свободный порт автоматически.
    pub bind_port: u16,
    /// Куда вести: для local — адрес с точки зрения сервера, для remote — с точки зрения
    /// этого компьютера. Для dynamic не используется.
    #[serde(default)]
    pub target_host: String,
    #[serde(default)]
    pub target_port: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    #[serde(default)]
    pub auto_start: bool,
}

fn loopback() -> String {
    "127.0.0.1".into()
}

impl TunnelSpec {
    pub fn validate(&self) -> AppResult<()> {
        let bad = |m: &str| Err(AppError::new("E_INVALID_INPUT", m));
        if self.id.trim().is_empty() {
            return bad("Нет идентификатора туннеля");
        }
        let host_ok = |h: &str| {
            !h.is_empty()
                && h.len() <= 253
                && h.chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '_'))
        };
        let bind = self.bind_host.trim();
        if self.kind != TunnelKind::Remote && bind != "localhost" && bind.parse::<IpAddr>().is_err()
        {
            return bad("Адрес для прослушивания — IP этого компьютера (обычно 127.0.0.1)");
        }
        if self.kind == TunnelKind::Remote && !bind.is_empty() && !host_ok(bind) {
            return bad("Некорректный адрес на сервере");
        }
        if self.kind != TunnelKind::Dynamic {
            if !host_ok(self.target_host.trim()) {
                return bad("Укажите адрес назначения");
            }
            if self.target_port == 0 {
                return bad("Укажите порт назначения");
            }
        }
        Ok(())
    }
}

// ── Статистика и статус ─────────────────────────────────────────────────────

#[derive(Default)]
pub struct Stats {
    active: AtomicU32,
    total: AtomicU64,
    sent: AtomicU64,
    received: AtomicU64,
    last_error: Mutex<Option<String>>,
}

impl Stats {
    fn error(&self, msg: impl Into<String>) {
        if let Ok(mut e) = self.last_error.lock() {
            *e = Some(msg.into());
        }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStatus {
    pub id: String,
    pub kind: TunnelKind,
    pub bind_host: String,
    /// Фактический порт (если просили 0 — выбранный системой или сервером).
    pub bound_port: u16,
    pub target_host: String,
    pub target_port: u16,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    pub active_connections: u32,
    pub total_connections: u64,
    pub bytes_sent: u64,
    pub bytes_received: u64,
    /// Последняя ошибка отдельного соединения (сам туннель при этом работает).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
    pub started_at: u64,
}

struct Running {
    spec: TunnelSpec,
    bound_port: u16,
    stats: Arc<Stats>,
    stop: watch::Sender<bool>,
    /// Цикл приёма локального слушателя (-L/-D). Остановка его дожидается: только
    /// тогда порт гарантированно закрыт и его можно сразу занять снова.
    accept_task: Option<tauri::async_runtime::JoinHandle<()>>,
    started_at: u64,
}

impl Running {
    fn status(&self) -> TunnelStatus {
        TunnelStatus {
            id: self.spec.id.clone(),
            kind: self.spec.kind,
            bind_host: self.spec.bind_host.clone(),
            bound_port: self.bound_port,
            target_host: self.spec.target_host.clone(),
            target_port: self.spec.target_port,
            label: self.spec.label.clone(),
            active_connections: self.stats.active.load(Ordering::Relaxed),
            total_connections: self.stats.total.load(Ordering::Relaxed),
            bytes_sent: self.stats.sent.load(Ordering::Relaxed),
            bytes_received: self.stats.received.load(Ordering::Relaxed),
            last_error: self.stats.last_error.lock().ok().and_then(|e| e.clone()),
            started_at: self.started_at,
        }
    }
}

#[derive(Clone)]
pub struct Route {
    target_host: String,
    target_port: u16,
    stats: Arc<Stats>,
    stop: watch::Receiver<bool>,
}

/// Туннели одной SSH-сессии (живут в `SessionEntry`, обработчик клиента видит маршруты -R).
#[derive(Default)]
pub struct SessionTunnels {
    running: Mutex<HashMap<String, Running>>,
    /// Удалённые пробросы: порт на сервере → куда вести входящие соединения.
    routes: Mutex<HashMap<u32, Route>>,
}

type SshHandle = Arc<Handle<ClientHandler>>;

impl SessionTunnels {
    pub fn list(&self) -> Vec<TunnelStatus> {
        let mut v: Vec<TunnelStatus> = self
            .running
            .lock()
            .map(|m| m.values().map(Running::status).collect())
            .unwrap_or_default();
        v.sort_by_key(|s| s.started_at);
        v
    }

    pub fn route(&self, server_port: u32) -> Option<Route> {
        self.routes.lock().ok()?.get(&server_port).cloned()
    }

    pub async fn start(&self, handle: SshHandle, spec: TunnelSpec) -> AppResult<TunnelStatus> {
        spec.validate()?;
        if self
            .running
            .lock()
            .map(|m| m.contains_key(&spec.id))
            .unwrap_or(false)
        {
            return Err(AppError::new("E_BUSY", "Туннель уже запущен"));
        }
        let stats = Arc::new(Stats::default());
        let (stop, stop_rx) = watch::channel(false);
        let mut accept_task = None;
        let bound_port = match spec.kind {
            TunnelKind::Local | TunnelKind::Dynamic => {
                let listener = bind_local(&spec).await?;
                let port = listener
                    .local_addr()
                    .map(|a| a.port())
                    .unwrap_or(spec.bind_port);
                accept_task = Some(tauri::async_runtime::spawn(accept_loop(
                    listener,
                    handle,
                    spec.clone(),
                    stats.clone(),
                    stop_rx,
                )));
                port
            }
            TunnelKind::Remote => {
                let address = remote_bind(&spec);
                let route = Route {
                    target_host: spec.target_host.trim().to_string(),
                    target_port: spec.target_port,
                    stats: stats.clone(),
                    stop: stop_rx,
                };
                // Маршрут — до запроса: сервер может прислать соединение сразу после ответа.
                if spec.bind_port != 0 {
                    self.routes
                        .lock()
                        .map_err(|_| lock_err())?
                        .insert(u32::from(spec.bind_port), route.clone());
                }
                let granted = match handle
                    .tcpip_forward(address, u32::from(spec.bind_port))
                    .await
                {
                    Ok(p) => p,
                    Err(e) => {
                        if let Ok(mut r) = self.routes.lock() {
                            r.remove(&u32::from(spec.bind_port));
                        }
                        return Err(remote_error(&e, spec.bind_port));
                    }
                };
                let port = if granted == 0 {
                    u32::from(spec.bind_port)
                } else {
                    granted
                };
                if let Ok(mut r) = self.routes.lock() {
                    r.insert(port, route);
                }
                port as u16
            }
        };
        let running = Running {
            spec,
            bound_port,
            stats,
            stop,
            accept_task,
            started_at: super::ping::now_ms(),
        };
        let status = running.status();
        self.running
            .lock()
            .map_err(|_| lock_err())?
            .insert(status.id.clone(), running);
        Ok(status)
    }

    /// Остановить туннель: слушатель и все его соединения закрываются.
    pub async fn stop(&self, handle: Option<SshHandle>, id: &str) -> bool {
        let Some(r) = self.running.lock().ok().and_then(|mut m| m.remove(id)) else {
            return false;
        };
        let _ = r.stop.send(true);
        if let Some(task) = r.accept_task {
            // Цикл выходит сразу по сигналу; таймаут — страховка от зависания.
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), task).await;
        }
        if r.spec.kind == TunnelKind::Remote {
            if let Ok(mut routes) = self.routes.lock() {
                routes.remove(&u32::from(r.bound_port));
            }
            if let Some(h) = handle {
                let _ = h
                    .cancel_tcpip_forward(remote_bind(&r.spec), u32::from(r.bound_port))
                    .await;
            }
        }
        true
    }

    /// Сессия закрылась — гасим всё без обращения к серверу.
    pub fn stop_all(&self) {
        if let Ok(mut m) = self.running.lock() {
            for (_, r) in m.drain() {
                let _ = r.stop.send(true);
            }
        }
        if let Ok(mut r) = self.routes.lock() {
            r.clear();
        }
    }
}

fn lock_err() -> AppError {
    AppError::internal("lock")
}

fn remote_bind(spec: &TunnelSpec) -> String {
    let h = spec.bind_host.trim();
    if h.is_empty() {
        "127.0.0.1".into()
    } else {
        h.to_string()
    }
}

fn remote_error(e: &russh::Error, port: u16) -> AppError {
    match e {
        russh::Error::RequestDenied => AppError::new(
            "E_FORWARD_DENIED",
            format!(
                "Сервер отказал в пробросе порта {port}: порт занят или проброс запрещён \
                 (AllowTcpForwarding / GatewayPorts в sshd_config)"
            ),
        ),
        other => AppError::new("E_SSH", other.to_string()),
    }
}

async fn bind_local(spec: &TunnelSpec) -> AppResult<TcpListener> {
    let host = spec.bind_host.trim();
    let host = if host == "localhost" {
        "127.0.0.1"
    } else {
        host
    };
    TcpListener::bind((host, spec.bind_port))
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => AppError::new(
                "E_PORT_BUSY",
                format!(
                    "Порт {} на этом компьютере уже занят — выберите другой",
                    spec.bind_port
                ),
            ),
            std::io::ErrorKind::PermissionDenied => AppError::new(
                "E_PORT_DENIED",
                format!(
                    "Нет прав открыть порт {} — выберите порт выше 1024",
                    spec.bind_port
                ),
            ),
            std::io::ErrorKind::AddrNotAvailable => {
                AppError::new("E_ADDR", format!("Адреса {host} нет на этом компьютере"))
            }
            _ => AppError::new("E_IO", e.to_string()),
        })
}

// ── Перекачка данных ────────────────────────────────────────────────────────

async fn copy_counting<R, W>(mut r: R, mut w: W, counter: &AtomicU64)
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; 32 * 1024];
    loop {
        let n = match r.read(&mut buf).await {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        if w.write_all(&buf[..n]).await.is_err() {
            break;
        }
        counter.fetch_add(n as u64, Ordering::Relaxed);
    }
    let _ = w.shutdown().await;
}

/// Двунаправленная перекачка: `local` — сокет на этом компьютере, `remote` — SSH-канал.
async fn pipe<A, B>(local: A, remote: B, stats: Arc<Stats>, mut stop: watch::Receiver<bool>)
where
    A: AsyncRead + AsyncWrite + Unpin,
    B: AsyncRead + AsyncWrite + Unpin,
{
    stats.active.fetch_add(1, Ordering::Relaxed);
    stats.total.fetch_add(1, Ordering::Relaxed);
    let (lr, lw) = tokio::io::split(local);
    let (rr, rw) = tokio::io::split(remote);
    let both = async {
        tokio::join!(
            copy_counting(lr, rw, &stats.sent),
            copy_counting(rr, lw, &stats.received)
        )
    };
    tokio::select! {
        _ = both => {}
        _ = stop.wait_for(|v| *v) => {}
    }
    stats.active.fetch_sub(1, Ordering::Relaxed);
}

async fn accept_loop(
    listener: TcpListener,
    handle: SshHandle,
    spec: TunnelSpec,
    stats: Arc<Stats>,
    mut stop: watch::Receiver<bool>,
) {
    loop {
        let accepted = tokio::select! {
            _ = stop.wait_for(|v| *v) => break,
            a = listener.accept() => a,
        };
        let Ok((sock, peer)) = accepted else { continue };
        let _ = sock.set_nodelay(true);
        let (handle, spec, stats, stop) =
            (handle.clone(), spec.clone(), stats.clone(), stop.clone());
        tauri::async_runtime::spawn(async move {
            match spec.kind {
                TunnelKind::Dynamic => serve_socks(sock, peer, handle, stats, stop).await,
                _ => serve_local(sock, peer, handle, spec, stats, stop).await,
            }
        });
    }
}

async fn serve_local(
    sock: TcpStream,
    peer: SocketAddr,
    handle: SshHandle,
    spec: TunnelSpec,
    stats: Arc<Stats>,
    stop: watch::Receiver<bool>,
) {
    match handle
        .channel_open_direct_tcpip(
            spec.target_host.trim(),
            u32::from(spec.target_port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await
    {
        Ok(ch) => pipe(sock, ch.into_stream(), stats, stop).await,
        Err(e) => stats.error(format!(
            "Сервер не смог подключиться к {}:{} — {e}",
            spec.target_host.trim(),
            spec.target_port
        )),
    }
}

/// Входящее соединение удалённого проброса: сервер → этот компьютер → цель.
pub async fn serve_forwarded(channel: Channel<Msg>, route: Route) {
    match TcpStream::connect((route.target_host.as_str(), route.target_port)).await {
        Ok(sock) => {
            let _ = sock.set_nodelay(true);
            pipe(sock, channel.into_stream(), route.stats, route.stop).await
        }
        Err(e) => {
            route.stats.error(format!(
                "Не удалось подключиться к {}:{} на этом компьютере — {e}",
                route.target_host, route.target_port
            ));
            let _ = channel.close().await;
        }
    }
}

// ── SOCKS5 (RFC 1928): без аутентификации, только CONNECT ───────────────────

const SOCKS_OK: u8 = 0x00;
const SOCKS_FAIL: u8 = 0x01;
const SOCKS_CMD_UNSUPPORTED: u8 = 0x07;
const SOCKS_ATYP_UNSUPPORTED: u8 = 0x08;
const SOCKS_HOST_UNREACHABLE: u8 = 0x04;

async fn socks_reply<S: AsyncWrite + Unpin>(s: &mut S, code: u8) -> std::io::Result<()> {
    s.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

/// Рукопожатие SOCKS5 → (хост, порт) назначения. Ответ об успехе отправляет вызывающий.
pub async fn socks5_handshake<S>(s: &mut S) -> std::io::Result<(String, u16)>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    use std::io::{Error, ErrorKind};
    let mut head = [0u8; 2];
    s.read_exact(&mut head).await?;
    if head[0] != 5 {
        return Err(Error::new(ErrorKind::InvalidData, "not SOCKS5"));
    }
    let mut methods = vec![0u8; head[1] as usize];
    s.read_exact(&mut methods).await?;
    if !methods.contains(&0) {
        s.write_all(&[5, 0xFF]).await?;
        return Err(Error::new(
            ErrorKind::PermissionDenied,
            "no acceptable auth method",
        ));
    }
    s.write_all(&[5, 0]).await?;

    let mut req = [0u8; 4];
    s.read_exact(&mut req).await?;
    if req[1] != 1 {
        socks_reply(s, SOCKS_CMD_UNSUPPORTED).await?;
        return Err(Error::new(
            ErrorKind::Unsupported,
            "only CONNECT is supported",
        ));
    }
    let host = match req[3] {
        1 => {
            let mut a = [0u8; 4];
            s.read_exact(&mut a).await?;
            std::net::Ipv4Addr::from(a).to_string()
        }
        3 => {
            let mut len = [0u8; 1];
            s.read_exact(&mut len).await?;
            let mut name = vec![0u8; len[0] as usize];
            s.read_exact(&mut name).await?;
            String::from_utf8(name).map_err(|_| Error::new(ErrorKind::InvalidData, "bad domain"))?
        }
        4 => {
            let mut a = [0u8; 16];
            s.read_exact(&mut a).await?;
            std::net::Ipv6Addr::from(a).to_string()
        }
        _ => {
            socks_reply(s, SOCKS_ATYP_UNSUPPORTED).await?;
            return Err(Error::new(ErrorKind::Unsupported, "address type"));
        }
    };
    let mut port = [0u8; 2];
    s.read_exact(&mut port).await?;
    Ok((host, u16::from_be_bytes(port)))
}

async fn serve_socks(
    mut sock: TcpStream,
    peer: SocketAddr,
    handle: SshHandle,
    stats: Arc<Stats>,
    stop: watch::Receiver<bool>,
) {
    let (host, port) = match tokio::time::timeout(
        std::time::Duration::from_secs(15),
        socks5_handshake(&mut sock),
    )
    .await
    {
        Ok(Ok(t)) => t,
        Ok(Err(e)) => return stats.error(format!("SOCKS: {e}")),
        Err(_) => return,
    };
    match handle
        .channel_open_direct_tcpip(
            host.clone(),
            u32::from(port),
            peer.ip().to_string(),
            u32::from(peer.port()),
        )
        .await
    {
        Ok(ch) => {
            if socks_reply(&mut sock, SOCKS_OK).await.is_ok() {
                pipe(sock, ch.into_stream(), stats, stop).await;
            }
        }
        Err(e) => {
            let code = if matches!(e, russh::Error::ChannelOpenFailure(_)) {
                SOCKS_HOST_UNREACHABLE
            } else {
                SOCKS_FAIL
            };
            let _ = socks_reply(&mut sock, code).await;
            stats.error(format!("Сервер не смог подключиться к {host}:{port} — {e}"));
        }
    }
}

// ── Команды ─────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStartQuery {
    pub session_id: String,
    pub spec: TunnelSpec,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelStopQuery {
    pub session_id: String,
    pub tunnel_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelListQuery {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TunnelsChanged {
    pub session_id: String,
}

pub fn notify<R: Runtime>(app: &AppHandle<R>, session_id: &str) {
    let _ = app.emit(
        TUNNELS_EVENT,
        TunnelsChanged {
            session_id: session_id.to_string(),
        },
    );
}

async fn session_handle(
    state: &SshState,
    sid: &str,
) -> AppResult<(Arc<super::ssh::SessionEntry>, SshHandle)> {
    let entry = state
        .session(sid)
        .ok_or_else(|| AppError::new("E_NOT_CONNECTED", "SSH-сессия не подключена"))?;
    let handle = entry
        .handle
        .lock()
        .await
        .clone()
        .ok_or_else(|| AppError::new("E_NOT_CONNECTED", "SSH-сессия ещё подключается"))?;
    Ok((entry, handle))
}

#[tauri::command]
pub async fn ssh_tunnel_start<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SshState>,
    query: TunnelStartQuery,
) -> AppResult<TunnelStatus> {
    let (entry, handle) = session_handle(&state, &query.session_id).await?;
    let status = entry.tunnels.start(handle, query.spec).await?;
    notify(&app, &query.session_id);
    Ok(status)
}

#[tauri::command]
pub async fn ssh_tunnel_stop<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SshState>,
    query: TunnelStopQuery,
) -> AppResult<bool> {
    let Some(entry) = state.session(&query.session_id) else {
        return Ok(false);
    };
    let handle = entry.handle.lock().await.clone();
    let stopped = entry.tunnels.stop(handle, &query.tunnel_id).await;
    notify(&app, &query.session_id);
    Ok(stopped)
}

#[tauri::command]
pub fn ssh_tunnel_list(state: State<'_, SshState>, query: TunnelListQuery) -> Vec<TunnelStatus> {
    state
        .session(&query.session_id)
        .map(|e| e.tunnels.list())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(kind: TunnelKind) -> TunnelSpec {
        TunnelSpec {
            id: "t1".into(),
            kind,
            bind_host: "127.0.0.1".into(),
            bind_port: 0,
            target_host: "127.0.0.1".into(),
            target_port: 3306,
            label: None,
            auto_start: false,
        }
    }

    #[test]
    fn validation() {
        assert!(spec(TunnelKind::Local).validate().is_ok());
        assert!(spec(TunnelKind::Dynamic).validate().is_ok());
        let mut s = spec(TunnelKind::Local);
        s.bind_host = "my-pc".into();
        assert!(s.validate().is_err(), "local bind must be an IP");
        let mut s = spec(TunnelKind::Local);
        s.target_host = "evil host".into();
        assert!(s.validate().is_err());
        let mut s = spec(TunnelKind::Local);
        s.target_port = 0;
        assert!(s.validate().is_err());
        let mut s = spec(TunnelKind::Remote);
        s.bind_host = "".into();
        assert!(s.validate().is_ok(), "remote: empty = loopback on server");
        let mut s = spec(TunnelKind::Dynamic);
        s.target_host = "".into();
        s.target_port = 0;
        assert!(s.validate().is_ok());
    }

    #[tokio::test]
    async fn socks5_handshake_domain_ipv4_ipv6() {
        for (req, host) in [
            (
                vec![
                    5u8, 1, 0, 3, 11, b'e', b'x', b'a', b'm', b'p', b'l', b'e', b'.', b'c', b'o',
                    b'm', 0x01, 0xBB,
                ],
                "example.com",
            ),
            (vec![5, 1, 0, 1, 10, 0, 0, 7, 0x01, 0xBB], "10.0.0.7"),
            (
                {
                    let mut v = vec![5, 1, 0, 4];
                    v.extend(
                        "2001:db8::1"
                            .parse::<std::net::Ipv6Addr>()
                            .unwrap()
                            .octets(),
                    );
                    v.extend([0x01, 0xBB]);
                    v
                },
                "2001:db8::1",
            ),
        ] {
            let (mut client, mut server) = tokio::io::duplex(256);
            client.write_all(&[5, 2, 0, 2]).await.unwrap(); // методы: none, user/pass
            client.write_all(&req).await.unwrap();
            let (h, p) = socks5_handshake(&mut server).await.unwrap();
            assert_eq!((h.as_str(), p), (host, 443));
            let mut greet = [0u8; 2];
            client.read_exact(&mut greet).await.unwrap();
            assert_eq!(greet, [5, 0]);
        }
    }

    #[tokio::test]
    async fn socks5_rejects_bind_and_auth_only_clients() {
        let (mut client, mut server) = tokio::io::duplex(256);
        client
            .write_all(&[5, 1, 0, 5, 2, 0, 1, 1, 2, 3, 4, 0, 80])
            .await
            .unwrap();
        assert!(socks5_handshake(&mut server).await.is_err());
        let mut out = [0u8; 12];
        client.read_exact(&mut out).await.unwrap();
        assert_eq!(&out[..2], &[5, 0]);
        assert_eq!(out[3], SOCKS_CMD_UNSUPPORTED);

        let (mut client, mut server) = tokio::io::duplex(64);
        client.write_all(&[5, 1, 2]).await.unwrap(); // только логин/пароль
        assert!(socks5_handshake(&mut server).await.is_err());
        let mut out = [0u8; 2];
        client.read_exact(&mut out).await.unwrap();
        assert_eq!(out, [5, 0xFF]);
    }
}
