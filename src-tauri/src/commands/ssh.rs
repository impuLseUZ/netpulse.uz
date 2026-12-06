//! SSH-клиент — порт `services/ssh.ts` + `ipc/ssh.ts` (ssh2 → russh).
//!
//! Профили — `ssh-profiles.json`; пароль/passphrase и приватный ключ зашифрованы
//! (`secrets.rs`), во фронт уходит только публичная часть + `hasPassword`.
//! Сессия — отдельное SSH-соединение с shell-каналом (PTY xterm-256color); байты
//! PTY идут во фронт событием `ssh:data`, статус — `ssh:status`. SFTP открывается
//! вторым каналом на том же соединении (`sftp.rs`), как и в исходнике.
//!
//! Ключ сервера проверяется по схеме TOFU (`ssh-known-hosts.json`, запись на
//! `host:port`): первое подключение — фронт получает `ssh:hostkey` с fingerprint
//! и подтверждает его командой `ssh_hostkey_decision`; совпадение — без вопросов;
//! смена ключа — отказ с предупреждением о возможной подмене (MITM), если
//! пользователь явно не заменил ключ в том же диалоге. В исходнике (ssh2 по
//! умолчанию) ключ сервера не проверялся вовсе — это новая защита сверх переноса.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use russh::client::{self, Handle};
use russh::keys::{PrivateKeyWithHashAlg, PublicKeyOrCertificate};
use russh::{ChannelMsg, ChannelWriteHalf, Disconnect};
use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use super::tunnels::{self, SessionTunnels, TunnelSpec};
use crate::error::{AppError, AppResult};
use crate::secrets::Secrets;
use crate::store::JsonStore;

pub const DATA_EVENT: &str = "ssh:data";
pub const STATUS_EVENT: &str = "ssh:status";
pub const HOSTKEY_EVENT: &str = "ssh:hostkey";
/// Список профилей изменился на стороне бэкенда (например, определена ОС сервера).
pub const PROFILES_EVENT: &str = "ssh:profiles-changed";
/// Команда на сервере для определения ОС: константа, без пользовательского ввода.
const OS_PROBE_COMMAND: &str = "cat /etc/os-release 2>/dev/null || uname -s";
const OS_PROBE_TIMEOUT: Duration = Duration::from_secs(5);
const READY_TIMEOUT: Duration = Duration::from_secs(15);
const KEEPALIVE: Duration = Duration::from_secs(10);
/// Сколько ждём решения пользователя по ключу сервера.
const HOSTKEY_DECISION_TIMEOUT: Duration = Duration::from_secs(300);

// ─── Профили ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshAuthType {
    Password,
    Key,
}

/// Профиль из фронта (`SshProfile`): секреты открытым текстом, только в памяти.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshProfile {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: SshAuthType,
    pub password: Option<String>,
    pub private_key: Option<String>,
    pub note: Option<String>,
    pub last_connected_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredProfile {
    id: String,
    label: String,
    host: String,
    port: u16,
    username: String,
    auth_type: SshAuthType,
    #[serde(skip_serializing_if = "Option::is_none")]
    password_enc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    private_key_enc: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_connected_at: Option<u64>,
    /// ОС сервера (`ubuntu`, `debian`, `macos`…) — определяется после подключения.
    #[serde(skip_serializing_if = "Option::is_none")]
    os_id: Option<String>,
    /// Сохранённые SSH-туннели профиля (`tunnels.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    tunnels: Vec<TunnelSpec>,
}

/// То, что видит фронт (`SshProfilePublic`).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshProfilePublic {
    pub id: String,
    pub label: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    pub auth_type: SshAuthType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_connected_at: Option<u64>,
    pub has_password: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub os_id: Option<String>,
    pub tunnels: Vec<TunnelSpec>,
}

impl StoredProfile {
    fn public(&self) -> SshProfilePublic {
        SshProfilePublic {
            id: self.id.clone(),
            label: self.label.clone(),
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            auth_type: self.auth_type,
            note: self.note.clone(),
            last_connected_at: self.last_connected_at,
            has_password: self.password_enc.is_some() || self.private_key_enc.is_some(),
            os_id: self.os_id.clone(),
            tunnels: self.tunnels.clone(),
        }
    }
}

/// Профиль с расшифрованными секретами — только для connect.
struct DecryptedProfile {
    host: String,
    port: u16,
    username: String,
    auth_type: SshAuthType,
    password: Option<String>,
    private_key: Option<String>,
    tunnels: Vec<TunnelSpec>,
}

