//! `#[tauri::command]` — по одному модулю на домен, зеркало `src/main/services/*`
//! исходной Electron-версии. Новые модули добавляются сюда по этапам раздела 5 ТЗ.
//!
//! Имена команд: `<домен>_<метод>`; аргумент запроса всегда передаётся как `query`.

pub mod app;
pub mod dns;
pub mod export;
pub mod httpcollections;
pub mod httpinspect;
pub mod iplocation;
pub mod localports;
pub mod monitor;
pub mod netinfo;
pub mod ping;
pub mod portscanner;
pub mod scanner;
pub mod settings;
pub mod sftp;
pub mod speedtest;
pub mod ssh;
pub mod sshkeys;
pub mod ssl;
pub mod subdomain_wordlist;
pub mod subdomains;
pub mod tracer;
pub mod tunnels;
pub mod updater;
pub mod whois;
pub mod wol;
