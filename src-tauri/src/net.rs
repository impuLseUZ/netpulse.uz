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

/// Резолвер к публичному серверу строго по TCP (порт 53).
///
/// Для массовых проверок: UDP-всплески режут домашние роутеры и NAT (каждый запрос —
/// новый UDP-«поток»), а TCP-соединения к публичному резолверу переиспользуются и
/// ответы не теряются.
pub fn tcp_resolver(ip: IpAddr, timeout: Duration, attempts: usize) -> TokioResolver {
    let mut server = hickory_resolver::config::NameServerConfig::new(
        SocketAddr::new(ip, 53),
        hickory_resolver::proto::xfer::Protocol::Tcp,
    );
    server.trust_negative_responses = true;
    let config =
        ResolverConfig::from_parts(None, vec![], NameServerConfigGroup::from(vec![server]));
    let mut builder =
        TokioResolver::builder_with_config(config, TokioConnectionProvider::default());
    tune(builder.options_mut(), timeout, attempts);
    builder.build()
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

// ── Хост из пользовательского ввода ────────────────────────────────────────

/// Часть с хостом из того, что вставил пользователь, без изменения регистра:
/// `https://user@site:8443/path?q#f` → `site`, `[2001:db8::1]:80` → `2001:db8::1`.
/// Схема, логин, путь, запрос, фрагмент, порт и завершающая точка отбрасываются.
pub fn host_part(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some((_, rest)) = s.split_once("://") {
        s = rest;
    }
    s = s.split(['/', '?', '#', '\\']).next().unwrap_or("");
    if let Some((_, host)) = s.rsplit_once('@') {
        s = host;
    }
    if s.parse::<IpAddr>().is_ok() {
        return Some(s.to_string());
    }
    if let Some(rest) = s.strip_prefix('[') {
        return rest
            .split(']')
            .next()
            .filter(|h| h.parse::<IpAddr>().is_ok())
            .map(str::to_string);
    }
    // host:port — ровно одно двоеточие (у IPv6 без скобок их больше, он разобран выше).
    if s.matches(':').count() == 1 {
        s = s.split(':').next().unwrap_or("");
    }
    let s = s.trim_end_matches('.');
    (!s.is_empty() && !s.contains(char::is_whitespace)).then(|| s.to_string())
}

/// Хост для сетевых запросов: [`host_part`] + нижний регистр, а для
/// интернационализированных имён — punycode (`пример.рф` → `xn--e1afmkfd.xn--p1ai`).
/// ASCII-имена в IDNA не пропускаются, чтобы не отсекать `_dmarc.example.com` и т.п.
pub fn host_from_input(raw: &str) -> Option<String> {
    let s = host_part(raw)?;
    if s.parse::<IpAddr>().is_ok() {
        return Some(s);
    }
    if s.is_ascii() {
        return Some(s.to_ascii_lowercase());
    }
    idna::domain_to_ascii(&s).ok().filter(|h| !h.is_empty())
}

/// [`host_from_input`] с ошибкой `E_INVALID_INPUT` для пустого или негодного ввода.
pub fn require_host(raw: &str) -> AppResult<String> {
    host_from_input(raw)
        .ok_or_else(|| AppError::new("E_INVALID_INPUT", "Укажите домен или IP-адрес"))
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

    #[test]
    fn hosts_from_pasted_input() {
        let h = |s: &str| host_from_input(s);
        for (input, want) in [
            ("https://bsmi.uz", "bsmi.uz"),
            ("https://bsmi.uz/", "bsmi.uz"),
            ("HTTP://BSMI.uz/path?q=1#top", "bsmi.uz"),
            ("bsmi.uz", "bsmi.uz"),
            ("  bsmi.uz.  ", "bsmi.uz"),
            ("bsmi.uz:443", "bsmi.uz"),
            ("https://user:pass@Example.com:8443/a?b", "example.com"),
            ("ftp://files.example.com", "files.example.com"),
            ("_dmarc.example.com", "_dmarc.example.com"),
            ("8.8.8.8", "8.8.8.8"),
            ("http://8.8.8.8:8080/x", "8.8.8.8"),
            ("2001:db8::1", "2001:db8::1"),
            ("[2001:db8::1]:80", "2001:db8::1"),
            ("http://[2001:db8::1]/", "2001:db8::1"),
            ("пример.рф", "xn--e1afmkfd.xn--p1ai"),
            ("https://пример.рф/путь", "xn--e1afmkfd.xn--p1ai"),
        ] {
            assert_eq!(h(input).as_deref(), Some(want), "input: {input}");
        }
        for bad in [
            "",
            "   ",
            "https://",
            "https:///path",
            "[not-ip]",
            "a b.com",
        ] {
            assert_eq!(h(bad), None, "input: {bad:?}");
        }
        assert_eq!(
            host_part("https://Example.COM/x").as_deref(),
            Some("Example.COM")
        );
        assert!(require_host("https://").is_err());
    }
}
