//! WHOIS — порт `services/whois.ts` + логики npm-пакета `whois` 2.16.1, на которую
//! он опирался. TCP/43, без API-ключей.
//!
//! Поведение пакета, перенесённое 1:1:
//!  - сервер выбирается по таблице `data/whois-servers.json` (взята из пакета,
//!    лицензия рядом): для IP — запись `_.ip` (ARIN), для домена — отрезаем левые
//!    метки, пока не найдём TLD/SLD в таблице (`null` в таблице = «нет сервера»);
//!  - запрос — шаблон `query` сервера (по умолчанию `"$addr\r\n"`), домен в punycode,
//!    если у сервера не выключен `punycode`;
//!  - ответ читается до закрытия соединения; затем до `follow` (= 2) раз следуем за
//!    referral-сервером из ответа. Результат — ответ ПОСЛЕДНЕГО сервера (как без `verbose`);
//!  - таймаут — бездействие сокета (`socket.setTimeout`), 8 с.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use tokio::time::timeout;

use crate::error::{AppError, AppResult};
use crate::net::elapsed_ms;

const TIMEOUT: Duration = Duration::from_millis(8000);
const FOLLOW: u32 = 2;
/// Защита от бесконечного ответа: обычный WHOIS — единицы КБ.
const MAX_RESPONSE: usize = 1024 * 1024;

#[derive(Debug, Deserialize)]
pub struct WhoisQuery {
    pub query: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WhoisResult {
    pub query: String,
    pub raw: String,
    pub elapsed_ms: u64,
}

#[derive(Debug, Clone, PartialEq)]
struct Server {
    host: String,
    port: u16,
    query: String,
    punycode: bool,
}

impl Server {
    /// `parseServer("host[:port]")` + `withServerDefaults`.
    fn parse(s: &str) -> Option<Self> {
        let mut parts = s.split(':');
        let host = parts.next()?.trim().to_string();
        if host.is_empty() {
            return None;
        }
        let port = parts.next().and_then(|p| p.parse().ok()).unwrap_or(43);
        Some(Self {
            host,
            port,
            query: "$addr\r\n".into(),
            punycode: true,
        })
    }

    fn from_value(v: &Value) -> Option<Self> {
        match v {
            Value::String(s) => Self::parse(s),
            Value::Object(o) => {
                let mut s = Self::parse(o.get("host")?.as_str()?)?;
                if let Some(p) = o.get("port").and_then(Value::as_u64) {
                    s.port = p as u16;
                }
                if let Some(q) = o.get("query").and_then(Value::as_str) {
                    s.query = q.to_string();
                }
                if o.get("punycode") == Some(&Value::Bool(false)) {
                    s.punycode = false;
                }
                Some(s)
            }
            _ => None,
        }
    }
}

fn servers() -> &'static HashMap<String, Value> {
    static TABLE: OnceLock<HashMap<String, Value>> = OnceLock::new();
    TABLE.get_or_init(|| {
        serde_json::from_str(include_str!("../../data/whois-servers.json"))
            .expect("bundled whois-servers.json must be valid")
    })
}

/// Выбор сервера для запроса (ветка `if (!server)` в `lookup()` пакета).
fn pick_server(addr: &str) -> AppResult<Server> {
    if addr.contains('@') {
        return Err(AppError::new(
            "E_WHOIS",
            "lookup: email addresses not supported",
        ));
    }
    let table = servers();
    if addr.parse::<IpAddr>().is_ok() {
        let mut s = table
            .get("_")
            .and_then(|v| v.get("ip"))
            .and_then(Server::from_value)
            .ok_or_else(|| AppError::internal("whois table has no IP server"))?;
        s.punycode = false;
        return Ok(s);
    }
    // url.domainToASCII() → "" для невалидного имени; дальше цикл не найдёт сервер.
    let mut tld = idna::domain_to_ascii(addr).unwrap_or_default();
    while !tld.is_empty() {
        if let Some(s) = table.get(&tld).and_then(Server::from_value) {
            return Ok(s);
        }
        tld = match tld.split_once('.') {
            Some((_, rest)) => rest.to_string(),
            None => String::new(),
        };
    }
    Err(AppError::new(
        "E_WHOIS",
        "lookup: no whois server is known for this kind of object",
    ))
}

/// `extractReferralServer()` пакета. Пустое значение считаем «нет referral»:
/// пакет в этом случае пытался бы подключиться к хосту "" — заведомая ошибка.
fn extract_referral(data: &str, current: &Server) -> Option<Server> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(
            r"(ReferralServer|Registrar Whois|Whois Server|WHOIS Server|Registrar WHOIS Server|refer):[^\S\n]*((?:r?whois|https?)://)?([0-9A-Za-z.\-_]*(:\d+)?)",
        )
        .expect("static regex")
    });
    let text = data.replace('\r', "");
    let caps = re.captures(&text)?;
    static STRIP: OnceLock<Regex> = OnceLock::new();
    let strip = STRIP.get_or_init(|| Regex::new(r"^[:\s]+|^https?[:/]+").expect("static regex"));
    // .replace(/^[:\s]+/, "").replace(/^https?[:\/]+/, "")
    let value = caps.get(3).map(|m| m.as_str()).unwrap_or("");
    let value = strip.replace(value, "");
    let value = strip.replace(&value, "").into_owned();
    if value == current.host {
        return None;
    }
    Server::parse(&value)
}