// ─── Состояние ──────────────────────────────────────────────────────────────

// ─── Ключи серверов (TOFU) ──────────────────────────────────────────────────

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct KnownHost {
    pub algorithm: String,
    /// "SHA256:..." — как в выводе `ssh-keygen -lf`.
    pub fingerprint: String,
    pub added_at: u64,
}

/// Доверенные ключи + ожидающие решения пользователя (по sessionId).
pub struct HostKeys {
    store: JsonStore<HashMap<String, KnownHost>>,
    pending: Mutex<HashMap<String, tokio::sync::oneshot::Sender<bool>>>,
}

impl HostKeys {
    fn new(path: std::path::PathBuf) -> Self {
        Self {
            store: JsonStore::new(path),
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// Отменить ожидание (сессию закрыли, пока висел диалог) — равносильно «нет».
    fn drop_pending(&self, session_id: &str) {
        if let Ok(mut p) = self.pending.lock() {
            p.remove(session_id);
        }
    }
}

pub fn host_id(host: &str, port: u16) -> String {
    format!("{}:{port}", host.trim().to_lowercase())
}

/// Запрос подтверждения ключа во фронт.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshHostKeyEvent {
    pub session_id: String,
    pub host: String,
    pub port: u16,
    pub algorithm: String,
    pub fingerprint: String,
    /// Заполнено, если для хоста уже сохранён ДРУГОЙ ключ (возможная подмена).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub previous_fingerprint: Option<String>,
}

type AskFn = Arc<dyn Fn(SshHostKeyEvent) + Send + Sync>;

pub struct ClientHandler {
    session_id: String,
    host: String,
    port: u16,
    hostkeys: Arc<HostKeys>,
    ask: AskFn,
    /// Пока висит диалог, таймаут подключения не тикает.
    prompting: Arc<AtomicBool>,
    /// Почему ключ отвергнут — для понятного текста ошибки.
    rejection: Arc<Mutex<Option<String>>>,
    /// Маршруты удалённых пробросов (-R) этой сессии.
    tunnels: Arc<SessionTunnels>,
}

impl ClientHandler {
    fn reject(&self, msg: String) -> bool {
        if let Ok(mut r) = self.rejection.lock() {
            *r = Some(msg);
        }
        false
    }

    async fn ask_user(&self, ev: SshHostKeyEvent) -> bool {
        let (tx, rx) = tokio::sync::oneshot::channel();
        if let Ok(mut p) = self.hostkeys.pending.lock() {
            p.insert(self.session_id.clone(), tx);
        }
        self.prompting.store(true, Ordering::Relaxed);
        (self.ask)(ev);
        let answer = tokio::time::timeout(HOSTKEY_DECISION_TIMEOUT, rx).await;
        self.prompting.store(false, Ordering::Relaxed);
        self.hostkeys.drop_pending(&self.session_id);
        matches!(answer, Ok(Ok(true)))
    }
}

impl client::Handler for ClientHandler {
    type Error = russh::Error;

    async fn check_server_key(
        &mut self,
        server_key: &PublicKeyOrCertificate,
    ) -> Result<bool, Self::Error> {
        let key = match server_key {
            PublicKeyOrCertificate::PublicKey { key, .. } => key.clone(),
            PublicKeyOrCertificate::Certificate(cert) => {
                russh::keys::PublicKey::from(cert.public_key().clone())
            }
        };
        let algorithm = key.algorithm().as_str().to_string();
        let fingerprint = key.fingerprint(russh::keys::HashAlg::Sha256).to_string();
        let id = host_id(&self.host, self.port);
        let known = self.hostkeys.store.read().get(&id).cloned();

        let previous = match known {
            Some(k) if k.fingerprint == fingerprint => return Ok(true),
            Some(k) => Some(k.fingerprint),
            None => None,
        };
        let changed = previous.is_some();
        let ev = SshHostKeyEvent {
            session_id: self.session_id.clone(),
            host: self.host.clone(),
            port: self.port,
            algorithm: algorithm.clone(),
            fingerprint: fingerprint.clone(),
            previous_fingerprint: previous.clone(),
        };
        if !self.ask_user(ev).await {
            return Ok(self.reject(match previous {
                Some(old) => format!(
                    "Ключ сервера изменился — возможна подмена сервера (MITM). Сохранённый: {old}, получен: {fingerprint}. \
                     Подключение отменено; если ключ сменили намеренно, подтвердите новый ключ при следующем подключении."
                ),
                None => "Подключение отменено: ключ сервера не подтверждён".into(),
            }));
        }
        let entry = KnownHost {
            algorithm,
            fingerprint,
            added_at: super::ping::now_ms(),
        };
        let _ = self.hostkeys.store.update(|m| {
            m.insert(id, entry);
            Ok(())
        });
        if changed {
            eprintln!(
                "[ssh] host key for {}:{} replaced by user decision",
                self.host, self.port
            );
        }
        Ok(true)
    }

