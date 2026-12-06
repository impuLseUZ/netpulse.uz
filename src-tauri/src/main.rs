// Без консольного окна в release-сборке на Windows.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod adapters;
mod commands;
mod error;
mod icmp;
#[cfg(test)]
mod ipc_tests;
mod ipv4;
#[cfg(test)]
mod live_tests;
mod net;
mod proc;
mod secrets;
mod sessions;
#[cfg(test)]
mod ssh_ipc_tests;
#[cfg(test)]
mod ssh_test_server;
mod store;

use std::path::Path;

use tauri::{Builder, Manager, Runtime};

/// Состояния и команды приложения. Общая часть для боевого запуска и для тестов
/// через mock-runtime (`ipc_tests.rs`), чтобы проверялся ровно тот же набор команд.
/// Состояния, зависящие от окружения (пути к файлам, хранилище секретов),
/// добавляются снаружи — см. `manage_storage`.
pub fn app_builder<R: Runtime>(builder: Builder<R>) -> Builder<R> {
    builder
        .manage(commands::subdomains::SubdomainsState::default())
        // Сканеры (сеть, порты): флаги отмены по sessionId.
        .manage(sessions::CancelRegistry::default())
        // Непрерывный ping и мониторинг трассы: фоновые задачи до stop.
        .manage(sessions::TaskRegistry::default())
        // Активные SFTP-передачи (отмена по transferId).
        .manage(commands::sftp::TransfersState::default())
        // HTTP-инспектор: запросы в полёте (отмена по requestId).
        .manage(commands::httpinspect::HttpInspectState::default())
        .invoke_handler(tauri::generate_handler![
            commands::app::app_get_platform_info,
            commands::export::app_save_file,
            commands::settings::app_get_settings,
            commands::settings::app_set_settings,
            commands::dns::dns_lookup,
            commands::whois::dns_whois,
            commands::ssl::dns_ssl,
            commands::httpcollections::httpcol_load,
            commands::httpcollections::httpcol_save,
            commands::httpinspect::httpinspect_send,
            commands::httpinspect::httpinspect_cancel,
            commands::iplocation::iplocation_status,
            commands::iplocation::iplocation_lookup,
            commands::iplocation::iplocation_download,
            commands::iplocation::iplocation_cancel_download,
            commands::iplocation::iplocation_delete,
            commands::iplocation::iplocation_rdap,
            commands::iplocation::iplocation_open_map,
            commands::subdomains::subdomains_start,
            commands::subdomains::subdomains_cancel,
            commands::netinfo::netinfo_get_addresses,
            commands::speedtest::speedtest_get_network_info,
            commands::ping::ping_once,
            commands::ping::ping_check_ports,
            commands::ping::ping_start_continuous,
            commands::ping::ping_stop_continuous,
            commands::scanner::scanner_detect_subnet,
            commands::scanner::scanner_start,
            commands::scanner::scanner_cancel,
            commands::portscanner::portscan_start,
            commands::portscanner::portscan_cancel,
            commands::tracer::tracer_start,
            commands::tracer::tracer_stop,
            commands::localports::localports_list,
            commands::monitor::monitor_list,
            commands::monitor::monitor_save,
            commands::monitor::monitor_delete,
            commands::monitor::monitor_set_enabled,
            commands::monitor::monitor_check_now,
            commands::monitor::monitor_set_notify,
            commands::updater::updater_get_state,
            commands::updater::updater_check,
            commands::updater::updater_open_releases,
            commands::ssh::ssh_list_profiles,
            commands::ssh::ssh_save_profile,
            commands::ssh::ssh_delete_profile,
            commands::ssh::ssh_connect,
            commands::ssh::ssh_disconnect,
            commands::ssh::ssh_input,
            commands::ssh::ssh_resize,
            commands::ssh::ssh_hostkey_decision,
            commands::ssh::ssh_save_tunnels,
            commands::tunnels::ssh_tunnel_start,
            commands::tunnels::ssh_tunnel_stop,
            commands::tunnels::ssh_tunnel_list,
            commands::sftp::sftp_open,
            commands::sftp::sftp_close,
            commands::sftp::sftp_list,
            commands::sftp::sftp_mkdir,
            commands::sftp::sftp_rename,
            commands::sftp::sftp_delete,
            commands::sftp::sftp_download,
            commands::sftp::sftp_upload,
            commands::sftp::sftp_transfer_to_remote,
            commands::sftp::sftp_transfer_to_local,
            commands::sftp::sftp_cancel_transfer,
            commands::sftp::sftp_local_list,
            commands::sftp::sftp_local_stat,
            commands::sftp::sftp_local_mkdir,
            commands::sftp::sftp_local_rename,
            commands::sftp::sftp_local_delete,
            commands::sftp::sftp_realpath,
            commands::sshkeys::sshkeys_list,
            commands::sshkeys::sshkeys_generate,
            commands::sshkeys::sshkeys_import,
            commands::sshkeys::sshkeys_delete,
            commands::sshkeys::sshkeys_export,
            commands::wol::wol_list,
            commands::wol::wol_save,
            commands::wol::wol_delete,
            commands::wol::wol_wake,
        ])
}

