//! ICMP-движок — порт `services/ping-probe.ts` и raw-части `services/trace-route.ts`.
//!
//! Приоритет — собственные ICMP-сокеты (surge-ping): быстро и без запуска процессов.
//! Права: Windows — администратор (RAW); macOS — непривилегированный DGRAM-ICMP;
//! Linux — DGRAM при разрешённом `net.ipv4.ping_group_range`, иначе root/CAP_NET_RAW.
//! Не открылся сокет → тихий fallback на системный `ping` (инвариант №2 из ТЗ).
//!
//! Примечание по исходнику: в Electron-версии raw-движок (`net-ping`) фактически
//! никогда не работал — пакета не было в зависимостях, и всегда срабатывал fallback.

use std::net::IpAddr;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

use futures_util::future::join_all;
use serde::Serialize;
use surge_ping::{Client, Config, IcmpPacket, PingIdentifier, PingSequence, ICMP};

use crate::adapters::ping_parse::parse_ping_output;
use crate::adapters::platform::{os_family, ping_args};
use crate::proc;

const PAYLOAD: [u8; 56] = [0; 56];
const ICMP_ECHO_REPLY: u8 = 0;
const ICMP_TIME_EXCEEDED: u8 = 11;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum PingMethod {
    Raw,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct ProbeResult {
    pub alive: bool,
    pub time_ms: Option<f64>,
}

/// Пытается открыть ICMP-сокет. `None` — нет прав/поддержки.
fn raw_client(ttl: Option<u32>) -> Option<Client> {
    let mut b = Config::builder().kind(ICMP::V4);
    // Windows: raw-сокет без bind() не принимает пакеты (recvfrom → WSAEINVAL).
    #[cfg(windows)]
    {
        b = b.bind(std::net::SocketAddr::from(([0, 0, 0, 0], 0)));
    }
    if let Some(t) = ttl {
        b = b.ttl(t);
    }
    Client::new(&b.build()).ok()
}

fn round1(ms: f64) -> f64 {
    (ms * 10.0).round() / 10.0
}

pub struct PingProbe {
    timeout: Duration,
    raw: Option<Client>,
    ident: u16,
    seq: AtomicU16,
}

impl PingProbe {
    /// raw, если возможно (и разрешено `prefer_raw`), иначе системный ping.
    pub fn new(timeout: Duration, prefer_raw: bool) -> Self {
        let raw = if prefer_raw { raw_client(None) } else { None };
        Self {
            timeout,
            raw,
            ident: rand_ident(),
            seq: AtomicU16::new(0),
        }
    }

    pub fn method(&self) -> PingMethod {
        if self.raw.is_some() {
            PingMethod::Raw
        } else {
            PingMethod::System
        }
    }

    pub async fn ping(&self, host: &str) -> ProbeResult {
        match (&self.raw, host.parse::<IpAddr>()) {
            (Some(client), Ok(ip)) => self.ping_raw(client, ip).await,
            _ => system_ping(host, self.timeout).await,
        }
    }

    async fn ping_raw(&self, client: &Client, ip: IpAddr) -> ProbeResult {
        let seq = self.seq.fetch_add(1, Ordering::Relaxed);
        let mut pinger = client.pinger(ip, PingIdentifier(self.ident)).await;
        pinger.timeout(self.timeout);
        match pinger.ping(PingSequence(seq), &PAYLOAD).await {
            Ok((IcmpPacket::V4(p), rtt)) if p.get_icmp_type().0 == ICMP_ECHO_REPLY => ProbeResult {
                alive: true,
                time_ms: Some(round1(rtt.as_secs_f64() * 1000.0)),
            },
            Ok((IcmpPacket::V6(_), rtt)) => ProbeResult {
                alive: true,
                time_ms: Some(round1(rtt.as_secs_f64() * 1000.0)),
            },
            // Unreachable и прочие ICMP-ошибки, таймаут — хост не ответил.
            _ => ProbeResult::default(),
        }
    }
}

fn rand_ident() -> u16 {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0);
    (nanos ^ std::process::id()) as u16
}

/// Системный ping (1 пакет) через `proc::run` — всегда доступен.
pub async fn system_ping(host: &str, timeout: Duration) -> ProbeResult {
    let out = system_ping_full(host, timeout, Duration::from_millis(1500)).await;
    ProbeResult {
        alive: out.0.alive,
        time_ms: out.0.time_ms,
    }
}

/// Полный разбор системного ping + сырой вывод (для страницы Ping).
pub async fn system_ping_full(
    host: &str,
    timeout: Duration,
    grace: Duration,
) -> (crate::adapters::ping_parse::ParsedPing, String) {
    let ms = timeout.as_millis() as u64;
    let spec = ping_args(host, ms);
    let res = proc::run(spec.cmd, &spec.args, timeout + grace).await;
    (
        parse_ping_output(&res.stdout, res.code, res.timed_out, os_family()),
        res.stdout,
    )
}

/// Хоп raw-маршрута.
#[derive(Debug, Clone, PartialEq)]
pub struct RawHop {
    pub hop: u32,
    pub ip: Option<String>,
}

/// Raw-трассировка инкрементом TTL (аналог `session.traceRoute` в net-ping).
///
/// Все TTL опрашиваются параллельно, каждый своим сокетом. Маршрут обрезается на
/// первом хопе, где ответила сама цель. `None` — сокет не открылся или не пришло
/// ни одного ответа (например, DGRAM-сокет Linux не видит Time Exceeded) → вызывающий
/// уходит в системный tracert/traceroute.
pub async fn trace_raw(target: IpAddr, max_hops: u32, timeout: Duration) -> Option<Vec<RawHop>> {
    // Проверяем права до массового открытия сокетов.
    raw_client(Some(1))?;
    let ident_base = rand_ident();

    let probes = (1..=max_hops).map(|ttl| async move {
        let Some(client) = raw_client(Some(ttl)) else {
            return (ttl, None, false);
        };
        let mut pinger = client
            .pinger(target, PingIdentifier(ident_base.wrapping_add(ttl as u16)))
            .await;
        pinger.timeout(timeout);
        match pinger.ping(PingSequence(ttl as u16), &PAYLOAD).await {
            Ok((IcmpPacket::V4(p), _)) => {
                let kind = p.get_icmp_type().0;
                let reached = kind == ICMP_ECHO_REPLY;
                let ip =
                    (reached || kind == ICMP_TIME_EXCEEDED).then(|| p.get_source().to_string());
                (ttl, ip, reached)
            }
            _ => (ttl, None, false),
        }
    });
    let mut results = join_all(probes).await;
    results.sort_by_key(|r| r.0);

    let mut hops = Vec::new();
    for (ttl, ip, reached) in results {
        hops.push(RawHop { hop: ttl, ip });
        if reached {
            break;
        }
    }
    hops.iter().any(|h| h.ip.is_some()).then_some(hops)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_ping_with_either_engine() {
        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let probe = PingProbe::new(Duration::from_millis(1000), true);
            let r = probe.ping("127.0.0.1").await;
            println!("method={:?} result={r:?}", probe.method());
            assert!(r.alive);
            let sys = system_ping("127.0.0.1", Duration::from_millis(1000)).await;
            assert!(sys.alive);
        });
    }
}
