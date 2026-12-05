//! Полный сканер TCP-портов — порт `services/portscanner.ts` + `ipc/portscanner.ts`.
//!
//! Сотни–тысячи портов: открытые порты (`portscan:host`) и прогресс
//! (`portscan:progress`) инкрементально, с отменой по `sessionId`.
//! Сервис определяется двухуровнево: таблица известных портов + баннер, который
//! сервер присылает сам сразу после connect (SSH/FTP/SMTP/POP3/IMAP).

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};
use tokio::io::AsyncReadExt;
use tokio::net::TcpStream;

use super::ping::{check_tcp, service_for_port, PortStatus, SessionArg};
use super::settings::SettingsState;
use crate::error::{AppError, AppResult};
use crate::ipv4::parse_custom_ports;
use crate::sessions::CancelRegistry;

pub const HOST_EVENT: &str = "portscan:host";
pub const PROGRESS_EVENT: &str = "portscan:progress";
const BANNER_WAIT: Duration = Duration::from_millis(400);
const BANNER_MAX_BYTES: usize = 160;

/// TOP_PORTS из `shared/portscan-presets.ts` (дубликат 15672 убирается при сборке списка).
const TOP_PORTS: &[u16] = &[
    21, 22, 23, 25, 53, 80, 81, 110, 111, 113, 119, 123, 135, 137, 138, 139, 143, 161, 179, 199,
    389, 443, 444, 445, 465, 513, 514, 515, 543, 544, 548, 554, 587, 631, 636, 646, 873, 990, 993,
    995, 1025, 1026, 1027, 1028, 1029, 1080, 1110, 1433, 1521, 1720, 1723, 1755, 1900, 2000, 2001,
    2049, 2121, 2181, 2375, 2376, 2483, 2484, 3000, 3128, 3268, 3306, 3389, 3690, 3986, 4000, 4444,
    4445, 4567, 4899, 5000, 5001, 5060, 5061, 5432, 5601, 5631, 5666, 5672, 5800, 5900, 5901, 5985,
    5986, 6000, 6001, 6379, 6667, 7000, 7001, 7070, 7077, 7199, 7777, 8000, 8008, 8009, 8080, 8081,
    8088, 8089, 8090, 8091, 8140, 8443, 8500, 8888, 8889, 9000, 9001, 9042, 9090, 9092, 9100, 9200,
    9300, 9418, 9999, 10000, 11211, 15672, 15672, 20000, 25565, 27017, 27018, 28017, 32768, 49152,
    50000,
];

#[derive(Debug, Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PortScanPreset {
    Top,
    WellKnown,
    Full,
    Custom,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PortScanQuery {
    pub session_id: String,
    pub host: String,
    pub preset: PortScanPreset,
    pub custom_range: Option<String>,
    pub timeout_ms: Option<u64>,
    pub concurrency: Option<u32>,
    pub grab_banner: Option<bool>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortScanHost {
    pub session_id: String,
    pub port: u16,
    pub status: PortStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub service: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PortScanProgress {
    pub session_id: String,
    pub scanned: usize,
    pub total: usize,
    pub open_count: usize,
    pub done: bool,
}

/// `portsForPreset()`.
pub fn ports_for_preset(preset: PortScanPreset, custom: Option<&str>) -> Vec<u16> {
    match preset {
        PortScanPreset::Top => {
            let mut v = TOP_PORTS.to_vec();
            v.sort_unstable();
            v.dedup();
            v
        }
        PortScanPreset::WellKnown => (1..=1024).collect(),
        PortScanPreset::Full => (1..=65535).collect(),
        PortScanPreset::Custom => parse_custom_ports(custom.unwrap_or("")),
    }
}

/// Первый кусок данных, который сервер присылает сам; управляющие символы
/// (кроме \n) вырезаются, как в исходнике.
pub fn clean_banner(bytes: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(&bytes[..bytes.len().min(BANNER_MAX_BYTES)]);
    let cleaned: String = text
        .chars()
        .filter(|c| !matches!(*c as u32, 0x00..=0x09 | 0x0b..=0x1f))
        .collect();
    let t = cleaned.trim();
    (!t.is_empty()).then(|| t.to_string())
}

async fn grab_banner(host: &str, port: u16) -> Option<String> {
    let mut stream = tokio::time::timeout(BANNER_WAIT, TcpStream::connect((host, port)))
        .await
        .ok()?
        .ok()?;
    let mut buf = [0u8; 1024];
    let n = tokio::time::timeout(BANNER_WAIT, stream.read(&mut buf))
        .await
        .ok()?
        .ok()?;
    if n == 0 {
        return None;
    }
    clean_banner(&buf[..n])
}

struct Scan<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    session_id: &'a str,
    cancelled: &'a AtomicBool,
    scanned: AtomicUsize,
    open: AtomicUsize,
    total: usize,
}

impl<R: Runtime> Scan<'_, R> {
    fn progress(&self, done: bool) {
        let _ = self.app.emit(
            PROGRESS_EVENT,
            PortScanProgress {
                session_id: self.session_id.to_string(),
                scanned: self.scanned.load(Ordering::Relaxed),
                total: self.total,
                open_count: self.open.load(Ordering::Relaxed),
                done,
            },
        );
    }
}