fn io_message(e: std::io::Error) -> AppError {
    AppError::new("E_WHOIS", e.to_string())
}

/// Один запрос к одному серверу: подключиться, отправить строку, читать до EOF.
async fn query_server(server: &Server, addr: &str, use_punycode: bool) -> AppResult<String> {
    let timeout_err = || AppError::new("E_TIMEOUT", "lookup: timeout");
    let mut stream = timeout(
        TIMEOUT,
        TcpStream::connect((server.host.as_str(), server.port)),
    )
    .await
    .map_err(|_| timeout_err())?
    .map_err(io_message)?;

    let idn = if server.punycode && use_punycode {
        idna::domain_to_ascii(addr).unwrap_or_default()
    } else {
        addr.to_string()
    };
    let line = server.query.replace("$addr", &idn);
    timeout(TIMEOUT, stream.write_all(line.as_bytes()))
        .await
        .map_err(|_| timeout_err())?
        .map_err(io_message)?;

    let mut data = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = timeout(TIMEOUT, stream.read(&mut buf))
            .await
            .map_err(|_| timeout_err())?
            .map_err(io_message)?;
        if n == 0 {
            break;
        }
        data.extend_from_slice(&buf[..n]);
        if data.len() > MAX_RESPONSE {
            break;
        }
    }
    Ok(String::from_utf8_lossy(&data).into_owned())
}

async fn lookup(addr: &str) -> AppResult<String> {
    let mut server = pick_server(addr)?;
    // Для IP пакет выключает punycode на весь запрос, включая referral-хопы.
    let use_punycode = addr.parse::<IpAddr>().is_err();
    let mut follow = FOLLOW;
    loop {
        let data = query_server(&server, addr, use_punycode).await?;
        if follow == 0 {
            return Ok(data);
        }
        match extract_referral(&data, &server) {
            Some(next) => {
                server = next;
                follow -= 1;
            }
            None => return Ok(data),
        }
    }
}

#[tauri::command]
pub async fn dns_whois(query: WhoisQuery) -> AppResult<WhoisResult> {
    // URL → домен; регистр и IDN не трогаем — это делает `lookup` под конкретный сервер.
    let Some(q) = crate::net::host_part(&query.query) else {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой запрос WHOIS"));
    };
    let start = Instant::now();
    let raw = lookup(&q).await?;
    Ok(WhoisResult {
        query: q,
        raw,
        elapsed_ms: elapsed_ms(start),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_tld_server_with_custom_query() {
        let s = pick_server("www.google.com").unwrap();
        assert_eq!(s.host, "whois.verisign-grs.com");
        assert_eq!(s.query, "DOMAIN $addr\r\n");
        assert_eq!(s.port, 43);
    }

    #[test]
    fn picks_ip_server_without_punycode() {
        let s = pick_server("8.8.8.8").unwrap();
        assert_eq!(s.host, "whois.arin.net");
        assert_eq!(s.query, "n + $addr\r\n");
        assert!(!s.punycode);
    }

    #[test]
    fn null_entry_means_no_server() {
        // "ar": null в таблице → после отрезания меток сервер не найден.
        assert!(pick_server("example.ar").is_err());
        assert!(pick_server("user@example.com").is_err());
    }

    #[test]
    fn idn_domain_is_punycoded_for_lookup() {
        let s = pick_server("пример.рф").unwrap();
        assert!(!s.host.is_empty());
    }

    #[test]
    fn referral_extraction() {
        let cur = Server::parse("whois.iana.org").unwrap();
        let data = "domain: COM\r\nrefer:        whois.verisign-grs.com\r\n";
        assert_eq!(
            extract_referral(data, &cur).unwrap().host,
            "whois.verisign-grs.com"
        );

        let data = "Registrar WHOIS Server: whois.markmonitor.com\n";
        assert_eq!(
            extract_referral(data, &cur).unwrap().host,
            "whois.markmonitor.com"
        );

        let data = "ReferralServer: rwhois://rwhois.example.net:4321\n";
        let s = extract_referral(data, &cur).unwrap();
        assert_eq!((s.host.as_str(), s.port), ("rwhois.example.net", 4321));

        // Ссылка на текущий сервер и пустое значение — не referral.
        assert!(extract_referral("refer: whois.iana.org\n", &cur).is_none());
        assert!(extract_referral("Registrar WHOIS Server: \n", &cur).is_none());
    }
}
