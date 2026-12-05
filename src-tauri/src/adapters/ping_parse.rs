//! Парсинг вывода системного ping — порт `adapters/ping-parse.ts`.
//! Формат различается по ОС и языку системы.

use std::sync::OnceLock;

use regex::Regex;

use super::platform::OsFamily;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct ParsedPing {
    pub alive: bool,
    pub time_ms: Option<f64>,
    pub min: Option<f64>,
    pub avg: Option<f64>,
    pub max: Option<f64>,
    pub loss_percent: f64,
}

fn re(cell: &'static OnceLock<Regex>, pattern: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("static regex"))
}

fn num(s: &str) -> Option<f64> {
    s.parse::<f64>().ok()
}

/// Время одного отклика: "time=12.3 ms" / "время=12мс" / "time<1ms".
fn parse_single_time(out: &str) -> Option<f64> {
    static EXACT: OnceLock<Regex> = OnceLock::new();
    static LT1: OnceLock<Regex> = OnceLock::new();
    static TTL: OnceLock<Regex> = OnceLock::new();
    static ANY: OnceLock<Regex> = OnceLock::new();
    if let Some(c) = re(&EXACT, r"(?i)[=<]\s*([\d.]+)\s*(?:ms|мс|mc)").captures(out) {
        return num(&c[1]);
    }
    if re(&LT1, r"(?i)<\s*1\s*(?:ms|мс|mc)").is_match(out) {
        return Some(0.5);
    }
    // Запасной вариант: любое "=NN" в строке с ответом (TTL присутствует).
    if re(&TTL, r"(?i)ttl[=\s]").is_match(out) {
        if let Some(c) = re(&ANY, r"[=<]\s*([\d.]+)\b").captures(out) {
            return num(&c[1]);
        }
    }
    None
}

/// Процент потерь: "0% loss" / "0% packet loss" / "(0% потерь)".
fn parse_loss(out: &str) -> f64 {
    static LOSS: OnceLock<Regex> = OnceLock::new();
    re(&LOSS, r"(?i)([\d.]+)%\s*(?:packet\s*)?(?:loss|потерь)")
        .captures(out)
        .and_then(|c| num(&c[1]))
        .unwrap_or(0.0)
}

fn parse_stats(out: &str) -> (Option<f64>, Option<f64>, Option<f64>) {
    static UNIX: OnceLock<Regex> = OnceLock::new();
    static MIN: OnceLock<Regex> = OnceLock::new();
    static MAX: OnceLock<Regex> = OnceLock::new();
    static AVG: OnceLock<Regex> = OnceLock::new();
    // linux/mac: rtt min/avg/max/mdev = 1.1/2.2/3.3/0.5 ms
    if let Some(c) = re(
        &UNIX,
        r"(?i)=\s*([\d.]+)/([\d.]+)/([\d.]+)(?:/[\d.]+)?\s*ms",
    )
    .captures(out)
    {
        return (num(&c[1]), num(&c[2]), num(&c[3]));
    }
    // win en/ru: Minimum = 1ms / Минимальное = 1мсек
    let get = |cell: &'static OnceLock<Regex>, p: &str| {
        re(cell, p).captures(out).and_then(|c| num(&c[1]))
    };
    let min = get(
        &MIN,
        r"(?i)(?:Minimum|Минимальное)\s*=\s*([\d.]+)\s*(?:ms|мсек)",
    );
    let max = get(
        &MAX,
        r"(?i)(?:Maximum|Максимальное)\s*=\s*([\d.]+)\s*(?:ms|мсек)",
    );
    let avg = get(
        &AVG,
        r"(?i)(?:Average|Среднее)\s*=\s*([\d.]+)\s*(?:ms|мсек)",
    );
    (min, avg, max)
}

/// Windows ping возвращает 0 даже при «узел недоступен» — страхуемся ключевыми словами.
///
/// «недоступ» добавлено к исходному списку: в Electron-версии вывод читался как
/// latin1, и русские фразы («Заданный узел недоступен») не распознавались вовсе;
/// теперь вывод декодируется из OEM-кодировки (`proc::decode_console`), и без этого
/// слова недостижимый хост на русской Windows считался бы живым.
fn win_unreachable(out: &str) -> bool {
    static KW: OnceLock<Regex> = OnceLock::new();
    re(
        &KW,
        r"(?i)(unreachable|недостижим|недоступ|истекло|timed out)",
    )
    .is_match(out)
}