#[tauri::command]
pub async fn portscan_start<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, SettingsState>,
    registry: State<'_, CancelRegistry>,
    query: PortScanQuery,
) -> AppResult<()> {
    let cfg = settings.get();
    let ports = ports_for_preset(query.preset, query.custom_range.as_deref());
    let target = query.host.trim().to_string();
    if target.is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой хост"));
    }
    if ports.is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой список портов"));
    }
    let timeout = Duration::from_millis(query.timeout_ms.unwrap_or(cfg.default_timeout_ms as u64));
    // На одном хосте большинство портов отвечают мгновенным RST — конкурентность
    // можно держать выше, чем при обходе подсети.
    let concurrency = query
        .concurrency
        .unwrap_or(cfg.concurrency_limit.max(200))
        .max(1) as usize;
    let banners = query.grab_banner.unwrap_or(true);

    let flag = registry.begin(&query.session_id);
    let scan = Scan {
        app: &app,
        session_id: &query.session_id,
        cancelled: &flag,
        scanned: AtomicUsize::new(0),
        open: AtomicUsize::new(0),
        total: ports.len(),
    };
    scan.progress(false);

    let s = &scan;
    let target_ref = target.as_str();
    stream::iter(ports)
        .map(|port| async move {
            if s.cancelled.load(Ordering::Relaxed) {
                return;
            }
            let r = check_tcp(target_ref, port, timeout).await;
            let n = s.scanned.fetch_add(1, Ordering::Relaxed) + 1;
            if r.status == PortStatus::Open {
                s.open.fetch_add(1, Ordering::Relaxed);
                let banner = if banners {
                    grab_banner(target_ref, port).await
                } else {
                    None
                };
                let _ = s.app.emit(
                    HOST_EVENT,
                    PortScanHost {
                        session_id: s.session_id.to_string(),
                        port,
                        status: r.status,
                        time_ms: r.time_ms,
                        service: service_for_port(port),
                        banner,
                    },
                );
            }
            if n.is_multiple_of(20) || n == s.total {
                s.progress(false);
            }
        })
        .buffer_unordered(concurrency)
        .collect::<()>()
        .await;

    scan.progress(true);
    registry.end(&query.session_id, &flag);
    Ok(())
}

#[tauri::command]
pub fn portscan_cancel(registry: State<'_, CancelRegistry>, query: SessionArg) {
    registry.cancel(&query.session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presets() {
        let top = ports_for_preset(PortScanPreset::Top, None);
        assert_eq!(top.len(), TOP_PORTS.len() - 1); // минус дубликат 15672
        assert!(top.windows(2).all(|w| w[0] < w[1]));
        assert_eq!(
            ports_for_preset(PortScanPreset::WellKnown, None).len(),
            1024
        );
        assert_eq!(ports_for_preset(PortScanPreset::Full, None).len(), 65535);
        assert_eq!(
            ports_for_preset(PortScanPreset::Custom, Some("80,22")),
            [22, 80]
        );
        let p: PortScanPreset = serde_json::from_str("\"wellKnown\"").unwrap();
        assert!(matches!(p, PortScanPreset::WellKnown));
    }

    #[test]
    fn banner_cleanup() {
        assert_eq!(
            clean_banner(b"SSH-2.0-OpenSSH_9.6\r\n").as_deref(),
            Some("SSH-2.0-OpenSSH_9.6")
        );
        assert_eq!(
            clean_banner(b"220 mail\r\n220-more\r\n").as_deref(),
            Some("220 mail\n220-more")
        );
        assert_eq!(clean_banner(b"\x00\x01\r\n"), None);
        assert_eq!(clean_banner(&[b'a'; 300]).map(|s| s.len()), Some(160));
    }
}
