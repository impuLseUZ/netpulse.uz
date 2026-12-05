//! Сканер сети — порт `services/scanner.ts` + `ipc/scanner.ts`.
//!
//! Ping-sweep по диапазону с ограничением конкурентности; живые хосты обогащаются
//! reverse DNS. После sweep разово читается ARP-таблица (её заполнило ядро во время
//! пинга) и для каждой записи шлётся событие с MAC и вендором — фронт мёржит по IP.
//! События: `scanner:host`, `scanner:progress`; отмена по `sessionId`.

use std::net::IpAddr;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use hickory_resolver::TokioResolver;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};

use super::ping::SessionArg;
use super::settings::SettingsState;
use crate::adapters::arp::read_arp_table;
use crate::adapters::local_subnet::{detect_local_subnet, LocalSubnet};
use crate::adapters::oui::vendor_for_mac;
use crate::error::AppResult;
use crate::icmp::{PingMethod, PingProbe};
use crate::ipv4::parse_range;
use crate::net::{dns_name, system_resolver};
use crate::sessions::CancelRegistry;

pub const HOST_EVENT: &str = "scanner:host";
pub const PROGRESS_EVENT: &str = "scanner:progress";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanQuery {
    pub session_id: String,
    pub range: String,
    pub timeout_ms: Option<u64>,
    pub concurrency: Option<u32>,
    pub resolve_names: Option<bool>,
}

#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanHost {
    pub ip: String,
    pub alive: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub time_ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mac: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vendor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanHostEvent {
    pub session_id: String,
    pub host: ScanHost,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanProgress {
    pub session_id: String,
    pub total: usize,
    pub scanned: usize,
    pub found: usize,
    pub done: bool,
    pub method: PingMethod,
}

/// Reverse DNS: первое имя или `None` при любой ошибке.
pub async fn reverse_dns(resolver: &TokioResolver, ip: &str) -> Option<String> {
    let addr: IpAddr = ip.parse().ok()?;
    let names = resolver.reverse_lookup(addr).await.ok()?;
    names.iter().next().map(|p| dns_name(&p.0))
}

#[tauri::command]
pub fn scanner_detect_subnet() -> Option<LocalSubnet> {
    detect_local_subnet()
}

struct Sweep<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    session_id: &'a str,
    method: PingMethod,
    total: usize,
    scanned: AtomicUsize,
    found: AtomicUsize,
}

impl<R: Runtime> Sweep<'_, R> {
    fn progress(&self, done: bool) {
        let _ = self.app.emit(
            PROGRESS_EVENT,
            ScanProgress {
                session_id: self.session_id.to_string(),
                total: self.total,
                scanned: self.scanned.load(Ordering::Relaxed),
                found: self.found.load(Ordering::Relaxed),
                done,
                method: self.method,
            },
        );
    }

    fn host(&self, host: ScanHost) {
        let _ = self.app.emit(
            HOST_EVENT,
            ScanHostEvent {
                session_id: self.session_id.to_string(),
                host,
            },
        );
    }
}

#[tauri::command]
pub async fn scanner_start<R: Runtime>(
    app: AppHandle<R>,
    settings: State<'_, SettingsState>,
    registry: State<'_, CancelRegistry>,
    query: ScanQuery,
) -> AppResult<()> {
    let ips = parse_range(&query.range)?;
    let cfg = settings.get();
    let timeout = Duration::from_millis(query.timeout_ms.unwrap_or(cfg.default_timeout_ms as u64));
    let concurrency = query.concurrency.unwrap_or(cfg.concurrency_limit).max(1) as usize;
    let resolve_names = query.resolve_names.unwrap_or(true);
    // Нет системного DNS — просто без имён, sweep это не останавливает.
    let resolver = if resolve_names {
        system_resolver(Duration::from_millis(2000), 1).ok()
    } else {
        None
    };

    let flag: std::sync::Arc<AtomicBool> = registry.begin(&query.session_id);
    let probe = PingProbe::new(timeout, true);
    let sweep = Sweep {
        app: &app,
        session_id: &query.session_id,
        method: probe.method(),
        total: ips.len(),
        scanned: AtomicUsize::new(0),
        found: AtomicUsize::new(0),
    };
    sweep.progress(false);

    let (s, p, r, cancelled) = (&sweep, &probe, resolver.as_ref(), &flag);
    stream::iter(ips)
        .map(|ip| async move {
            if cancelled.load(Ordering::Relaxed) {
                return;
            }
            let res = p.ping(&ip).await;
            let n = s.scanned.fetch_add(1, Ordering::Relaxed) + 1;
            if res.alive {
                s.found.fetch_add(1, Ordering::Relaxed);
                let hostname = match r {
                    Some(r) => reverse_dns(r, &ip).await,
                    None => None,
                };
                s.host(ScanHost {
                    ip,
                    alive: true,
                    time_ms: res.time_ms,
                    hostname,
                    ..Default::default()
                });
            }
            // Прогресс не на каждый адрес, чтобы не заливать фронт.
            if n.is_multiple_of(8) || n == s.total {
                s.progress(false);
            }
        })
        .buffer_unordered(concurrency)
        .collect::<()>()
        .await;

    if !flag.load(Ordering::Relaxed) {
        for (ip, mac) in read_arp_table().await {
            let vendor = vendor_for_mac(&mac).map(str::to_string);
            sweep.host(ScanHost {
                ip,
                alive: true,
                mac: Some(mac),
                vendor,
                ..Default::default()
            });
        }
    }

    sweep.progress(true);
    registry.end(&query.session_id, &flag);
    Ok(())
}

#[tauri::command]
pub fn scanner_cancel(registry: State<'_, CancelRegistry>, query: SessionArg) {
    registry.cancel(&query.session_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn host_event_shape() {
        let ev = ScanHostEvent {
            session_id: "s".into(),
            host: ScanHost {
                ip: "10.0.0.1".into(),
                alive: true,
                mac: Some("aa:bb:cc:dd:ee:ff".into()),
                ..Default::default()
            },
        };
        assert_eq!(
            serde_json::to_value(ev).unwrap(),
            serde_json::json!({ "sessionId": "s", "host": { "ip": "10.0.0.1", "alive": true, "mac": "aa:bb:cc:dd:ee:ff" } })
        );
    }
}