/// Файловые хранилища в каталоге данных (`dir`) и шифратор секретов.
pub fn manage_storage<R: Runtime, M: Manager<R>>(app: &M, dir: &Path, secrets: secrets::Secrets) {
    app.manage(commands::settings::SettingsState::at_path(
        dir.join("settings.json"),
    ));
    app.manage(commands::ssh::SshState::new(
        dir.join("ssh-profiles.json"),
        dir.join("ssh-known-hosts.json"),
    ));
    app.manage(commands::sshkeys::SshKeysState::new(
        dir.join("ssh-keys.json"),
    ));
    // HTTP-инспектор: коллекции запросов и окружения (секреты зашифрованы).
    app.manage(commands::httpcollections::HttpCollectionsState::new(
        dir.join("http-collections.json"),
    ));
    // Wake-on-LAN: сохранённые устройства.
    app.manage(commands::wol::WolState::new(dir.join("wol-devices.json")));
    // Мониторинг доступности: цели и настройка уведомлений.
    app.manage(commands::monitor::MonitorState::new(
        dir.join("monitors.json"),
    ));
    // IP-локация: офлайн-базы DB-IP в отдельном подкаталоге.
    app.manage(commands::iplocation::IpLocationState::new(
        dir.join("geoip"),
    ));
    app.manage(secrets);
}

fn main() {
    app_builder(tauri::Builder::default())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let dir = app.path().app_data_dir()?;
            manage_storage(app, &dir, secrets::Secrets::keyring());

            // Проверка обновлений: GitHub Releases, ссылка — в системном браузере.
            let opener_app = app.handle().clone();
            app.manage(commands::updater::UpdaterState::new(
                commands::updater::github_api_url(),
                Box::new(move |url| {
                    use tauri_plugin_opener::OpenerExt;
                    opener_app
                        .opener()
                        .open_url(url, None::<&str>)
                        .map_err(commands::updater::opener_error)
                }),
            ));
            let check_on_start = app
                .state::<commands::settings::SettingsState>()
                .get()
                .update_check_on_start;
            commands::updater::maybe_check_on_start(app.handle(), check_on_start);

            // Мониторинг: системные уведомления о падении/восстановлении и запуск проверок.
            let notify_app = app.handle().clone();
            app.state::<commands::monitor::MonitorState>()
                .set_notifier(std::sync::Arc::new(move |title: &str, body: &str| {
                    use tauri_plugin_notification::NotificationExt;
                    let _ = notify_app
                        .notification()
                        .builder()
                        .title(title)
                        .body(body)
                        .show();
                }));
            commands::monitor::resume_all(app.handle());
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("error while running NetPulse");
}
