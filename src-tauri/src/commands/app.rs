//! Домен `app` — порт `ipc/app.ts`: сведения о платформе и возможностях.

use serde::Serialize;
use tauri::{AppHandle, Runtime};

/// Зеркало `PlatformInfo` из `src/shared/types.ts`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlatformInfo {
    pub platform: String,
    pub raw_sockets_available: bool,
    pub app_version: String,
    pub tauri_version: String,
}

/// Человекочитаемое имя ОС вместо внутренних идентификаторов (как `platformLabel()`).
fn platform_label(os: &str) -> String {
    match os {
        "windows" => "Windows",
        "macos" => "macOS",
        "linux" => "Linux",
        "freebsd" => "FreeBSD",
        "openbsd" => "OpenBSD",
        "android" => "Android",
        other => other,
    }
    .to_string()
}

/// Реальная проверка, а не догадка по ОС: пытаемся открыть ICMP-сокет и сразу
/// закрываем. В исходнике так же создавалась и закрывалась сессия net-ping.
///
/// DGRAM-ICMP — непривилегированный вариант на macOS/Linux (его использует
/// surge-ping); RAW — нужен admin/root/CAP_NET_RAW. На Windows DGRAM-ICMP нет.
fn raw_sockets_available() -> bool {
    use socket2::{Domain, Protocol, Socket, Type};
    let icmp = Some(Protocol::ICMPV4);
    #[cfg(not(windows))]
    if Socket::new(Domain::IPV4, Type::DGRAM, icmp).is_ok() {
        return true;
    }
    Socket::new(Domain::IPV4, Type::RAW, icmp).is_ok()
}

#[tauri::command]
pub fn app_get_platform_info<R: Runtime>(app: AppHandle<R>) -> PlatformInfo {
    PlatformInfo {
        platform: platform_label(std::env::consts::OS),
        raw_sockets_available: raw_sockets_available(),
        app_version: app.package_info().version.to_string(),
        tauri_version: tauri::VERSION.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(platform_label("windows"), "Windows");
        assert_eq!(platform_label("macos"), "macOS");
        assert_eq!(platform_label("plan9"), "plan9");
    }
}
