//! Speedtest — серверная часть, порт `services/speedtest.ts`.
//!
//! Сам замер скорости, как и в исходнике, выполняется во фронте
//! (`@cloudflare/speedtest` + HTTP-fallback в `src/lib`). Здесь — только внешний IP
//! и провайдер для шапки, из трёх источников с приоритетом CF > ipify > ip-api.
//! Источники опрашиваются параллельно, ответ берётся по приоритету.

use std::collections::HashMap;
use std::time::Duration;

use serde::Serialize;

use crate::error::{AppError, AppResult};
use crate::net::http_client;

const TIMEOUT: Duration = Duration::from_millis(5000);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct NetworkInfo {
    pub ip: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub isp: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub colo: Option<String>,
}

async fn fetch_text(url: &str) -> Result<String, String> {
    let res = http_client()
        .get(url)
        .timeout(TIMEOUT)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(format!("HTTP {}", res.status().as_u16()));
    }
    res.text().await.map_err(|e| e.to_string())
}

fn parse_trace(text: &str) -> HashMap<String, String> {
    text.lines()
        .filter_map(|l| {
            let idx = l.find('=')?;
            (idx > 0).then(|| (l[..idx].to_string(), l[idx + 1..].trim().to_string()))
        })
        .collect()
}

fn non_empty(v: Option<&String>) -> Option<String> {
    v.filter(|s| !s.is_empty()).cloned()
}

/// Источник 1: Cloudflare trace — IP + страна + colo.
async fn try_cloudflare() -> Option<NetworkInfo> {
    let text = fetch_text("https://speed.cloudflare.com/cdn-cgi/trace")
        .await
        .map_err(|e| eprintln!("[speedtest] Cloudflare trace failed: {e}"))
        .ok()?;
    let t = parse_trace(&text);
    let ip = non_empty(t.get("ip"))?;
    Some(NetworkInfo {
        ip,
        isp: None,
        country: non_empty(t.get("loc")),
        colo: non_empty(t.get("colo")),
    })
}

/// Источник 2: ipify — только IP (IPv4), редко блокируется.
async fn try_ipify() -> Option<NetworkInfo> {
    let text = fetch_text("https://api.ipify.org")
        .await
        .map_err(|e| eprintln!("[speedtest] ipify failed: {e}"))
        .ok()?;
    let ip = text.trim();
    (!ip.is_empty() && ip.contains('.')).then(|| NetworkInfo {
        ip: ip.to_string(),
        isp: None,
        country: None,
        colo: None,
    })
}

pub fn parse_ip_api(text: &str) -> Option<NetworkInfo> {
    let data: serde_json::Value = serde_json::from_str(text).ok()?;
    if data.get("status").and_then(|v| v.as_str()) != Some("success") {
        return None;
    }
    let str_field = |k: &str| {
        data.get(k)
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    Some(NetworkInfo {
        ip: str_field("query")?,
        isp: str_field("isp"),
        country: str_field("countryCode"),
        colo: None,
    })
}

/// Источник 3: ip-api — IP + ISP + страна (HTTP: проходит даже через жёсткие фаерволы).
async fn try_ip_api() -> Option<NetworkInfo> {
    let text = fetch_text("http://ip-api.com/json?fields=status,query,country,countryCode,isp")
        .await
        .map_err(|e| eprintln!("[speedtest] ip-api failed: {e}"))
        .ok()?;
    parse_ip_api(&text)
}

#[tauri::command]
pub async fn speedtest_get_network_info() -> AppResult<NetworkInfo> {
    // Все три стартуют сразу; ждём по приоритету, не дожидаясь менее приоритетных.
    let cf = tokio::spawn(try_cloudflare());
    let ipify = tokio::spawn(try_ipify());
    let ipapi = tokio::spawn(try_ip_api());

    for handle in [cf, ipify, ipapi] {
        if let Ok(Some(info)) = handle.await {
            return Ok(info);
        }
    }
    Err(AppError::new(
        "E_NETWORK",
        "Не удалось определить внешний IP. Нет доступа к интернету.",
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trace_fields() {
        let t = parse_trace("ip=1.2.3.4\nloc=UZ\ncolo=TAS\n=bad\n");
        assert_eq!(t.get("loc").map(String::as_str), Some("UZ"));
        assert!(!t.contains_key(""));
    }

    #[test]
    fn ip_api_parsing() {
        let ok = parse_ip_api(
            r#"{"status":"success","query":"1.2.3.4","countryCode":"UZ","isp":"ISP"}"#,
        )
        .unwrap();
        assert_eq!(
            (ok.ip.as_str(), ok.country.as_deref(), ok.isp.as_deref()),
            ("1.2.3.4", Some("UZ"), Some("ISP"))
        );
        assert!(parse_ip_api(r#"{"status":"fail"}"#).is_none());
    }
}
