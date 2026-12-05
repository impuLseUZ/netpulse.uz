//! Единая точка запуска внешних процессов — порт `services/proc.ts`.
//!
//! Правила (инвариант №1 из ТЗ):
//!  - только `Command::new(cmd).args([...])` — каждый аргумент отдельным элементом;
//!  - никакого shell (`sh -c`, `cmd /c`), никакой конкатенации или интерполяции
//!    пользовательского ввода в строку команды;
//!  - обязательный таймаут; по таймауту процесс убивается, но уже прочитанный
//!    вывод возвращается (парсер tracert работает и с частичным выводом).
//!
//! Вывод консольных утилит Windows декодируется из OEM-кодовой страницы консоли
//! (cp866 на русской Windows и т.п.), иначе кириллица превращается в мусор.

use std::ffi::OsStr;
use std::process::Stdio;
use std::time::Duration;

use tokio::io::AsyncReadExt;
use tokio::process::Command;

#[derive(Debug, Clone, Default)]
pub struct RunResult {
    pub code: Option<i32>,
    pub stdout: String,
    /// Как в proc.ts; сейчас вызывающим не нужен, но полезен для диагностики и тестов.
    #[allow(dead_code)]
    pub stderr: String,
    pub timed_out: bool,
}

/// Запуск процесса с аргументами-массивом и таймаутом. Никогда не паникует и не
/// возвращает ошибку: «не удалось запустить» — это `code: None` + текст в `stderr`.
pub async fn run<I, S>(cmd: &str, args: I, timeout: Duration) -> RunResult
where
    I: IntoIterator<Item = S>,
    S: AsRef<OsStr>,
{
    let mut command = Command::new(cmd);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    {
        // CREATE_NO_WINDOW — аналог windowsHide: без мигающих консольных окон.
        command.creation_flags(0x0800_0000);
    }

    let mut child = match command.spawn() {
        Ok(c) => c,
        Err(e) => {
            return RunResult {
                stderr: e.to_string(),
                ..Default::default()
            }
        }
    };

    let mut out_pipe = child.stdout.take();
    let mut err_pipe = child.stderr.take();
    let out_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(p) = out_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf).await;
        }
        buf
    });
    let err_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(p) = err_pipe.as_mut() {
            let _ = p.read_to_end(&mut buf).await;
        }
        buf
    });

    let (code, timed_out) = match tokio::time::timeout(timeout, child.wait()).await {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(_)) => (None, false),
        Err(_) => {
            let _ = child.start_kill();
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            (None, true)
        }
    };

    // После выхода/убийства процесса пайпы закрываются; страховка на случай,
    // если их держит дочерний процесс-внук.
    let grace = Duration::from_secs(2);
    let stdout = tokio::time::timeout(grace, out_task)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let stderr = tokio::time::timeout(grace, err_task)
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();

    RunResult {
        code,
        stdout: decode_console(&stdout),
        stderr: decode_console(&stderr),
        timed_out,
    }
}

/// Байты вывода консольной утилиты → строка.
#[cfg(windows)]
pub fn decode_console(bytes: &[u8]) -> String {
    use windows_sys::Win32::Globalization::{GetOEMCP, MultiByteToWideChar};
    if bytes.is_empty() {
        return String::new();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        // Чистый ASCII/UTF-8 (в т.ч. при кодовой странице 65001) — как есть.
        if s.is_ascii() || unsafe { GetOEMCP() } == 65001 {
            return s.to_string();
        }
    }
    let Ok(len) = i32::try_from(bytes.len()) else {
        return String::from_utf8_lossy(bytes).into_owned();
    };
    unsafe {
        let cp = GetOEMCP();
        let needed = MultiByteToWideChar(cp, 0, bytes.as_ptr(), len, std::ptr::null_mut(), 0);
        if needed <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        let mut wide = vec![0u16; needed as usize];
        let written = MultiByteToWideChar(cp, 0, bytes.as_ptr(), len, wide.as_mut_ptr(), needed);
        if written <= 0 {
            return String::from_utf8_lossy(bytes).into_owned();
        }
        String::from_utf16_lossy(&wide[..written as usize])
    }
}

#[cfg(not(windows))]
pub fn decode_console(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rt() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    #[test]
    fn missing_binary_is_not_a_panic() {
        let r = rt().block_on(run(
            "netpulse-no-such-binary-xyz",
            ["--version"],
            Duration::from_secs(2),
        ));
        assert_eq!(r.code, None);
        assert!(!r.stderr.is_empty());
    }

    #[test]
    fn args_are_not_interpreted_by_a_shell() {
        // Если бы аргумент шёл через shell, `&& echo pwned` выполнился бы как команда.
        #[cfg(windows)]
        let r = rt().block_on(run(
            "ping",
            ["-n", "1", "-w", "1", "127.0.0.1 && echo pwned"],
            Duration::from_secs(5),
        ));
        #[cfg(not(windows))]
        let r = rt().block_on(run(
            "ping",
            ["-c", "1", "-W", "1", "127.0.0.1 && echo pwned"],
            Duration::from_secs(5),
        ));
        assert!(!r.stdout.contains("\npwned"), "{}", r.stdout);
    }

    #[test]
    fn timeout_kills_and_keeps_partial_output() {
        #[cfg(windows)]
        let r = rt().block_on(run(
            "ping",
            ["-n", "30", "127.0.0.1"],
            Duration::from_millis(1500),
        ));
        #[cfg(not(windows))]
        let r = rt().block_on(run(
            "ping",
            ["-c", "30", "127.0.0.1"],
            Duration::from_millis(1500),
        ));
        assert!(r.timed_out);
        assert!(r.stdout.contains("127.0.0.1"), "{}", r.stdout);
    }
}