    /// Сервер прислал соединение на удалённо проброшенный порт (`ssh -R`).
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<client::Msg>,
        _connected_address: &str,
        connected_port: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> Result<(), Self::Error> {
        match self.tunnels.route(connected_port) {
            Some(route) => {
                reply.accept().await;
                // Не блокируем цикл сессии: перекачка — отдельной задачей.
                tauri::async_runtime::spawn(tunnels::serve_forwarded(channel, route));
            }
            None => reply.reject(russh::ChannelOpenFailure::ConnectFailed).await,
        }
        Ok(())
    }
}

/// Активная сессия. Поля заполняются по мере установления соединения.
pub struct SessionEntry {
    cancelled: AtomicBool,
    pub(crate) handle: tokio::sync::Mutex<Option<Arc<Handle<ClientHandler>>>>,
    writer: tokio::sync::Mutex<Option<ChannelWriteHalf<client::Msg>>>,
    pub(crate) sftp: tokio::sync::Mutex<Option<Arc<SftpSession>>>,
    pub(crate) tunnels: Arc<SessionTunnels>,
}

pub struct SshState {
    profiles: JsonStore<Vec<StoredProfile>>,
    sessions: Mutex<HashMap<String, Arc<SessionEntry>>>,
    hostkeys: Arc<HostKeys>,
}

impl SshState {
    pub fn new(profiles_path: std::path::PathBuf, known_hosts_path: std::path::PathBuf) -> Self {
        Self {
            profiles: JsonStore::new(profiles_path),
            sessions: Mutex::new(HashMap::new()),
            hostkeys: Arc::new(HostKeys::new(known_hosts_path)),
        }
    }

    pub(crate) fn session(&self, id: &str) -> Option<Arc<SessionEntry>> {
        self.sessions.lock().ok().and_then(|m| m.get(id).cloned())
    }

    /// Снимает сессию из реестра, только если это всё ещё она (защита от повторного id).
    fn remove_if_same(&self, id: &str, entry: &Arc<SessionEntry>) {
        if let Ok(mut m) = self.sessions.lock() {
            if m.get(id).is_some_and(|e| Arc::ptr_eq(e, entry)) {
                m.remove(id);
            }
        }
    }

    fn decrypted(&self, id: &str, secrets: &Secrets) -> AppResult<Option<DecryptedProfile>> {
        let Some(p) = self.profiles.read().into_iter().find(|p| p.id == id) else {
            return Ok(None);
        };
        let dec = |v: &Option<String>| v.as_deref().map(|s| secrets.decrypt(s)).transpose();
        Ok(Some(DecryptedProfile {
            password: dec(&p.password_enc)?,
            private_key: dec(&p.private_key_enc)?,
            host: p.host,
            port: p.port,
            username: p.username,
            auth_type: p.auth_type,
            tunnels: p.tunnels,
        }))
    }

