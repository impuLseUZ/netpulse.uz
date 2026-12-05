//! netinfo — порт `services/netinfo.ts`: адреса хоста для шапки приложения.
//!
//! local — мгновенно и офлайн, из активного интерфейса; external — best-effort:
//! сначала IPv4-only ipify (большинство ждут IPv4), затем Cloudflare trace.
//! Команда никогда не возвращает ошибку: отсутствующее поле просто не заполняется.

use std::time::Duration;

use serde::Serialize;

use crate::adapters::local_subnet::detect_local_subnet;
use crate::net::http_client;

const IPV4_URL: &str = "https://api.ipify.org";
const TRACE_URL: &str = "https://speed.cloudflare.com/cdn-cgi/trace";
const TIMEOUT: Duration = Duration::from_millis(4000);

#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NetAddresses {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub local: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub iface_name: Option<String>,
}

/// Текст ответа при 2xx, обрезанный; `None` при любой ошибке или пустом теле.
async fn fetch_text(url: &str) -> Option<String> {
    let res = http_client().get(url).timeout(TIMEOUT).send().await.ok()?;
    if !res.status().is_success() {
        return None;
    }
    let text = res.text().await.ok()?;
    let t = text.trim();
    (!t.is_empty()).then(|| t.to_string())
}

pub fn trace_ip(trace: &str) -> Option<String> {
    trace
        .lines()
        .find_map(|l| l.strip_prefix("ip="))
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

async fn external_ip() -> Option<String> {
    if let Some(ip) = fetch_text(IPV4_URL).await {
        return Some(ip);
    }
    trace_ip(&fetch_text(TRACE_URL).await?)
}

#[tauri::command]
pub async fn netinfo_get_addresses() -> NetAddresses {
    let local = detect_local_subnet();
    NetAddresses {
        external: external_ip().await,
        iface_name: local.as_ref().map(|s| s.iface_name.clone()),
        local: local.map(|s| s.address),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_trace() {
        assert_eq!(
            trace_ip("fl=1\nip=203.0.113.5\nts=1\n").as_deref(),
            Some("203.0.113.5")
        );
        assert_eq!(trace_ip("ip=\n"), None);
        assert_eq!(trace_ip("colo=TAS"), None);
    }
}
