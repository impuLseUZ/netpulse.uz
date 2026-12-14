//! Ping / Port Ping — порт `services/ping.ts`, `services/portcheck.ts`, `ipc/ping.ts`.
//!
//! Страница Ping, как и в исходнике, использует системный ping (полный разбор
//! min/avg/max/потерь + сырой вывод для лога). Непрерывный режим (аналог `ping -t`)
//! шлёт тики событием `ping:tick`. Проверка TCP-портов — `connect()` с таймаутом.

use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};
use tokio::net::TcpStream;

use super::settings::SettingsState;
use crate::error::AppResult;
use crate::icmp::system_ping_full;
use crate::sessions::TaskRegistry;

pub const TICK_EVENT: &str = "ping:tick";

/// Известные сервисы по номеру порта — 1:1 с `PORT_SERVICES`.
const PORT_SERVICES: &[(u16, &str)] = &[
    (20, "FTP-DATA"),
    (21, "FTP"),
    (22, "SSH"),
    (23, "Telnet"),
    (25, "SMTP"),
    (53, "DNS"),
    (80, "HTTP"),
    (110, "POP3"),
    (123, "NTP"),
    (135, "RPC"),
    (137, "NetBIOS"),
    (138, "NetBIOS"),
    (139, "NetBIOS"),
    (143, "IMAP"),
    (161, "SNMP"),
    (389, "LDAP"),
    (443, "HTTPS"),
    (445, "SMB"),
    (465, "SMTPS"),
    (587, "SMTP"),
    (636, "LDAPS"),
    (993, "IMAPS"),
    (995, "POP3S"),
    (1433, "MSSQL"),
    (1521, "Oracle"),
    (3306, "MySQL"),
    (3389, "RDP"),
    (5432, "PostgreSQL"),
    (5900, "VNC"),
    (6379, "Redis"),
    (8080, "HTTP-alt"),
    (8443, "HTTPS-alt"),
    (27017, "MongoDB"),
];