pub fn parse_ping_output(
    stdout: &str,
    exit_code: Option<i32>,
    timed_out: bool,
    os: OsFamily,
) -> ParsedPing {
    let time_ms = parse_single_time(stdout);
    let loss = parse_loss(stdout);
    let (min, avg, max) = parse_stats(stdout);

    // Жив, если есть отклик или код 0 при потерях < 100%, и не было таймаута.
    let mut alive = false;
    if !timed_out {
        if loss < 100.0 && (time_ms.is_some() || exit_code == Some(0)) {
            alive = true;
        }
        if os == OsFamily::Win && win_unreachable(stdout) {
            alive = false;
        }
    }
    ParsedPing {
        alive,
        time_ms,
        min,
        avg,
        max,
        loss_percent: if alive { loss } else { 100.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIN_EN: &str = "Pinging 8.8.8.8 with 32 bytes of data:\r\nReply from 8.8.8.8: bytes=32 time=23ms TTL=117\r\n\r\nPing statistics for 8.8.8.8:\r\n    Packets: Sent = 1, Received = 1, Lost = 0 (0% loss),\r\nApproximate round trip times in milli-seconds:\r\n    Minimum = 23ms, Maximum = 23ms, Average = 23ms\r\n";
    const WIN_RU: &str = "Обмен пакетами с 8.8.8.8 по с 32 байтами данных:\r\nОтвет от 8.8.8.8: число байт=32 время=24мс TTL=117\r\n\r\nСтатистика Ping для 8.8.8.8:\r\n    Пакетов: отправлено = 1, получено = 1, потеряно = 0\r\n    (0% потерь)\r\nПриблизительное время приема-передачи в мс:\r\n    Минимальное = 24мсек, Максимальное = 24 мсек, Среднее = 24 мсек\r\n";
    const WIN_RU_UNREACH: &str = "Обмен пакетами с 10.0.0.99 по с 32 байтами данных:\r\nОтвет от 10.0.0.5: Заданный узел недоступен.\r\n\r\nСтатистика Ping для 10.0.0.99:\r\n    Пакетов: отправлено = 1, получено = 1, потеряно = 0\r\n    (0% потерь)\r\n";
    const WIN_EN_UNREACH: &str = "Reply from 10.0.0.5: Destination host unreachable.\r\n    Packets: Sent = 1, Received = 1, Lost = 0 (0% loss),\r\n";
    const LINUX: &str = "PING 8.8.8.8 (8.8.8.8) 56(84) bytes of data.\n64 bytes from 8.8.8.8: icmp_seq=1 ttl=117 time=12.3 ms\n\n--- 8.8.8.8 ping statistics ---\n1 packets transmitted, 1 received, 0% packet loss, time 0ms\nrtt min/avg/max/mdev = 12.300/12.300/12.300/0.000 ms\n";
    const LINUX_DEAD: &str = "PING 10.0.0.99 (10.0.0.99) 56(84) bytes of data.\n\n--- 10.0.0.99 ping statistics ---\n1 packets transmitted, 0 received, 100% packet loss, time 0ms\n";
    const MAC: &str = "PING 1.1.1.1 (1.1.1.1): 56 data bytes\n64 bytes from 1.1.1.1: icmp_seq=0 ttl=57 time=8.512 ms\n\n--- 1.1.1.1 ping statistics ---\n1 packets transmitted, 1 packets received, 0.0% packet loss\nround-trip min/avg/max/stddev = 8.512/8.512/8.512/0.000 ms\n";

    #[test]
    fn windows_english_and_russian() {
        let p = parse_ping_output(WIN_EN, Some(0), false, OsFamily::Win);
        assert_eq!(
            (p.alive, p.time_ms, p.min, p.avg, p.max, p.loss_percent),
            (true, Some(23.0), Some(23.0), Some(23.0), Some(23.0), 0.0)
        );
        let p = parse_ping_output(WIN_RU, Some(0), false, OsFamily::Win);
        assert_eq!(
            (p.alive, p.time_ms, p.min, p.max),
            (true, Some(24.0), Some(24.0), Some(24.0))
        );
    }

    #[test]
    fn windows_unreachable_is_dead_in_both_languages() {
        assert!(!parse_ping_output(WIN_EN_UNREACH, Some(0), false, OsFamily::Win).alive);
        let p = parse_ping_output(WIN_RU_UNREACH, Some(0), false, OsFamily::Win);
        assert!(!p.alive);
        assert_eq!(p.loss_percent, 100.0);
    }

    #[test]
    fn windows_sub_millisecond() {
        let p = parse_ping_output(
            "Reply from 127.0.0.1: bytes=32 time<1ms TTL=128\r\n(0% loss)",
            Some(0),
            false,
            OsFamily::Win,
        );
        assert_eq!((p.alive, p.time_ms), (true, Some(1.0)));
    }

    #[test]
    fn unix_outputs() {
        let p = parse_ping_output(LINUX, Some(0), false, OsFamily::Linux);
        assert_eq!(
            (p.alive, p.time_ms, p.min, p.avg, p.max),
            (true, Some(12.3), Some(12.3), Some(12.3), Some(12.3))
        );
        let p = parse_ping_output(LINUX_DEAD, Some(1), false, OsFamily::Linux);
        assert_eq!((p.alive, p.loss_percent), (false, 100.0));
        let p = parse_ping_output(MAC, Some(0), false, OsFamily::Mac);
        assert_eq!(
            (p.alive, p.time_ms, p.min),
            (true, Some(8.512), Some(8.512))
        );
    }

    #[test]
    fn timeout_means_dead() {
        assert!(!parse_ping_output(LINUX, Some(0), true, OsFamily::Linux).alive);
    }
}
