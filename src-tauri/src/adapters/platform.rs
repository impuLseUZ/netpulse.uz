//! Платформозависимые аргументы системных утилит — порт `adapters/platform.ts`.
//!
//! Любой вызов ping/tracert/traceroute/arp собирает аргументы ЗДЕСЬ, чтобы
//! бизнес-логика не хардкодила флаги под одну ОС. Запуск — только через
//! `proc::run` с аргументами-массивом.

pub struct CmdSpec {
    pub cmd: &'static str,
    pub args: Vec<String>,
}

/// Семейство ОС для парсеров вывода (формат различается).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OsFamily {
    Win,
    Mac,
    Linux,
}

pub const fn os_family() -> OsFamily {
    if cfg!(windows) {
        OsFamily::Win
    } else if cfg!(target_os = "macos") {
        OsFamily::Mac
    } else {
        OsFamily::Linux
    }
}

/// Одиночный ICMP-пинг (1 пакет) с таймаутом.
pub fn ping_args(host: &str, timeout_ms: u64) -> CmdSpec {
    ping_args_for(os_family(), host, timeout_ms)
}

pub fn ping_args_for(os: OsFamily, host: &str, timeout_ms: u64) -> CmdSpec {
    let args = match os {
        // -n кол-во, -w таймаут в мс
        OsFamily::Win => vec![
            "-n".into(),
            "1".into(),
            "-w".into(),
            timeout_ms.to_string(),
            host.into(),
        ],
        // -c кол-во, -W таймаут в мс (macOS)
        OsFamily::Mac => vec![
            "-c".into(),
            "1".into(),
            "-W".into(),
            timeout_ms.to_string(),
            host.into(),
        ],
        // linux: -W в секундах, округляем вверх
        OsFamily::Linux => vec![
            "-c".into(),
            "1".into(),
            "-W".into(),
            secs_ceil(timeout_ms).to_string(),
            host.into(),
        ],
    };
    CmdSpec { cmd: "ping", args }
}

/// traceroute/tracert без резолва имён (резолвим сами).
pub fn traceroute_args(host: &str, max_hops: u32, timeout_ms: u64) -> CmdSpec {
    traceroute_args_for(os_family(), host, max_hops, timeout_ms)
}

pub fn traceroute_args_for(os: OsFamily, host: &str, max_hops: u32, timeout_ms: u64) -> CmdSpec {
    match os {
        // -d без резолва, -h макс. хопов, -w таймаут мс
        OsFamily::Win => CmdSpec {
            cmd: "tracert",
            args: vec![
                "-d".into(),
                "-h".into(),
                max_hops.to_string(),
                "-w".into(),
                timeout_ms.to_string(),
                host.into(),
            ],
        },
        // -n без резолва, -m макс. хопов, -w таймаут (сек)
        _ => CmdSpec {
            cmd: "traceroute",
            args: vec![
                "-n".into(),
                "-m".into(),
                max_hops.to_string(),
                "-w".into(),
                secs_ceil(timeout_ms).to_string(),
                host.into(),
            ],
        },
    }
}

/// `arp -a` работает на Win/mac/linux; формат вывода разбирает `arp.rs`.
pub fn arp_args() -> CmdSpec {
    CmdSpec {
        cmd: "arp",
        args: vec!["-a".into()],
    }
}

fn secs_ceil(ms: u64) -> u64 {
    ms.div_ceil(1000).max(1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ping_flags_per_os() {
        assert_eq!(
            ping_args_for(OsFamily::Win, "h", 1000).args,
            ["-n", "1", "-w", "1000", "h"]
        );
        assert_eq!(
            ping_args_for(OsFamily::Mac, "h", 1500).args,
            ["-c", "1", "-W", "1500", "h"]
        );
        assert_eq!(
            ping_args_for(OsFamily::Linux, "h", 1500).args,
            ["-c", "1", "-W", "2", "h"]
        );
        assert_eq!(ping_args_for(OsFamily::Linux, "h", 200).args[3], "1");
    }

    #[test]
    fn trace_flags_per_os() {
        let w = traceroute_args_for(OsFamily::Win, "h", 30, 1000);
        assert_eq!(
            (w.cmd, w.args),
            (
                "tracert",
                vec!["-d", "-h", "30", "-w", "1000", "h"]
                    .into_iter()
                    .map(String::from)
                    .collect()
            )
        );
        let u = traceroute_args_for(OsFamily::Linux, "h", 20, 2500);
        assert_eq!(u.args, ["-n", "-m", "20", "-w", "3", "h"]);
    }

    #[test]
    fn user_input_stays_a_single_argument() {
        let s = ping_args_for(OsFamily::Win, "1.1.1.1 & calc", 1000);
        assert_eq!(s.args.last().map(String::as_str), Some("1.1.1.1 & calc"));
    }
}
