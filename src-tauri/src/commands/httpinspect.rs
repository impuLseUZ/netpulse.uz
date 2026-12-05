//! HTTP Inspector — порт `services/httpinspect.ts` (мини-Postman + security-заголовки).
//!
//! Редиректы следуются вручную на каждом шаге (как `redirect: 'manual'`), чтобы
//! показать всю цепочку хопов. Метод, заголовки и тело одинаковы на всех хопах —
//! как в исходнике. Общий таймаут покрывает все хопы и чтение тела.
//!
//! Сверх исходника: отмена запроса по `requestId`, режим «не проверять сертификат»
//! (внутренние сервисы с самоподписанным TLS), версия HTTP, IP сервера, время до
//! первого байта и время каждого шага редиректа.
//!
//! Отличие транспорта: reqwest при распаковке gzip/br/deflate убирает из ответа
//! `content-encoding`/`content-length` (Node fetch их оставлял). На security-заголовки
//! и тело это не влияет; `sizeBytes` — размер распакованного тела, как и раньше.

use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use tauri::State;
use tokio::sync::Notify;

use reqwest::header::{HeaderMap, HeaderName, HeaderValue, LOCATION};
use reqwest::{redirect, Method, Url};
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::net::{elapsed_ms, USER_AGENT};

const MAX_BODY_BYTES: usize = 300_000;
const TIMEOUT_MS_DEFAULT: u64 = 10_000;
const MAX_REDIRECTS: usize = 10;

