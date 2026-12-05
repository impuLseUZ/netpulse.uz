//! IPv4-утилиты и разбор диапазонов — порт `shared/ipv4.ts`, `shared/scan-range.ts`
//! и `parseCustomRange` из `shared/portscan-presets.ts`.

use std::collections::BTreeSet;
use std::sync::OnceLock;

use regex::Regex;

use crate::error::{AppError, AppResult};

const MAX_HOSTS: u64 = 65_536; // защита от /8 и подобного

/// Как `isValidIPv4`: 4 октета по 1–3 цифры, 0..255. Ведущие нули допускаются
/// ("192.168.001.1"), в отличие от `Ipv4Addr::from_str`.
pub fn ipv4_to_int(ip: &str) -> Option<u32> {
    let parts: Vec<&str> = ip.trim().split('.').collect();
    if parts.len() != 4 {
        return None;
    }
    let mut acc: u32 = 0;
    for p in parts {
        if p.is_empty() || p.len() > 3 || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let n: u32 = p.parse().ok()?;
        if n > 255 {
            return None;
        }
        acc = (acc << 8) | n;
    }
    Some(acc)
}

#[cfg(test)]
pub fn is_valid_ipv4(ip: &str) -> bool {
    ipv4_to_int(ip).is_some()
}

pub fn int_to_ipv4(n: u32) -> String {
    std::net::Ipv4Addr::from(n).to_string()
}

pub fn prefix_to_mask(prefix: u32) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix)
    }
}

fn bad(msg: String) -> AppError {
    AppError::new("E_INVALID_RANGE", msg)
}

/// Одна часть ввода (без запятых) → диапазон [start, end].
fn parse_part(part: &str) -> AppResult<(u32, u32)> {
    let p = part.trim();

    if let Some((addr, pref)) = p.split_once('/') {
        let base = ipv4_to_int(addr).ok_or_else(|| bad(format!("Некорректный IP: {addr}")))?;
        let prefix: u32 = pref
            .trim()
            .parse()
            .ok()
            .filter(|n| *n <= 32)
            .ok_or_else(|| bad(format!("Некорректный префикс: /{pref}")))?;
        let mask = prefix_to_mask(prefix);
        let network = base & mask;
        let broadcast = network | !mask;
        // /31 и /32 — как есть, иначе без адреса сети и broadcast.
        return Ok(if prefix >= 31 {
            (network, broadcast)
        } else {
            (network + 1, broadcast - 1)
        });
    }

    if p.contains('-') {
        let mut it = p.split('-').map(str::trim);
        let a = it.next().unwrap_or("");
        let b = it.next().unwrap_or("");
        let start = ipv4_to_int(a).ok_or_else(|| bad(format!("Некорректный IP: {a}")))?;
        let end = if let Some(e) = ipv4_to_int(b) {
            e
        } else if !b.is_empty() && b.len() <= 3 && b.bytes().all(|c| c.is_ascii_digit()) {
            // "192.168.1.1-254" — заменяем последний октет
            let last: u32 = b.parse().unwrap_or(256);
            if last > 255 {
                return Err(bad(format!("Некорректный конец диапазона: {b}")));
            }
            (start & 0xffff_ff00) | last
        } else {
            return Err(bad(format!("Некорректный диапазон: {p}")));
        };
        if start > end {
            return Err(bad(format!("Начало диапазона больше конца: {p}")));
        }
        return Ok((start, end));
    }

    if let Some(n) = ipv4_to_int(p) {
        return Ok((n, n));
    }
    Err(bad(format!("Не удалось разобрать: {p}")))
}

/// Полный ввод (через запятую) → отсортированный список IP без повторов.
pub fn parse_range(input: &str) -> AppResult<Vec<String>> {
    let parts: Vec<&str> = input
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if parts.is_empty() {
        return Err(bad("Пустой диапазон".into()));
    }
    let mut ints: BTreeSet<u32> = BTreeSet::new();
    for part in parts {
        let (start, end) = parse_part(part)?;
        if u64::from(end) - u64::from(start) + 1 > MAX_HOSTS {
            return Err(bad(format!(
                "Слишком большой диапазон (>{MAX_HOSTS} адресов)"
            )));
        }
        ints.extend(start..=end);
        if ints.len() as u64 > MAX_HOSTS {
            return Err(bad(format!("Слишком много адресов (>{MAX_HOSTS})")));
        }
    }
    Ok(ints.into_iter().map(int_to_ipv4).collect())
}