    /// Закрыть сессию: shell-канал, SFTP и само соединение. Цикл чтения увидит
    /// закрытие и отправит `disconnected` — как `stream.on('close')` в исходнике.
    pub async fn disconnect(&self, id: &str) {
        // Закрыли, пока висел диалог ключа сервера — это «не доверять».
        self.hostkeys.drop_pending(id);
        let entry = self.sessions.lock().ok().and_then(|mut m| m.remove(id));
        let Some(entry) = entry else { return };
        entry.cancelled.store(true, Ordering::Relaxed);
        entry.tunnels.stop_all();
        let sftp = entry.sftp.lock().await.take();
        if let Some(sftp) = sftp {
            let _ = sftp.close().await;
        }
        let writer = entry.writer.lock().await.take();
        if let Some(w) = writer {
            let _ = w.close().await;
        }
        let handle = entry.handle.lock().await.take();
        if let Some(h) = handle {
            let _ = h.disconnect(Disconnect::ByApplication, "", "en").await;
        }
    }
}

// ─── События ────────────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SshSessionStatus {
    Connecting,
    Connected,
    Disconnected,
    Error,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshStatusEvent {
    pub session_id: String,
    pub status: SshSessionStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshDataEvent {
    pub session_id: String,
    pub data: String,
}

fn emit_status<R: Runtime>(
    app: &AppHandle<R>,
    sid: &str,
    status: SshSessionStatus,
    error: Option<String>,
) {
    let _ = app.emit(
        STATUS_EVENT,
        SshStatusEvent {
            session_id: sid.to_string(),
            status,
            error,
        },
    );
}

/// Потоковый UTF-8: многобайтный символ на стыке пакетов не превращается в «�».
#[derive(Default)]
pub struct Utf8Stream {
    pending: Vec<u8>,
}

impl Utf8Stream {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.pending.extend_from_slice(bytes);
        let mut out = String::new();
        loop {
            match std::str::from_utf8(&self.pending) {
                Ok(s) => {
                    out.push_str(s);
                    self.pending.clear();
                    return out;
                }
                Err(e) => {
                    let valid = e.valid_up_to();
                    out.push_str(std::str::from_utf8(&self.pending[..valid]).unwrap_or_default());
                    match e.error_len() {
                        // Незавершённая последовательность в конце — ждём продолжения.
                        None => {
                            self.pending.drain(..valid);
                            return out;
                        }
                        // Битые байты — заменяем, как lossy-декодер.
                        Some(n) => {
                            out.push('\u{FFFD}');
                            self.pending.drain(..valid + n);
                        }
                    }
                }
            }
        }
    }
}

// ─── Подключение ────────────────────────────────────────────────────────────

fn auth_failed() -> String {
    "Аутентификация не удалась: неверный пароль, ключ или имя пользователя".into()
}

fn connect_error(e: &russh::Error) -> String {
    match e {
        russh::Error::IO(io) if io.kind() == std::io::ErrorKind::ConnectionRefused => {
            "Соединение отклонено (порт закрыт?)".into()
        }
        russh::Error::IO(io) => format!("Ошибка соединения: {io}"),
        other => other.to_string(),
    }
}

/// TCP + рукопожатие (с проверкой ключа сервера) + аутентификация.
async fn establish(
    p: &DecryptedProfile,
    handler: ClientHandler,
    password: Option<String>,
    private_key: Option<String>,
) -> Result<Handle<ClientHandler>, String> {
    let config = Arc::new(client::Config {
        keepalive_interval: Some(KEEPALIVE),
        inactivity_timeout: None,
        ..Default::default()
    });
    let rejection = handler.rejection.clone();
    let mut handle = client::connect(config, (p.host.as_str(), p.port), handler)
        .await
        .map_err(
            |e| match (&e, rejection.lock().ok().and_then(|mut r| r.take())) {
                (russh::Error::UnknownKey, Some(reason)) => reason,
                _ => connect_error(&e),
            },
        )?;

    let user = p.username.clone();
    let result = match (p.auth_type, private_key) {
        // Для ключа поле password — passphrase.
        (SshAuthType::Key, Some(key_text)) => {
            let key = russh::keys::decode_secret_key(&key_text, password.as_deref())
                .map_err(|e| format!("Не удалось прочитать приватный ключ: {e}"))?;
            let hash = handle
                .best_supported_rsa_hash()
                .await
                .map_err(|e| connect_error(&e))?
                .flatten();
            handle
                .authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash))
                .await
        }
        _ => match password {
            Some(pw) => handle.authenticate_password(user, pw).await,
            None => handle.authenticate_none(user).await,
        },
    }
    .map_err(|e| connect_error(&e))?;

    if !result.success() {
        return Err(auth_failed());
    }
    Ok(handle)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConnectQuery {
    pub session_id: String,
    pub profile_id: String,
    pub password: Option<String>,
    pub private_key: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArg {
    pub session_id: String,
}

#[derive(Debug, Deserialize)]
pub struct IdArg {
    pub id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshInputQuery {
    pub session_id: String,
    pub data: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshResizeQuery {
    pub session_id: String,
    pub cols: u32,
    pub rows: u32,
}

async fn run_session<R: Runtime>(
    app: AppHandle<R>,
    sid: String,
    profile_id: String,
    entry: Arc<SessionEntry>,
    p: DecryptedProfile,
    password: Option<String>,
    private_key: Option<String>,
) {
    let state = app.state::<SshState>();
    let fail = |msg: String| {
        emit_status(&app, &sid, SshSessionStatus::Error, Some(msg));
        state.remove_if_same(&sid, &entry);
    };

    let prompting = Arc::new(AtomicBool::new(false));
    let ask_app = app.clone();
    let handler = ClientHandler {
        session_id: sid.clone(),
        host: p.host.clone(),
        port: p.port,
        hostkeys: state.hostkeys.clone(),
        ask: Arc::new(move |ev: SshHostKeyEvent| {
            let _ = ask_app.emit(HOSTKEY_EVENT, ev);
        }),
        prompting: prompting.clone(),
        rejection: Arc::new(Mutex::new(None)),
        tunnels: entry.tunnels.clone(),
    };

    // Таймаут 15 с (readyTimeout ssh2), но время в диалоге ключа сервера не считается.
    let est = establish(&p, handler, password, private_key);
    tokio::pin!(est);
    let tick = Duration::from_millis(200);
    let mut waited = Duration::ZERO;
    let outcome = loop {
        tokio::select! {
            r = &mut est => break Some(r),
            _ = tokio::time::sleep(tick) => {
                if !prompting.load(Ordering::Relaxed) {
                    waited += tick;
                    if waited >= READY_TIMEOUT {
                        break None;
                    }
                }
            }
        }
    };
    let handle = match outcome {
        Some(Ok(h)) => Arc::new(h),
        Some(Err(msg)) => return fail(msg),
        None => return fail("Таймаут подключения (15 с)".into()),
    };
    if entry.cancelled.load(Ordering::Relaxed) {
        let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
        emit_status(&app, &sid, SshSessionStatus::Disconnected, None);
        return;
    }

    let shell = async {
        let ch = handle.channel_open_session().await?;
        ch.request_pty(false, "xterm-256color", 80, 24, 0, 0, &[])
            .await?;
        ch.request_shell(false).await?;
        Ok::<_, russh::Error>(ch)
    };
    let channel = match shell.await {
        Ok(ch) => ch,
        Err(e) => {
            let _ = handle.disconnect(Disconnect::ByApplication, "", "en").await;
            return fail(e.to_string());
        }
    };
    let (mut reader, writer) = channel.split();
    *entry.writer.lock().await = Some(writer);
    *entry.handle.lock().await = Some(handle.clone());
    emit_status(&app, &sid, SshSessionStatus::Connected, None);

    // Туннели профиля с автозапуском. Ошибка одного не мешает остальным и сессии.
    let auto: Vec<TunnelSpec> = p.tunnels.iter().filter(|t| t.auto_start).cloned().collect();
    if !auto.is_empty() {
        for spec in auto {
            let id = spec.id.clone();
            if let Err(e) = entry.tunnels.start(handle.clone(), spec).await {
                eprintln!("[ssh] tunnel {id} autostart failed: {}", e.message);
                let _ = app.emit(
                    tunnels::TUNNELS_EVENT,
                    serde_json::json!({ "sessionId": sid, "tunnelId": id, "error": e.message }),
                );
            }
        }
        tunnels::notify(&app, &sid);
    }

    // lastConnectedAt в профиле.
    let now = super::ping::now_ms();
    let _ = state.profiles.update(|list| {
        if let Some(p) = list.iter_mut().find(|p| p.id == profile_id) {
            p.last_connected_at = Some(now);
        }
        Ok(())
    });

    // ОС сервера для логотипа в списке хостов — отдельным каналом, не мешая терминалу.
    if let Some(h) = entry.handle.lock().await.clone() {
        let (app, profile_id) = (app.clone(), profile_id.clone());
        tauri::async_runtime::spawn(async move {
            if let Some(os) = detect_os(&h).await {
                let state = app.state::<SshState>();
                let changed = state
                    .profiles
                    .update(|list| {
                        Ok(match list.iter_mut().find(|p| p.id == profile_id) {
                            Some(p) if p.os_id.as_deref() != Some(os.as_str()) => {
                                p.os_id = Some(os);
                                true
                            }
                            _ => false,
                        })
                    })
                    .unwrap_or(false);
                if changed {
                    let _ = app.emit(PROFILES_EVENT, ());
                }
            }
        });
    }

    let mut out = Utf8Stream::default();
    let mut err = Utf8Stream::default();
    while let Some(msg) = reader.wait().await {
        let text = match msg {
            ChannelMsg::Data { data } => out.push(&data),
            ChannelMsg::ExtendedData { data, .. } => err.push(&data),
            ChannelMsg::Close => break,
            _ => continue,
        };
        if !text.is_empty() {
            let _ = app.emit(
                DATA_EVENT,
                SshDataEvent {
                    session_id: sid.clone(),
                    data: text,
                },
            );
        }
    }

    entry.tunnels.stop_all();
    emit_status(&app, &sid, SshSessionStatus::Disconnected, None);
    if let Some(sftp) = entry.sftp.lock().await.take() {
        let _ = sftp.close().await;
    }
    state.remove_if_same(&sid, &entry);
}

// ─── Определение ОС сервера ─────────────────────────────────────────────────

/// Идентификаторы, для которых во фронте есть логотип (`src/lib/osLogos.ts`).
const KNOWN_OS: &[&str] = &[
    "ubuntu",
    "kubuntu",
    "debian",
    "centos",
    "fedora",
    "arch",
    "alpine",
    "rhel",
    "rocky",
    "almalinux",
    "opensuse",
    "sles",
    "linuxmint",
    "manjaro",
    "kali",
    "raspbian",
    "gentoo",
    "nixos",
    "pop",
    "elementary",
    "zorin",
    "void",
    "slackware",
    "endeavouros",
    "deepin",
    "astra",
    "openwrt",
    "freebsd",
    "openbsd",
    "macos",
    "windows",
    "linux",
];

/// Вывод `cat /etc/os-release || uname -s` → канонический идентификатор ОС.
/// Неизвестный `ID` — по `ID_LIKE` (например, «ubuntu debian»), иначе просто `linux`.
pub fn parse_os(stdout: &str, stderr: &str) -> Option<String> {
    let field = |key: &str| {
        stdout.lines().find_map(|l| {
            let v = l.trim().strip_prefix(key)?.strip_prefix('=')?;
            Some(v.trim().trim_matches(['"', '\'']).to_lowercase())
        })
    };
    let canon = |id: &str| -> Option<String> {
        let id = if id.starts_with("opensuse") {
            "opensuse"
        } else {
            id
        };
        KNOWN_OS.contains(&id).then(|| id.to_string())
    };
    if let Some(id) = field("ID") {
        if let Some(c) = canon(&id) {
            return Some(c);
        }
        let like = field("ID_LIKE").unwrap_or_default();
        return Some(
            like.split_whitespace()
                .find_map(|l| canon(if l == "suse" { "opensuse" } else { l }))
                .unwrap_or_else(|| "linux".into()),
        );
    }
    match stdout.trim() {
        "Darwin" => return Some("macos".into()),
        "Linux" => return Some("linux".into()),
        "FreeBSD" => return Some("freebsd".into()),
        "OpenBSD" => return Some("openbsd".into()),
        _ => {}
    }
    // OpenSSH для Windows: команды cat/uname в cmd.exe нет.
    let all = format!("{stdout}\n{stderr}").to_lowercase();
    (all.contains("is not recognized") || all.contains("windows")).then(|| "windows".into())
}

async fn detect_os(handle: &Handle<ClientHandler>) -> Option<String> {
    let probe = async {
        let mut ch = handle.channel_open_session().await.ok()?;
        ch.exec(true, OS_PROBE_COMMAND).await.ok()?;
        let (mut out, mut err) = (Vec::new(), Vec::new());
        while let Some(msg) = ch.wait().await {
            match msg {
                ChannelMsg::Data { data } => out.extend_from_slice(&data),
                ChannelMsg::ExtendedData { data, .. } => err.extend_from_slice(&data),
                ChannelMsg::Close => break,
                _ => {}
            }
            if out.len() + err.len() > 64 * 1024 {
                break;
            }
        }
        let _ = ch.close().await;
        parse_os(
            &String::from_utf8_lossy(&out),
            &String::from_utf8_lossy(&err),
        )
    };
    tokio::time::timeout(OS_PROBE_TIMEOUT, probe)
        .await
        .ok()
        .flatten()
}

// ─── Команды ────────────────────────────────────────────────────────────────

#[tauri::command]
pub fn ssh_list_profiles(state: State<'_, SshState>) -> Vec<SshProfilePublic> {
    state
        .profiles
        .read()
        .iter()
        .map(StoredProfile::public)
        .collect()
}

/// Create/update. Как в исходнике, профиль заменяется целиком: не переданный
/// пароль/ключ удаляется из хранилища.
#[tauri::command]
pub fn ssh_save_profile(
    state: State<'_, SshState>,
    secrets: State<'_, Secrets>,
    query: SshProfile,
) -> AppResult<SshProfilePublic> {
    let enc = |v: &Option<String>| {
        v.as_deref()
            .filter(|s| !s.is_empty())
            .map(|s| secrets.encrypt(s))
            .transpose()
    };
    let stored = StoredProfile {
        password_enc: enc(&query.password)?,
        private_key_enc: enc(&query.private_key)?,
        id: query.id,
        label: query.label,
        host: query.host,
        port: query.port,
        username: query.username,
        auth_type: query.auth_type,
        note: query.note,
        last_connected_at: query.last_connected_at,
        os_id: None,
        tunnels: Vec::new(),
    };
    state.profiles.update(|list| {
        let mut stored = stored;
        match list.iter_mut().find(|p| p.id == stored.id) {
            Some(existing) => {
                // ОС фронт не присылает — сохраняем найденную, пока адрес тот же.
                if existing.host.eq_ignore_ascii_case(&stored.host) && existing.port == stored.port
                {
                    stored.os_id = existing.os_id.clone();
                }
                // Туннели редактируются отдельно (`ssh_save_tunnels`) — форма профиля их не шлёт.
                stored.tunnels = std::mem::take(&mut existing.tunnels);
                let public = stored.public();
                *existing = stored;
                Ok(public)
            }
            None => {
                let public = stored.public();
                list.push(stored);
                Ok(public)
            }
        }
    })
}

#[tauri::command]
pub fn ssh_delete_profile(state: State<'_, SshState>, query: IdArg) -> AppResult<()> {
    state.profiles.update(|list| {
        list.retain(|p| p.id != query.id);
        Ok(())
    })
}

/// Возвращается сразу; дальше — события `ssh:status` / `ssh:data`.
#[tauri::command]
pub async fn ssh_connect<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SshState>,
    secrets: State<'_, Secrets>,
    query: SshConnectQuery,
) -> AppResult<()> {
    let sid = query.session_id.clone();
    state.disconnect(&sid).await;

    let profile = match state.decrypted(&query.profile_id, &secrets) {
        Ok(Some(p)) => p,
        Ok(None) => {
            emit_status(
                &app,
                &sid,
                SshSessionStatus::Error,
                Some("Профиль не найден".into()),
            );
            return Ok(());
        }
        Err(e) => {
            emit_status(&app, &sid, SshSessionStatus::Error, Some(e.message));
            return Ok(());
        }
    };
    // Введённое в диалоге — приоритетнее сохранённого.
    let password = query
        .password
        .filter(|s| !s.is_empty())
        .or_else(|| profile.password.clone());
    let private_key = query
        .private_key
        .filter(|s| !s.is_empty())
        .or_else(|| profile.private_key.clone());

    emit_status(&app, &sid, SshSessionStatus::Connecting, None);
    let entry = Arc::new(SessionEntry {
        cancelled: AtomicBool::new(false),
        handle: tokio::sync::Mutex::new(None),
        writer: tokio::sync::Mutex::new(None),
        sftp: tokio::sync::Mutex::new(None),
        tunnels: Arc::new(SessionTunnels::default()),
    });
    if let Ok(mut m) = state.sessions.lock() {
        m.insert(sid.clone(), entry.clone());
    }
    tauri::async_runtime::spawn(run_session(
        app.clone(),
        sid,
        query.profile_id,
        entry,
        profile,
        password,
        private_key,
    ));
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveTunnelsQuery {
    pub profile_id: String,
    pub tunnels: Vec<TunnelSpec>,
}

/// Сохранить список туннелей профиля (запуск — `ssh_tunnel_start`).
#[tauri::command]
pub fn ssh_save_tunnels(
    state: State<'_, SshState>,
    query: SaveTunnelsQuery,
) -> AppResult<SshProfilePublic> {
    for t in &query.tunnels {
        t.validate()?;
    }
    state.profiles.update(|list| {
        let p = list
            .iter_mut()
            .find(|p| p.id == query.profile_id)
            .ok_or_else(|| AppError::new("E_NOT_FOUND", "Профиль не найден"))?;
        p.tunnels = query.tunnels;
        Ok(p.public())
    })
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HostKeyDecision {
    pub session_id: String,
    pub trust: bool,
}

/// Ответ пользователя на `ssh:hostkey`. `false` — запрос уже неактуален.
#[tauri::command]
pub fn ssh_hostkey_decision(state: State<'_, SshState>, query: HostKeyDecision) -> bool {
    let tx = state
        .hostkeys
        .pending
        .lock()
        .ok()
        .and_then(|mut p| p.remove(&query.session_id));
    match tx {
        Some(tx) => tx.send(query.trust).is_ok(),
        None => false,
    }
}

#[tauri::command]
pub async fn ssh_disconnect(state: State<'_, SshState>, query: SessionArg) -> AppResult<()> {
    state.disconnect(&query.session_id).await;
    Ok(())
}

/// Горячий путь: каждое нажатие клавиши.
#[tauri::command]
pub async fn ssh_input(state: State<'_, SshState>, query: SshInputQuery) -> AppResult<()> {
    if let Some(entry) = state.session(&query.session_id) {
        if let Some(w) = entry.writer.lock().await.as_ref() {
            w.data(query.data.as_bytes())
                .await
                .map_err(|e| AppError::new("E_SSH", e.to_string()))?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn ssh_resize(state: State<'_, SshState>, query: SshResizeQuery) -> AppResult<()> {
    if let Some(entry) = state.session(&query.session_id) {
        if let Some(w) = entry.writer.lock().await.as_ref() {
            w.window_change(query.cols, query.rows, 0, 0)
                .await
                .map_err(|e| AppError::new("E_SSH", e.to_string()))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_stream_handles_split_multibyte() {
        let mut s = Utf8Stream::default();
        let bytes = "Привет ✓".as_bytes();
        let (a, b) = bytes.split_at(3); // режем посреди «р»
        let mut out = s.push(a);
        out.push_str(&s.push(b));
        assert_eq!(out, "Привет ✓");
        assert_eq!(s.push(&[0xff, b'x']), "\u{FFFD}x");
    }

    #[test]
    fn public_profile_hides_secrets() {
        let p = StoredProfile {
            id: "1".into(),
            label: "l".into(),
            host: "h".into(),
            port: 22,
            username: "u".into(),
            auth_type: SshAuthType::Password,
            password_enc: Some("v1:xxx".into()),
            private_key_enc: None,
            note: None,
            last_connected_at: None,
            os_id: Some("ubuntu".into()),
            tunnels: vec![],
        };
        let v = serde_json::to_value(p.public()).unwrap();
        assert_eq!(v["hasPassword"], true);
        assert!(v.get("password").is_none() && v.get("passwordEnc").is_none());
        assert_eq!(v["osId"], "ubuntu");
    }

    #[test]
    fn os_detection_from_os_release_and_uname() {
        let ubuntu = "PRETTY_NAME=\"Ubuntu 24.04 LTS\"
NAME=\"Ubuntu\"
VERSION_ID=\"24.04\"
ID=ubuntu
ID_LIKE=debian
";
        assert_eq!(parse_os(ubuntu, "").as_deref(), Some("ubuntu"));
        assert_eq!(
            parse_os(
                "ID=\"rocky\"
ID_LIKE=\"rhel centos fedora\"
",
                ""
            )
            .as_deref(),
            Some("rocky")
        );
        assert_eq!(
            parse_os(
                "ID=\"opensuse-leap\"
ID_LIKE=\"suse opensuse\"
",
                ""
            )
            .as_deref(),
            Some("opensuse")
        );
        // Неизвестный дистрибутив — по ID_LIKE, а совсем незнакомый — просто linux.
        assert_eq!(
            parse_os(
                "ID=neon
ID_LIKE=\"ubuntu debian\"
",
                ""
            )
            .as_deref(),
            Some("ubuntu")
        );
        assert_eq!(
            parse_os(
                "ID=mysteryos
",
                ""
            )
            .as_deref(),
            Some("linux")
        );
        assert_eq!(
            parse_os(
                "Darwin
", ""
            )
            .as_deref(),
            Some("macos")
        );
        assert_eq!(
            parse_os(
                "FreeBSD
", ""
            )
            .as_deref(),
            Some("freebsd")
        );
        assert_eq!(
            parse_os(
                "",
                "'cat' is not recognized as an internal or external command"
            )
            .as_deref(),
            Some("windows")
        );
        assert_eq!(parse_os("", ""), None);
    }
}