pub fn service_for_port(port: u16) -> Option<String> {
    PORT_SERVICES
        .iter()
        .find(|(p, _)| *p == port)
        .map(|(_, s)| s.to_string())
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PingResult {
    pub host: String,
    pub alive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub min: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub avg: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub max: Option<f64>,
    pub loss_percent: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub raw: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PortStatus {
    Open,
    Closed,
    Filtered,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortResult {
    pub port: u16,
    pub status: PortStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PingOnceQuery {
    pub host: String,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortCheckQuery {
    pub host: String,
    pub ports: Vec<u16>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuousStartQuery {
    pub session_id: String,
    pub host: String,
    pub interval_ms: Option<u64>,
    pub timeout_ms: Option<u64>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArg {
    pub session_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ContinuousTick {
    pub session_id: String,
    pub seq: u64,
    pub timestamp: u64,
    pub alive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<f64>,
}

/// Один ICMP-пинг (1 пакет) системной утилитой.
pub async fn run_ping_once(host: &str, timeout_ms: u64) -> PingResult {
    let (p, raw) = system_ping_full(
        host,
        Duration::from_millis(timeout_ms),
        Duration::from_millis(2000),
    )
    .await;
    PingResult {
        host: host.to_string(),
        alive: p.alive,
        time_ms: p.time_ms,
        min: p.min,
        avg: p.avg,
        max: p.max,
        loss_percent: p.loss_percent,
        raw: Some(raw),
    }
}

/// TCP-проверка одного порта: open — соединились; closed — RST (ECONNREFUSED);
/// filtered — таймаут или иная ошибка. Используется и полным сканером портов.
pub async fn check_tcp(host: &str, port: u16, timeout: Duration) -> PortResult {
    let start = Instant::now();
    let status = match tokio::time::timeout(timeout, TcpStream::connect((host, port))).await {
        Ok(Ok(_stream)) => PortStatus::Open,
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::ConnectionRefused => PortStatus::Closed,
        _ => PortStatus::Filtered,
    };
    let time_ms = (status == PortStatus::Open).then(|| start.elapsed().as_millis() as u64);
    PortResult {
        port,
        status,
        time_ms,
        service: service_for_port(port),
    }
}

#[tauri::command]
pub async fn ping_once(
    settings: State<'_, SettingsState>,
    query: PingOnceQuery,
) -> AppResult<PingResult> {
    let timeout = query
        .timeout_ms
        .unwrap_or(settings.get().default_timeout_ms as u64);
    let host = crate::net::require_host(&query.host)?;
    Ok(run_ping_once(&host, timeout).await)
}

#[tauri::command]
pub async fn ping_check_ports(
    settings: State<'_, SettingsState>,
    query: PortCheckQuery,
) -> AppResult<Vec<PortResult>> {
    let cfg = settings.get();
    let timeout = Duration::from_millis(query.timeout_ms.unwrap_or(cfg.default_timeout_ms as u64));
    let host = crate::net::require_host(&query.host)?;
    let mut results: Vec<PortResult> = stream::iter(query.ports)
        .map(|p| {
            let host = host.clone();
            async move { check_tcp(&host, p, timeout).await }
        })
        .buffer_unordered(cfg.concurrency_limit.max(1) as usize)
        .collect()
        .await;
    results.sort_by_key(|r| r.port);
    Ok(results)
}

#[tauri::command]
pub fn ping_start_continuous<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, SettingsState>,
    registry: State<'_, TaskRegistry>,
    query: ContinuousStartQuery,
) {
    let interval = Duration::from_millis(query.interval_ms.unwrap_or(1000).max(1));
    let timeout_ms = query
        .timeout_ms
        .unwrap_or(settings.get().default_timeout_ms as u64);
    let flag = registry.begin(&query.session_id);
    let task_flag = flag.clone();
    let ContinuousStartQuery {
        session_id, host, ..
    } = query;
    // Команда без результата: негодный ввод отдаём как есть — пинг вернёт ошибку в сэмпле.
    let host = crate::net::host_from_input(&host).unwrap_or(host);
    let sid = session_id.clone();

    // Первый тик сразу, дальше по интервалу; тик, не успевший к следующему
    // интервалу, пропускает его (как флаг busy в исходнике).
    let handle = tauri::async_runtime::spawn(async move {
        let mut ticker = tokio::time::interval(interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut seq: u64 = 0;
        loop {
            ticker.tick().await;
            if task_flag.load(Ordering::Relaxed) {
                break;
            }
            seq += 1;
            let r = run_ping_once(&host, timeout_ms).await;
            if task_flag.load(Ordering::Relaxed) {
                break;
            }
            let tick = ContinuousTick {
                session_id: sid.clone(),
                seq,
                timestamp: now_ms(),
                alive: r.alive,
                time_ms: r.time_ms,
            };
            let _ = app.emit(TICK_EVENT, tick);
        }
    });
    registry.attach(&session_id, &flag, handle);
}

#[tauri::command]
pub fn ping_stop_continuous(registry: State<'_, TaskRegistry>, query: SessionArg) {
    registry.stop(&query.session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn services_table() {
        assert_eq!(service_for_port(22).as_deref(), Some("SSH"));
        assert_eq!(service_for_port(27017).as_deref(), Some("MongoDB"));
        assert_eq!(service_for_port(12345), None);
    }

    #[test]
    fn tcp_open_closed_filtered() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let port = listener.local_addr().unwrap().port();
            let open = check_tcp("127.0.0.1", port, Duration::from_millis(1000)).await;
            assert_eq!(open.status, PortStatus::Open);
            assert!(open.time_ms.is_some());
            drop(listener);
            // Windows повторяет SYN после RST и сообщает отказ лишь через ~2 с
            // (так же было и у Node) — даём запас, иначе порт виден как filtered.
            let closed = check_tcp("127.0.0.1", port, Duration::from_millis(5000)).await;
            assert_eq!(closed.status, PortStatus::Closed);
            assert_eq!(closed.time_ms, None);
            // TEST-NET-1 не маршрутизируется → таймаут → filtered.
            let filtered = check_tcp("192.0.2.1", 81, Duration::from_millis(300)).await;
            assert_eq!(filtered.status, PortStatus::Filtered);
        });
    }

    #[test]
    fn ping_result_shape() {
        let v = serde_json::to_value(PingResult {
            host: "h".into(),
            alive: false,
            time_ms: None,
            min: None,
            avg: None,
            max: None,
            loss_percent: 100.0,
            raw: Some(String::new()),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "host": "h", "alive": false, "lossPercent": 100.0, "raw": "" })
        );
    }
}
