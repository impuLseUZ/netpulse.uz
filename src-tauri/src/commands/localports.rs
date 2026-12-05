//! Локальный монитор портов/процессов — порт `services/localports.ts` (аналог netstat).
//!
//! Снимок по запросу. Windows: `netstat -ano` + `tasklist` (PID → имя).
//! macOS/Linux: `lsof -nP -iTCP -sTCP:LISTEN` и `-iUDP`. Best-effort: утилиты нет
//! или она упала — пустой список без ошибки.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde::Serialize;

use crate::proc;

const TIMEOUT: Duration = Duration::from_millis(8000);

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalPortEntry {
    pub protocol: &'static str,
    pub local_address: String,
    pub port: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

/// `/^(.*):(\d+)$/` — адрес и порт по ПОСЛЕДНЕМУ двоеточию (IPv6 "[::]:80" тоже).
fn split_addr_port(raw: &str) -> Option<(String, u32)> {
    let t = raw.trim();
    let (addr, port) = t.rsplit_once(':')?;
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    Some((addr.to_string(), port.parse().ok()?))
}

/// `parseInt()`: ведущие цифры; иначе `None`.
fn leading_int(s: &str) -> Option<u32> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

#[cfg_attr(not(windows), allow(dead_code))] // используется только на Windows
pub fn parse_tasklist(out: &str) -> HashMap<u32, String> {
    // "name.exe","1234",... — /^"([^"]*)","(\d+)"/
    out.lines()
        .filter_map(|line| {
            let rest = line.strip_prefix('"')?;
            let (name, rest) = rest.split_once("\",\"")?;
            let (pid, _) = rest.split_once('"')?;
            if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some((pid.parse().ok()?, name.to_string()))
        })
        .collect()
}

#[cfg_attr(not(windows), allow(dead_code))] // используется только на Windows
pub fn parse_netstat(out: &str, names: &HashMap<u32, String>) -> Vec<LocalPortEntry> {
    let mut entries = Vec::new();
    for line in out.lines() {
        let tokens: Vec<&str> = line.split_whitespace().collect();
        let (protocol, local, pid) = match tokens.first().copied() {
            // Proto  Local  Foreign  State  PID
            Some("TCP") if tokens.len() >= 5 => {
                if tokens[3] != "LISTENING" {
                    continue;
                }
                ("TCP", tokens[1], tokens[4])
            }
            // Proto  Local  Foreign  PID (у UDP нет State)
            Some("UDP") if tokens.len() >= 4 => ("UDP", tokens[1], tokens[3]),
            _ => continue,
        };
        let Some((address, port)) = split_addr_port(local) else {
            continue;
        };
        let pid = leading_int(pid);
        entries.push(LocalPortEntry {
            protocol,
            local_address: address,
            port,
            pid,
            process_name: pid.and_then(|p| names.get(&p).cloned()),
        });
    }
    entries
}

#[cfg_attr(windows, allow(dead_code))] // используется только на macOS/Linux
pub fn parse_lsof(out: &str, protocol: &'static str) -> Vec<LocalPortEntry> {
    let mut entries = Vec::new();
    for line in out.lines() {
        if line.is_empty() || line.starts_with("COMMAND") {
            continue;
        }
        let tokens: Vec<&str> = line.split_whitespace().collect();
        if tokens.len() < 2 {
            continue;
        }
        let ends_with_port = |t: &str| split_addr_port(t).is_some();
        // NAME: "*:80" / "127.0.0.1:80" / "[::1]:80", возможно с "(LISTEN)".
        let Some(name) = tokens
            .iter()
            .find(|t| ends_with_port(t) || t.strip_suffix("(LISTEN)").is_some_and(ends_with_port))
        else {
            continue;
        };
        let clean = name.strip_suffix("(LISTEN)").unwrap_or(name);
        let Some((address, port)) = split_addr_port(clean) else {
            continue;
        };
        entries.push(LocalPortEntry {
            protocol,
            local_address: address,
            port,
            pid: leading_int(tokens[1]),
            process_name: Some(tokens[0].to_string()),
        });
    }
    entries
}

/// Дедуп по (protocol, address, port, pid) и сортировка по порту, затем протоколу.
pub fn dedupe_sort(entries: Vec<LocalPortEntry>) -> Vec<LocalPortEntry> {
    let mut seen = HashSet::new();
    let mut out: Vec<LocalPortEntry> = entries
        .into_iter()
        .filter(|e| seen.insert((e.protocol, e.local_address.clone(), e.port, e.pid)))
        .collect();
    out.sort_by(|a, b| a.port.cmp(&b.port).then_with(|| a.protocol.cmp(b.protocol)));
    out
}

#[cfg(windows)]
async fn list() -> Vec<LocalPortEntry> {
    let (netstat, tasklist) = tokio::join!(
        proc::run("netstat", ["-ano"], TIMEOUT),
        proc::run("tasklist", ["/fo", "csv", "/nh"], TIMEOUT)
    );
    parse_netstat(&netstat.stdout, &parse_tasklist(&tasklist.stdout))
}

#[cfg(not(windows))]
async fn list() -> Vec<LocalPortEntry> {
    let (tcp, udp) = tokio::join!(
        proc::run("lsof", ["-nP", "-iTCP", "-sTCP:LISTEN"], TIMEOUT),
        proc::run("lsof", ["-nP", "-iUDP"], TIMEOUT)
    );
    let mut v = parse_lsof(&tcp.stdout, "TCP");
    v.extend(parse_lsof(&udp.stdout, "UDP"));
    v
}

#[tauri::command]
pub async fn localports_list() -> Vec<LocalPortEntry> {
    dedupe_sort(list().await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_netstat_and_tasklist() {
        let tasks = parse_tasklist("\"System\",\"4\",\"Services\",\"0\",\"144 K\"\r\n\"nginx.exe\",\"5120\",\"Console\",\"1\",\"8 000 K\"\r\n");
        assert_eq!(tasks.get(&5120).map(String::as_str), Some("nginx.exe"));
        let out = "\r\nActive Connections\r\n\r\n  Proto  Local Address          Foreign Address        State           PID\r\n  TCP    0.0.0.0:80             0.0.0.0:0              LISTENING       5120\r\n  TCP    10.0.0.2:5555          1.2.3.4:443            ESTABLISHED     77\r\n  TCP    [::]:445               [::]:0                 LISTENING       4\r\n  UDP    0.0.0.0:5353           *:*                                    5120\r\n";
        let e = dedupe_sort(parse_netstat(out, &tasks));
        assert_eq!(e.len(), 3);
        assert_eq!(
            (e[0].port, e[0].process_name.as_deref()),
            (80, Some("nginx.exe"))
        );
        assert_eq!(
            (
                e[1].local_address.as_str(),
                e[1].port,
                e[1].process_name.as_deref()
            ),
            ("[::]", 445, Some("System"))
        );
        assert_eq!(e[2].protocol, "UDP");
    }

    #[test]
    fn lsof_output() {
        let tcp = "COMMAND   PID USER   FD   TYPE DEVICE SIZE/OFF NODE NAME\nnginx    1234 root    6u  IPv4  12345      0t0  TCP *:80 (LISTEN)\nnginx    1234 root    7u  IPv6  12346      0t0  TCP [::1]:8080 (LISTEN)\n";
        let e = parse_lsof(tcp, "TCP");
        assert_eq!(e.len(), 2);
        assert_eq!(
            (e[0].local_address.as_str(), e[0].port, e[0].pid),
            ("*", 80, Some(1234))
        );
        assert_eq!(e[1].local_address, "[::1]");
        let udp = "COMMAND PID USER FD TYPE DEVICE SIZE/OFF NODE NAME\nmDNSResp 321 _mdns 8u IPv4 0x1 0t0 UDP *:5353\n";
        assert_eq!(
            parse_lsof(udp, "UDP")[0].process_name.as_deref(),
            Some("mDNSResp")
        );
    }

    #[test]
    fn dedupe_and_order() {
        let mk = |p: &'static str, port| LocalPortEntry {
            protocol: p,
            local_address: "*".into(),
            port,
            pid: Some(1),
            process_name: None,
        };
        let e = dedupe_sort(vec![
            mk("UDP", 53),
            mk("TCP", 53),
            mk("TCP", 53),
            mk("TCP", 22),
        ]);
        let keys: Vec<(&str, u32)> = e.iter().map(|x| (x.protocol, x.port)).collect();
        assert_eq!(keys, vec![("TCP", 22), ("TCP", 53), ("UDP", 53)]);
    }
}
