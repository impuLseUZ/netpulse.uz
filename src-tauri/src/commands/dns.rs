//! DNS Lookup — порт `services/dns.ts`.
//!
//! Системный резолвер или кастомный сервер. Каждый тип записи запрашивается
//! параллельно со своим таймаутом; ошибка одного типа (нет записей, таймаут)
//! даёт пустой список и не валит весь запрос — как в исходнике.

use std::net::{IpAddr, Ipv4Addr};
use std::time::{Duration, Instant};

use futures_util::future::join_all;
use hickory_resolver::TokioResolver;
use serde::{Deserialize, Serialize};

use crate::error::{AppError, AppResult};
use crate::net::{custom_resolver, dns_name, elapsed_ms, system_resolver};

const TIMEOUT: Duration = Duration::from_millis(5000);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[allow(clippy::upper_case_acronyms)]
pub enum DnsRecordType {
    A,
    AAAA,
    MX,
    NS,
    TXT,
    PTR,
}

/// Порядок как в `DNS_RECORD_TYPES`.
const ALL_TYPES: [DnsRecordType; 6] = [
    DnsRecordType::A,
    DnsRecordType::AAAA,
    DnsRecordType::MX,
    DnsRecordType::NS,
    DnsRecordType::TXT,
    DnsRecordType::PTR,
];

#[derive(Debug, Deserialize)]
#[serde(untagged)]
pub enum QueryType {
    One(DnsRecordType),
    /// Строка `"ALL"`.
    All(AllMarker),
}

#[derive(Debug, Deserialize)]
#[allow(clippy::upper_case_acronyms)]
pub enum AllMarker {
    ALL,
}

#[derive(Debug, Deserialize)]
pub struct DnsQuery {
    pub host: String,
    #[serde(rename = "type")]
    pub kind: QueryType,
    pub server: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct DnsRecord {
    #[serde(rename = "type")]
    pub kind: DnsRecordType,
    pub value: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub priority: Option<u16>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DnsLookupResult {
    pub host: String,
    pub server: String,
    pub records: Vec<DnsRecord>,
    pub elapsed_ms: u64,
}

fn rec(kind: DnsRecordType, value: String) -> DnsRecord {
    DnsRecord {
        kind,
        value,
        priority: None,
    }
}

/// Один тип записи. Любая ошибка или таймаут → пустой список.
async fn resolve_type(r: &TokioResolver, host: &str, kind: DnsRecordType) -> Vec<DnsRecord> {
    let fut = async {
        use DnsRecordType::*;
        let out: Vec<DnsRecord> = match kind {
            A => r
                .ipv4_lookup(host)
                .await
                .ok()?
                .iter()
                .map(|a| rec(A, a.0.to_string()))
                .collect(),
            AAAA => r
                .ipv6_lookup(host)
                .await
                .ok()?
                .iter()
                .map(|a| rec(AAAA, a.0.to_string()))
                .collect(),
            MX => {
                let mut mx: Vec<(u16, String)> = r
                    .mx_lookup(host)
                    .await
                    .ok()?
                    .iter()
                    .map(|m| (m.preference(), dns_name(m.exchange())))
                    .collect();
                mx.sort_by_key(|(p, _)| *p);
                mx.into_iter()
                    .map(|(p, ex)| DnsRecord {
                        kind: MX,
                        value: format!("{p} {ex}"),
                        priority: Some(p),
                    })
                    .collect()
            }
            NS => r
                .ns_lookup(host)
                .await
                .ok()?
                .iter()
                .map(|n| rec(NS, dns_name(&n.0)))
                .collect(),
            TXT => r
                .txt_lookup(host)
                .await
                .ok()?
                .iter()
                .map(|t| {
                    let joined: Vec<u8> = t
                        .txt_data()
                        .iter()
                        .flat_map(|c| c.iter().copied())
                        .collect();
                    rec(TXT, String::from_utf8_lossy(&joined).into_owned())
                })
                .collect(),
            // PTR ожидает IP; иначе Node отдаёт EINVAL → пустой список.
            PTR => {
                let ip: IpAddr = host.parse().ok()?;
                r.reverse_lookup(ip)
                    .await
                    .ok()?
                    .iter()
                    .map(|p| rec(PTR, dns_name(&p.0)))
                    .collect()
            }
        };
        Some(out)
    };
    tokio::time::timeout(TIMEOUT, fut)
        .await
        .ok()
        .flatten()
        .unwrap_or_default()
}

#[tauri::command]
pub async fn dns_lookup(query: DnsQuery) -> AppResult<DnsLookupResult> {
    let host = query.host.trim().to_string();
    if host.is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой запрос"));
    }
    let server = query
        .server
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let resolver = match server {
        Some(s) => custom_resolver(s, Duration::from_millis(2500), 2)?,
        None => system_resolver(Duration::from_millis(2500), 2)?,
    };

    // 'ALL' — основной набор; PTR только если введён IPv4 (как isValidIPv4 в исходнике).
    let types: Vec<DnsRecordType> = match query.kind {
        QueryType::One(t) => vec![t],
        QueryType::All(_) => {
            let is_v4 = host.parse::<Ipv4Addr>().is_ok();
            ALL_TYPES
                .into_iter()
                .filter(|t| *t != DnsRecordType::PTR || is_v4)
                .collect()
        }
    };

    let start = Instant::now();
    let groups = join_all(types.iter().map(|t| resolve_type(&resolver, &host, *t))).await;
    Ok(DnsLookupResult {
        server: server.unwrap_or("system").to_string(),
        host,
        records: groups.into_iter().flatten().collect(),
        elapsed_ms: elapsed_ms(start),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn query_type_parses_all_and_single() {
        let q: DnsQuery = serde_json::from_str(r#"{"host":"a.b","type":"ALL"}"#).unwrap();
        assert!(matches!(q.kind, QueryType::All(_)));
        let q: DnsQuery =
            serde_json::from_str(r#"{"host":"a.b","type":"MX","server":"8.8.8.8"}"#).unwrap();
        assert!(matches!(q.kind, QueryType::One(DnsRecordType::MX)));
        assert!(serde_json::from_str::<DnsQuery>(r#"{"host":"a","type":"SOA"}"#).is_err());
    }

    #[test]
    fn record_serializes_like_frontend_type() {
        let v = serde_json::to_value(DnsRecord {
            kind: DnsRecordType::MX,
            value: "10 mx".into(),
            priority: Some(10),
        })
        .unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "type": "MX", "value": "10 mx", "priority": 10 })
        );
        let v = serde_json::to_value(rec(DnsRecordType::A, "1.2.3.4".into())).unwrap();
        assert_eq!(v, serde_json::json!({ "type": "A", "value": "1.2.3.4" }));
    }
}
