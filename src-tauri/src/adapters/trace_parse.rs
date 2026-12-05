//! Парсинг вывода tracert (Windows) / traceroute (unix) — порт `adapters/trace-parse.ts`.
//! Возвращает упорядоченный список хопов; `ip: None`, если узел не ответил ('*').

use std::sync::OnceLock;

use regex::Regex;

#[derive(Debug, Clone, PartialEq)]
pub struct ParsedHop {
    pub hop: u32,
    pub ip: Option<String>,
    /// Первое измеренное время, мс (если было).
    pub ms: Option<f64>,
}

pub fn parse_trace_output(output: &str) -> Vec<ParsedHop> {
    static HOP: OnceLock<Regex> = OnceLock::new();
    static IPV4: OnceLock<Regex> = OnceLock::new();
    static MS: OnceLock<Regex> = OnceLock::new();
    let hop_re = HOP.get_or_init(|| Regex::new(r"^(\d+)\s").expect("static regex"));
    let ip_re = IPV4
        .get_or_init(|| Regex::new(r"(\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3})").expect("static regex"));
    let ms_re = MS.get_or_init(|| Regex::new(r"(?i)([\d.]+)\s*ms").expect("static regex"));

    output
        .lines()
        .filter_map(|line| {
            let t = line.trim();
            let hop: u32 = hop_re.captures(t)?[1].parse().ok()?;
            let ip = ip_re.captures(t).map(|c| c[1].to_string());
            let ms = ms_re.captures(t).and_then(|c| c[1].parse().ok());
            // Только звёздочки — узел не ответил.
            let all_stars = ip.is_none() && t.contains('*');
            Some(ParsedHop {
                hop,
                ip: if all_stars { None } else { ip },
                ms,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_tracert() {
        let out = "\r\nTracing route to 8.8.8.8 over a maximum of 30 hops\r\n\r\n  1    <1 ms    <1 ms    <1 ms  192.168.1.1 \r\n  2     *        *        *     Request timed out.\r\n  3    12 ms    11 ms    12 ms  8.8.8.8 \r\n\r\nTrace complete.\r\n";
        let h = parse_trace_output(out);
        assert_eq!(h.len(), 3);
        assert_eq!(
            h[0],
            ParsedHop {
                hop: 1,
                ip: Some("192.168.1.1".into()),
                ms: Some(1.0)
            }
        );
        assert_eq!((h[1].hop, h[1].ip.clone()), (2, None));
        assert_eq!((h[2].ip.as_deref(), h[2].ms), (Some("8.8.8.8"), Some(12.0)));
    }

    #[test]
    fn windows_tracert_russian_header_ignored() {
        let out = "Трассировка маршрута к dns.google [8.8.8.8]\r\nс максимальным числом прыжков 30:\r\n\r\n  1     1 ms     1 ms     1 ms  10.0.0.1\r\n  2     *        *        *     Превышен интервал ожидания для запроса.\r\n";
        let h = parse_trace_output(out);
        assert_eq!(h.len(), 2);
        assert_eq!(h[1].ip, None);
    }

    #[test]
    fn unix_traceroute() {
        let out = "traceroute to 1.1.1.1 (1.1.1.1), 30 hops max, 60 byte packets\n 1  192.168.0.1  0.512 ms  0.480 ms  0.470 ms\n 2  * * *\n 3  1.1.1.1  9.101 ms  9.050 ms  9.020 ms\n";
        let h = parse_trace_output(out);
        assert_eq!(h.len(), 3);
        assert_eq!(
            (h[0].ip.as_deref(), h[0].ms),
            (Some("192.168.0.1"), Some(0.512))
        );
        assert_eq!(h[1].ip, None);
    }
}
