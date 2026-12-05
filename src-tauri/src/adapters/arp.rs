//! Чтение ARP-таблицы — порт `adapters/arp.ts`.
//! Возвращает пары IP → MAC (нижний регистр, разделитель ':') в порядке вывода `arp -a`.

use std::sync::OnceLock;
use std::time::Duration;

use regex::Regex;

use super::platform::{arp_args, os_family, OsFamily};
use crate::proc;

/// Нормализует MAC к виду aa:bb:cc:dd:ee:ff.
pub fn normalize_mac(raw: &str) -> Option<String> {
    let hex: String = raw.chars().filter(|c| c.is_ascii_hexdigit()).collect();
    if hex.len() != 12 {
        return None;
    }
    let lower = hex.to_lowercase();
    Some(
        (0..6)
            .map(|i| &lower[i * 2..i * 2 + 2])
            .collect::<Vec<_>>()
            .join(":"),
    )
}

/// Разбор вывода `arp -a`; форматы Windows и Unix различаются.
/// Повтор IP перезаписывает MAC, сохраняя позицию первого появления (как `Map.set`).
pub fn parse_arp_table(output: &str, os: OsFamily) -> Vec<(String, String)> {
    static WIN: OnceLock<Regex> = OnceLock::new();
    static UNIX: OnceLock<Regex> = OnceLock::new();
    let re = match os {
        // "  192.168.1.1     aa-bb-cc-dd-ee-ff   dynamic"
        OsFamily::Win => WIN.get_or_init(|| {
            Regex::new(r"(\d{1,3}(?:\.\d{1,3}){3})\s+([0-9a-fA-F]{2}(?:[-:][0-9a-fA-F]{2}){5})")
                .expect("static regex")
        }),
        // "host (192.168.1.1) at aa:bb:cc:dd:ee:ff [ether] on en0"
        _ => UNIX.get_or_init(|| {
            Regex::new(
                r"\((\d{1,3}(?:\.\d{1,3}){3})\)\s+at\s+([0-9a-fA-F:]{17}|[0-9a-fA-F:]{1,17})",
            )
            .expect("static regex")
        }),
    };
    let mut out: Vec<(String, String)> = Vec::new();
    for line in output.lines() {
        let Some(c) = re.captures(line) else { continue };
        let Some(mac) = normalize_mac(&c[2]) else {
            continue;
        };
        let ip = c[1].to_string();
        match out.iter_mut().find(|(i, _)| *i == ip) {
            Some(entry) => entry.1 = mac,
            None => out.push((ip, mac)),
        }
    }
    out
}

pub async fn read_arp_table() -> Vec<(String, String)> {
    let spec = arp_args();
    let res = proc::run(spec.cmd, &spec.args, Duration::from_millis(5000)).await;
    parse_arp_table(&res.stdout, os_family())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_format() {
        let out = "\r\nInterface: 192.168.1.10 --- 0x5\r\n  Internet Address      Physical Address      Type\r\n  192.168.1.1           AA-BB-CC-DD-EE-FF     dynamic\r\n  192.168.1.255         ff-ff-ff-ff-ff-ff     static\r\n";
        let t = parse_arp_table(out, OsFamily::Win);
        assert_eq!(
            t[0],
            ("192.168.1.1".to_string(), "aa:bb:cc:dd:ee:ff".to_string())
        );
        assert_eq!(t.len(), 2);
    }

    #[test]
    fn unix_format_incl_short_octets() {
        let out = "router (192.168.0.1) at a4:2b:b0:1:2:3 on en0 ifscope [ethernet]\n? (192.168.0.7) at 0:c:29:aa:bb:cc on en0\n? (192.168.0.9) at (incomplete) on en0\n";
        let t = parse_arp_table(out, OsFamily::Mac);
        // macOS сокращает октеты ("1" вместо "01") → такой MAC не 12 hex-символов и отбрасывается, как в исходнике.
        assert_eq!(t.len(), 0);
        let out = "? (10.0.0.1) at 00:11:22:33:44:55 [ether] on eth0\n";
        assert_eq!(
            parse_arp_table(out, OsFamily::Linux)[0].1,
            "00:11:22:33:44:55"
        );
    }

    #[test]
    fn mac_normalization() {
        assert_eq!(
            normalize_mac("AA-BB-CC-00-11-22").as_deref(),
            Some("aa:bb:cc:00:11:22")
        );
        assert_eq!(
            normalize_mac("aabb.cc00.1122").as_deref(),
            Some("aa:bb:cc:00:11:22")
        );
        assert_eq!(normalize_mac("aa:bb"), None);
    }
}