/// `parseInt()` JS: ведущие пробелы, затем цифры до первой не-цифры; NaN → None.
fn parse_int_prefix(s: &str) -> Option<i64> {
    let t = s.trim_start();
    let (sign, digits) = match t.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, t.strip_prefix('+').unwrap_or(t)),
    };
    let end = digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(digits.len());
    if end == 0 {
        return None;
    }
    digits[..end].parse::<i64>().ok().map(|n| n * sign)
}

/// `parseCustomRange("22,80,443,8000-8010")` → отсортированный список без дублей.
/// Некорректные куски молча пропускаются, диапазоны обрезаются до 1..65535.
pub fn parse_custom_ports(input: &str) -> Vec<u16> {
    let mut set: BTreeSet<u16> = BTreeSet::new();
    for chunk in input.split(',') {
        let part = chunk.trim();
        if part.is_empty() {
            continue;
        }
        static RANGE: OnceLock<Regex> = OnceLock::new();
        let re = RANGE.get_or_init(|| Regex::new(r"^(\d+)\s*-\s*(\d+)$").expect("static regex"));
        let range = re.captures(part).map(|c| {
            (
                c[1].parse::<u64>().unwrap_or(u64::MAX),
                c[2].parse::<u64>().unwrap_or(u64::MAX),
            )
        });
        if let Some((from, to)) = range {
            let from = from.max(1);
            let to = to.min(65535);
            if from <= to {
                set.extend((from as u16)..=(to as u16));
            }
        } else if let Some(n) = parse_int_prefix(part) {
            if (1..=65535).contains(&n) {
                set.insert(n as u16);
            }
        }
    }
    set.into_iter().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipv4_validation_matches_js() {
        assert_eq!(ipv4_to_int("192.168.001.1"), Some(0xC0A8_0101));
        assert!(!is_valid_ipv4("256.1.1.1"));
        assert!(!is_valid_ipv4("1.2.3"));
        assert!(!is_valid_ipv4("1.2.3.4.5"));
        assert!(!is_valid_ipv4("1.2.3.a"));
        assert!(!is_valid_ipv4("1.2.3.0001"));
    }

    #[test]
    fn cidr_excludes_network_and_broadcast() {
        let r = parse_range("192.168.1.0/30").unwrap();
        assert_eq!(r, ["192.168.1.1", "192.168.1.2"]);
        assert_eq!(parse_range("10.0.0.5/32").unwrap(), ["10.0.0.5"]);
        assert_eq!(
            parse_range("10.0.0.4/31").unwrap(),
            ["10.0.0.4", "10.0.0.5"]
        );
        assert_eq!(parse_range("192.168.1.77/24").unwrap().len(), 254);
    }

    #[test]
    fn dash_ranges_lists_and_dedupe() {
        assert_eq!(
            parse_range("10.0.0.1-3").unwrap(),
            ["10.0.0.1", "10.0.0.2", "10.0.0.3"]
        );
        assert_eq!(
            parse_range("10.0.0.3-10.0.0.4, 10.0.0.1, 10.0.0.3").unwrap(),
            ["10.0.0.1", "10.0.0.3", "10.0.0.4"]
        );
    }

    #[test]
    fn range_errors() {
        assert!(parse_range("").is_err());
        assert!(parse_range("10.0.0.5-10.0.0.1").is_err());
        assert!(parse_range("10.0.0.1-300").is_err());
        assert!(parse_range("10.0.0.0/33").is_err());
        assert!(parse_range("10.0.0.0/8").is_err());
        assert!(parse_range("example.com").is_err());
    }

    #[test]
    fn custom_ports() {
        assert_eq!(
            parse_custom_ports("443, 22,80,8000-8002,80"),
            [22, 80, 443, 8000, 8001, 8002]
        );
        assert_eq!(
            parse_custom_ports("0-3, 65534-70000, abc, 99999, 25x"),
            [1, 2, 3, 25, 65534, 65535]
        );
        assert!(parse_custom_ports("").is_empty());
    }
}