const SECURITY_HEADERS: [(&str, &str); 7] = [
    (
        "strict-transport-security",
        "Принуждает HTTPS, защищает от downgrade-атак.",
    ),
    (
        "content-security-policy",
        "Ограничивает источники контента, снижает риск XSS.",
    ),
    ("x-frame-options", "Защищает от clickjacking через iframe."),
    (
        "x-content-type-options",
        "Запрещает MIME-sniffing браузером.",
    ),
    (
        "referrer-policy",
        "Контролирует, сколько данных уходит в заголовке Referer.",
    ),
    (
        "permissions-policy",
        "Ограничивает доступ к API браузера (камера, геолокация и т.п.).",
    ),
    (
        "x-xss-protection",
        "Устаревший, но иногда всё ещё ожидаемый заголовок защиты от XSS.",
    ),
];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct HttpHeader {
    pub key: String,
    pub value: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpRequestQuery {
    pub url: String,
    pub method: String,
    pub headers: Vec<HttpHeader>,
    pub body: Option<String>,
    pub timeout_ms: Option<u64>,
    pub follow_redirects: bool,
    /// Идентификатор для отмены (`httpinspect_cancel`).
    pub request_id: Option<String>,
    /// Не проверять TLS-сертификат (самоподписанные внутренние сервисы).
    #[serde(default)]
    pub insecure: bool,
}

/// Запросы в полёте: requestId → сигнал отмены.
#[derive(Default)]
pub struct HttpInspectState {
    pending: Mutex<HashMap<String, Arc<Notify>>>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RedirectHop {
    pub url: String,
    pub status: u16,
    pub location: String,
    /// Длительность этого шага (до получения заголовков), мс.
    pub time_ms: u64,
}

#[derive(Debug, Serialize)]
pub struct SecurityHeaderCheck {
    pub name: String,
    pub present: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    pub recommendation: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HttpResponseResult {
    pub status: u16,
    pub status_text: String,
    pub ok: bool,
    pub headers: Vec<HttpHeader>,
    pub body: String,
    pub body_truncated: bool,
    pub size_bytes: u64,
    pub elapsed_ms: u64,
    pub final_url: String,
    pub redirect_chain: Vec<RedirectHop>,
    pub security_headers: Vec<SecurityHeaderCheck>,
    pub is_json: bool,
    /// "HTTP/1.1", "HTTP/2"…
    pub http_version: String,
    /// IP:порт сервера, ответившего последним.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub remote_addr: Option<String>,
    /// От начала запроса до заголовков финального ответа (вкл. редиректы), мс.
    pub ttfb_ms: u64,
}

fn client(insecure: bool) -> &'static reqwest::Client {
    static STRICT: OnceLock<reqwest::Client> = OnceLock::new();
    static INSECURE: OnceLock<reqwest::Client> = OnceLock::new();
    let build = |accept_invalid: bool| {
        reqwest::Client::builder()
            .redirect(redirect::Policy::none())
            .user_agent(USER_AGENT)
            .danger_accept_invalid_certs(accept_invalid)
            .build()
            .expect("HTTP client must build with static config")
    };
    if insecure {
        INSECURE.get_or_init(|| build(true))
    } else {
        STRICT.get_or_init(|| build(false))
    }
}

fn version_label(v: reqwest::Version) -> String {
    match v {
        reqwest::Version::HTTP_09 => "HTTP/0.9",
        reqwest::Version::HTTP_10 => "HTTP/1.0",
        reqwest::Version::HTTP_11 => "HTTP/1.1",
        reqwest::Version::HTTP_2 => "HTTP/2",
        reqwest::Version::HTTP_3 => "HTTP/3",
        _ => "HTTP",
    }
    .to_string()
}

fn normalize_url(raw: &str) -> AppResult<Url> {
    let t = raw.trim();
    if t.is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой URL"));
    }
    let lower = t.to_ascii_lowercase();
    let full = if lower.starts_with("http://") || lower.starts_with("https://") {
        t.to_string()
    } else {
        format!("https://{t}")
    };
    Url::parse(&full)
        .map_err(|e| AppError::new("E_INVALID_INPUT", format!("Некорректный URL: {e}")))
}

/// Как `Headers.forEach()` в fetch: ключи в нижнем регистре, отсортированы,
/// повторы склеены через ", " — кроме `set-cookie`, который идёт по одному.
fn headers_to_array(h: &HeaderMap) -> Vec<HttpHeader> {
    let mut grouped: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for (k, v) in h {
        grouped
            .entry(k.as_str().to_string())
            .or_default()
            .push(String::from_utf8_lossy(v.as_bytes()).into_owned());
    }
    let mut out = Vec::new();
    for (key, values) in grouped {
        if key == "set-cookie" {
            out.extend(values.into_iter().map(|value| HttpHeader {
                key: key.clone(),
                value,
            }));
        } else {
            out.push(HttpHeader {
                key,
                value: values.join(", "),
            });
        }
    }
    out
}

fn check_security_headers(headers: &[HttpHeader]) -> Vec<SecurityHeaderCheck> {
    SECURITY_HEADERS
        .iter()
        .map(|(name, rec)| {
            let found = headers.iter().find(|h| h.key.eq_ignore_ascii_case(name));
            SecurityHeaderCheck {
                name: name.to_string(),
                present: found.is_some(),
                value: found.map(|h| h.value.clone()),
                recommendation: rec.to_string(),
            }
        })
        .collect()
}

fn looks_like_json(text: &str) -> bool {
    let t = text.trim();
    !t.is_empty() && serde_json::from_str::<serde_json::Value>(t).is_ok()
}

fn build_headers(list: &[HttpHeader]) -> AppResult<HeaderMap> {
    let mut map = HeaderMap::new();
    for h in list {
        let key = h.key.trim();
        if key.is_empty() {
            continue;
        }
        let name = HeaderName::from_bytes(key.as_bytes()).map_err(|_| {
            AppError::new(
                "E_INVALID_INPUT",
                format!("Некорректное имя заголовка: {key}"),
            )
        })?;
        let value = HeaderValue::from_str(&h.value).map_err(|_| {
            AppError::new(
                "E_INVALID_INPUT",
                format!("Некорректное значение заголовка: {key}"),
            )
        })?;
        // headersInit[key] = value — последний дубликат побеждает.
        map.insert(name, value);
    }
    Ok(map)
}

fn request_error(e: reqwest::Error) -> AppError {
    use std::error::Error as _;
    // Самая глубокая причина обычно самая понятная (DNS, отказ в соединении, TLS).
    let mut msg = e.to_string();
    let mut src = e.source();
    while let Some(s) = src {
        msg = s.to_string();
        src = s.source();
    }
    AppError::new("E_HTTP", msg)
}

async fn run(q: HttpRequestQuery, start: Instant) -> AppResult<HttpResponseResult> {
    let method = Method::from_bytes(q.method.as_bytes()).map_err(|_| {
        AppError::new(
            "E_INVALID_INPUT",
            format!("Некорректный метод: {}", q.method),
        )
    })?;
    let headers = build_headers(&q.headers)?;
    let body = q
        .body
        .filter(|b| !b.is_empty() && method != Method::GET && method != Method::HEAD);

    let mut current = normalize_url(&q.url)?;
    let mut chain: Vec<RedirectHop> = Vec::new();
    let mut hop = 0usize;

    let mut res = loop {
        let hop_start = Instant::now();
        let mut req = client(q.insecure)
            .request(method.clone(), current.clone())
            .headers(headers.clone());
        if let Some(b) = &body {
            req = req.body(b.clone());
        }
        let res = req.send().await.map_err(request_error)?;

        let status = res.status().as_u16();
        let is_redirect = (300..400).contains(&status);
        let location = res
            .headers()
            .get(LOCATION)
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let Some(location) = location.filter(|_| q.follow_redirects && is_redirect) else {
            break res;
        };
        if hop >= MAX_REDIRECTS {
            return Err(AppError::new("E_HTTP", "Слишком много редиректов"));
        }
        let next = current
            .join(&location)
            .map_err(|e| AppError::new("E_HTTP", format!("Некорректный Location: {e}")))?;
        chain.push(RedirectHop {
            url: current.to_string(),
            status,
            location: next.to_string(),
            time_ms: elapsed_ms(hop_start),
        });
        current = next;
        hop += 1;
    };

    let ttfb_ms = elapsed_ms(start);
    let status = res.status();
    let http_version = version_label(res.version());
    let remote_addr = res.remote_addr().map(|a| a.to_string());
    let headers = headers_to_array(res.headers());

    let mut kept: Vec<u8> = Vec::new();
    let mut total: u64 = 0;
    while let Some(chunk) = res.chunk().await.map_err(request_error)? {
        total += chunk.len() as u64;
        if kept.len() < MAX_BODY_BYTES {
            let take = (MAX_BODY_BYTES - kept.len()).min(chunk.len());
            kept.extend_from_slice(&chunk[..take]);
        }
    }
    let body = String::from_utf8_lossy(&kept).into_owned();

    Ok(HttpResponseResult {
        status: status.as_u16(),
        status_text: status.canonical_reason().unwrap_or("").to_string(),
        ok: status.is_success(),
        security_headers: check_security_headers(&headers),
        headers,
        is_json: looks_like_json(&body),
        body,
        body_truncated: total > MAX_BODY_BYTES as u64,
        size_bytes: total,
        elapsed_ms: elapsed_ms(start),
        final_url: current.to_string(),
        redirect_chain: chain,
        http_version,
        remote_addr,
        ttfb_ms,
    })
}

/// Выполнить запрос с общим таймаутом (все хопы и чтение тела).
pub async fn execute(query: HttpRequestQuery) -> AppResult<HttpResponseResult> {
    let start = Instant::now();
    let limit = Duration::from_millis(query.timeout_ms.unwrap_or(TIMEOUT_MS_DEFAULT));
    tokio::time::timeout(limit, run(query, start))
        .await
        .map_err(|_| AppError::new("E_TIMEOUT", "Таймаут запроса"))?
}

#[tauri::command]
pub async fn httpinspect_send(
    state: State<'_, HttpInspectState>,
    query: HttpRequestQuery,
) -> AppResult<HttpResponseResult> {
    let id = query.request_id.clone();
    let cancel = Arc::new(Notify::new());
    if let (Some(id), Ok(mut m)) = (&id, state.pending.lock()) {
        m.insert(id.clone(), cancel.clone());
    }
    let result = tokio::select! {
        r = execute(query) => r,
        _ = cancel.notified() => Err(AppError::new("E_CANCELLED", "Запрос отменён")),
    };
    if let (Some(id), Ok(mut m)) = (&id, state.pending.lock()) {
        m.remove(id);
    }
    result
}

/// Отменить запрос в полёте. `false` — такого уже нет (завершился).
#[tauri::command]
pub fn httpinspect_cancel(state: State<'_, HttpInspectState>, query: CancelQuery) -> bool {
    match state
        .pending
        .lock()
        .ok()
        .and_then(|m| m.get(&query.request_id).cloned())
    {
        Some(n) => {
            n.notify_one();
            true
        }
        None => false,
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelQuery {
    pub request_id: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn url_gets_https_by_default() {
        assert_eq!(
            normalize_url("example.com/x").unwrap().as_str(),
            "https://example.com/x"
        );
        assert_eq!(normalize_url("HTTP://a.b").unwrap().scheme(), "http");
        assert!(normalize_url("  ").is_err());
    }

    #[test]
    fn headers_sorted_combined_cookies_separate() {
        let mut h = HeaderMap::new();
        h.append("X-B", HeaderValue::from_static("2"));
        h.append("x-a", HeaderValue::from_static("1"));
        h.append("x-a", HeaderValue::from_static("3"));
        h.append("set-cookie", HeaderValue::from_static("a=1"));
        h.append("set-cookie", HeaderValue::from_static("b=2"));
        let arr = headers_to_array(&h);
        let pairs: Vec<(&str, &str)> = arr
            .iter()
            .map(|x| (x.key.as_str(), x.value.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("set-cookie", "a=1"),
                ("set-cookie", "b=2"),
                ("x-a", "1, 3"),
                ("x-b", "2")
            ]
        );
    }

    #[test]
    fn security_check_and_json_detection() {
        let checks = check_security_headers(&[HttpHeader {
            key: "x-frame-options".into(),
            value: "DENY".into(),
        }]);
        assert_eq!(checks.len(), 7);
        assert!(checks
            .iter()
            .any(|c| c.name == "x-frame-options" && c.present));
        assert!(looks_like_json(" {\"a\":1} "));
        assert!(!looks_like_json("<html>"));
    }

    #[test]
    fn invalid_header_name_is_error() {
        assert!(build_headers(&[HttpHeader {
            key: "bad header".into(),
            value: "x".into()
        }])
        .is_err());
        assert!(build_headers(&[HttpHeader {
            key: "  ".into(),
            value: "x".into()
        }])
        .unwrap()
        .is_empty());
    }
}
