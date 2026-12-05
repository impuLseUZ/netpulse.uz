//! Общие сетевые помощники для командных модулей: DNS-резолверы и HTTP-клиент.

use std::net::{IpAddr, SocketAddr};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

use hickory_resolver::config::{NameServerConfigGroup, ResolveHosts, ResolverConfig};
use hickory_resolver::name_server::TokioConnectionProvider;
use hickory_resolver::TokioResolver;

use crate::error::{AppError, AppResult};

/// User-Agent для исходящих HTTP-запросов бэкенда.
pub const USER_AGENT: &str = concat!("NetPulse/", env!("CARGO_PKG_VERSION"));

/// Миллисекунды с момента `start` — аналог `Date.now() - start`.
pub fn elapsed_ms(start: Instant) -> u64 {
    start.elapsed().as_millis() as u64
}

/// Резолвер с системными DNS-серверами (аналог `dns.promises` в Node).
///
/// Hosts-файл не используется: `dns.resolve*` в Node ходит строго в DNS, и
/// инструмент должен показывать ответ DNS-сервера, а не локальные подмены.
pub fn system_resolver(timeout: Duration, attempts: usize) -> AppResult<TokioResolver> {
    let mut builder = TokioResolver::builder_tokio().map_err(|e| {
        AppError::new(
            "E_DNS_CONFIG",
            format!("Не удалось прочитать системные настройки DNS: {e}"),
        )
    })?;
    tune(builder.options_mut(), timeout, attempts);
    Ok(builder.build())
}

/// Резолвер с явно заданным сервером (аналог `new Resolver().setServers([server])`).
/// Принимает `IP`, `IP:port` и `[IPv6]:port`; без порта — 53.
pub fn custom_resolver(
    server: &str,
    timeout: Duration,
    attempts: usize,
) -> AppResult<TokioResolver> {
    let addr = parse_dns_server(server).ok_or_else(|| {
        AppError::new(
            "E_INVALID_IP",
            format!("Некорректный адрес DNS-сервера: {server}"),
        )
    })?;
    let group = NameServerConfigGroup::from_ips_clear(&[addr.ip()], addr.port(), true);
    let config = ResolverConfig::from_parts(None, vec![], group);
    let mut builder =
        TokioResolver::builder_with_config(config, TokioConnectionProvider::default());
    tune(builder.options_mut(), timeout, attempts);
    Ok(builder.build())
}

fn tune(opts: &mut hickory_resolver::config::ResolverOpts, timeout: Duration, attempts: usize) {
    opts.timeout = timeout;
    opts.attempts = attempts;
    opts.use_hosts_file = ResolveHosts::Never;
}

pub fn parse_dns_server(raw: &str) -> Option<SocketAddr> {
    let s = raw.trim();
    if let Ok(ip) = s.parse::<IpAddr>() {
        return Some(SocketAddr::new(ip, 53));
    }
    s.parse::<SocketAddr>().ok()
}

/// Имя DNS в ASCII (punycode, как отдаёт Node) без завершающей точки.
pub fn dns_name(name: &hickory_resolver::proto::rr::Name) -> String {
    name.to_ascii().trim_end_matches('.').to_string()
}

/// Общий HTTP-клиент для служебных запросов (IP-сервисы, crt.sh).
/// Редиректы следуются, как у `fetch()` по умолчанию; таймауты задаёт вызывающий.
pub fn http_client() -> &'static reqwest::Client {
    static CLIENT: OnceLock<reqwest::Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(USER_AGENT)
            .build()
            .expect("HTTP client must build with static config")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dns_server_forms() {
        assert_eq!(
            parse_dns_server("8.8.8.8"),
            Some("8.8.8.8:53".parse().unwrap())
        );
        assert_eq!(
            parse_dns_server(" 1.1.1.1:5353 "),
            Some("1.1.1.1:5353".parse().unwrap())
        );
        assert_eq!(
            parse_dns_server("2001:4860:4860::8888"),
            Some("[2001:4860:4860::8888]:53".parse().unwrap())
        );
        assert_eq!(
            parse_dns_server("[::1]:53"),
            Some("[::1]:53".parse().unwrap())
        );
        assert_eq!(parse_dns_server("dns.google"), None);
    }
}
