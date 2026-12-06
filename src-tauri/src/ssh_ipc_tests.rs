//! SSH / SFTP / ключи — сквозные проверки через IPC против тестового сервера
//! (`ssh_test_server.rs`). Все файлы — внутри `src-tauri/target/test-tmp`.

use std::fs;
use std::time::Duration;

use serde_json::{json, Value};

use crate::ipc_tests::{app_in, events, invoke, test_dir, wait_for};
use crate::ssh_test_server;

const T: Duration = Duration::from_secs(10);

fn profile(port: u16, id: &str, auth: &str, password: Option<&str>, key: Option<&str>) -> Value {
    json!({ "query": { "id": id, "label": "Test", "host": "127.0.0.1", "port": port, "username": "tester",
                       "authType": auth, "password": password, "privateKey": key } })
}

/// Автоматически доверяет ключу сервера (для тестов, где проверяется не TOFU).
fn auto_trust(
    app: &tauri::App<tauri::test::MockRuntime>,
    w: &tauri::WebviewWindow<tauri::test::MockRuntime>,
) {
    let rx = events(app, "ssh:hostkey");
    let w = w.clone();
    std::thread::spawn(move || {
        while let Ok(ev) = rx.recv() {
            let _ = invoke(
                &w,
                "ssh_hostkey_decision",
                json!({ "query": { "sessionId": ev["sessionId"], "trust": true } }),
            );
        }
    });
}

fn status_for<'a>(sid: &'a str, st: &'a str) -> impl Fn(&Value) -> bool + 'a {
    move |e| e["sessionId"] == sid && e["status"] == st
}

#[test]
fn password_session_shell_resize_and_server_close() {
    let dir = test_dir("ssh-pw");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    auto_trust(&app, &w);
    let data = events(&app, "ssh:data");

    let saved = invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "p1", "password", Some("secret"), None),
    )
    .unwrap();
    assert_eq!(saved["hasPassword"], true);
    assert!(saved.get("password").is_none());
    // На диске пароля в открытом виде нет.
    let on_disk = fs::read_to_string(dir.join("app").join("ssh-profiles.json")).unwrap();
    assert!(!on_disk.contains("secret") && on_disk.contains("passwordEnc"));

    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-1", "profileId": "p1" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-1", "connecting"));
    wait_for(&status, T, status_for("ssh-1", "connected"));
    wait_for(&data, T, |e| {
        e["data"].as_str().unwrap_or("").contains("welcome")
    });

    invoke(
        &w,
        "ssh_input",
        json!({ "query": { "sessionId": "ssh-1", "data": "привет" } }),
    )
    .unwrap();
    wait_for(&data, T, |e| {
        e["data"].as_str().unwrap_or("").contains("привет")
    });
    invoke(
        &w,
        "ssh_resize",
        json!({ "query": { "sessionId": "ssh-1", "cols": 100, "rows": 40 } }),
    )
    .unwrap();
    wait_for(&data, T, |e| {
        e["data"].as_str().unwrap_or("").contains("resized:100x40")
    });

    let list = invoke(&w, "ssh_list_profiles", json!({})).unwrap();
    assert!(list[0]["lastConnectedAt"].as_u64().is_some());

    // Сервер закрывает канал → disconnected.
    invoke(
        &w,
        "ssh_input",
        json!({ "query": { "sessionId": "ssh-1", "data": "exit\r" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-1", "disconnected"));
}

#[test]
fn wrong_password_dialog_password_and_disconnect() {
    let dir = test_dir("ssh-auth");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    auto_trust(&app, &w);

    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "p2", "password", Some("wrong"), None),
    )
    .unwrap();
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-2", "profileId": "p2" } }),
    )
    .unwrap();
    let err = wait_for(&status, T, status_for("ssh-2", "error"));
    assert!(err["error"].as_str().unwrap().contains("Аутентификация"));

    // Пароль из диалога приоритетнее сохранённого.
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-3", "profileId": "p2", "password": "secret" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-3", "connected"));
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "ssh-3" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-3", "disconnected"));

    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-4", "profileId": "nope" } }),
    )
    .unwrap();
    let e = wait_for(&status, T, status_for("ssh-4", "error"));
    assert_eq!(e["error"], "Профиль не найден");

    invoke(&w, "ssh_delete_profile", json!({ "query": { "id": "p2" } })).unwrap();
    assert_eq!(
        invoke(&w, "ssh_list_profiles", json!({})).unwrap(),
        json!([])
    );
}

#[test]
fn keys_generate_export_import_and_key_auth() {
    let dir = test_dir("ssh-key");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    auto_trust(&app, &w);

    let meta = invoke(
        &w,
        "sshkeys_generate",
        json!({ "query": { "label": "Work", "type": "ed25519", "passphrase": "pp" } }),
    )
    .unwrap();
    assert_eq!(
        (meta["type"].as_str(), meta["hasPassphrase"].as_bool()),
        (Some("ed25519"), Some(true))
    );
    assert!(meta["publicKey"].as_str().unwrap().ends_with(" Work")); // comment = label
    let on_disk = fs::read_to_string(dir.join("app").join("ssh-keys.json")).unwrap();
    assert!(!on_disk.contains("OPENSSH") && on_disk.contains("privateKeyEnc"));

    let exported = invoke(
        &w,
        "sshkeys_export",
        json!({ "query": { "id": meta["id"] } }),
    )
    .unwrap();
    let pem = exported["privateKey"].as_str().unwrap().to_string();
    assert!(pem.starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));

    // Импорт того же ключа даёт тот же fingerprint.
    let imported = invoke(
        &w,
        "sshkeys_import",
        json!({ "query": { "label": "Copy", "privateKey": pem, "passphrase": "pp" } }),
    )
    .unwrap();
    assert_eq!(imported["fingerprint"], meta["fingerprint"]);
    let bad = invoke(
        &w,
        "sshkeys_import",
        json!({ "query": { "label": "X", "privateKey": pem, "passphrase": "nope" } }),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "E_SSH_KEY");
    let list = invoke(&w, "sshkeys_list", json!({})).unwrap();
    assert_eq!(list[0]["label"], "Copy"); // новые сверху

    // Сервер знает этот публичный ключ → вход по ключу с passphrase.
    let public = russh::keys::parse_public_key_base64(
        meta["publicKey"]
            .as_str()
            .unwrap()
            .split_whitespace()
            .nth(1)
            .unwrap(),
    )
    .unwrap();
    srv.allowed_keys.lock().unwrap().push(public);
    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "pk", "key", Some("pp"), Some(&pem)),
    )
    .unwrap();
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-k", "profileId": "pk" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-k", "connected"));
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "ssh-k" } }),
    )
    .unwrap();

    invoke(
        &w,
        "sshkeys_delete",
        json!({ "query": { "id": meta["id"] } }),
    )
    .unwrap();
    assert_eq!(
        invoke(&w, "sshkeys_list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn sftp_full_cycle_and_cancel() {
    let dir = test_dir("ssh-sftp");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    auto_trust(&app, &w);
    let progress = events(&app, "sftp:progress");

    let local = dir.join("local");
    fs::create_dir_all(&local).unwrap();
    let content: Vec<u8> = (0..300_000u32).map(|i| (i % 251) as u8).collect();
    fs::write(local.join("data.bin"), &content).unwrap();

    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "ps", "password", Some("secret"), None),
    )
    .unwrap();
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "ssh-s", "profileId": "ps" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("ssh-s", "connected"));

    invoke(
        &w,
        "sftp_open",
        json!({ "query": { "sessionId": "ssh-s" } }),
    )
    .unwrap();
    // «.» — домашняя папка (у тестового сервера это корень).
    assert_eq!(
        invoke(
            &w,
            "sftp_realpath",
            json!({ "query": { "sessionId": "ssh-s", "remotePath": "." } })
        )
        .unwrap(),
        "/"
    );
    invoke(
        &w,
        "sftp_mkdir",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/docs" } }),
    )
    .unwrap();

    // local → remote в каталог /docs под своим именем.
    let up = json!({ "query": { "sessionId": "ssh-s", "localPath": local.join("data.bin").to_string_lossy(), "remotePath": "/docs/" } });
    invoke(&w, "sftp_transfer_to_remote", up).unwrap();
    let done = wait_for(&progress, T, |e| {
        e["status"] == "done" && e["direction"] == "upload"
    });
    assert_eq!(
        (done["transferred"].as_u64(), done["total"].as_u64()),
        (Some(300_000), Some(300_000))
    );
    assert!(done["transferId"].as_str().unwrap().starts_with("ul-"));
    assert_eq!(
        fs::read(dir.join("srv").join("docs").join("data.bin")).unwrap(),
        content
    );

    let listed = invoke(
        &w,
        "sftp_list",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/" } }),
    )
    .unwrap();
    assert_eq!(listed["entries"][0]["name"], "docs");
    assert_eq!(listed["entries"][0]["isDirectory"], true);
    assert_eq!(listed["entries"][0]["path"], "/docs");
    assert_eq!(listed["entries"][0]["permissions"], "drwxr-xr-x");
    let docs = invoke(
        &w,
        "sftp_list",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/docs" } }),
    )
    .unwrap();
    assert_eq!(
        (
            docs["entries"][0]["name"].as_str(),
            docs["entries"][0]["size"].as_u64()
        ),
        (Some("data.bin"), Some(300_000))
    );
    assert!(docs["entries"]
        .as_array()
        .unwrap()
        .iter()
        .all(|e| e["name"] != "." && e["name"] != ".."));

    invoke(&w, "sftp_rename", json!({ "query": { "sessionId": "ssh-s", "oldPath": "/docs/data.bin", "newPath": "/docs/renamed.bin" } })).unwrap();

    // remote → local в каталог под своим именем.
    let back = dir.join("back");
    fs::create_dir_all(&back).unwrap();
    let down = json!({ "query": { "sessionId": "ssh-s", "localPath": back.to_string_lossy(), "remotePath": "/docs/renamed.bin" } });
    invoke(&w, "sftp_transfer_to_local", down).unwrap();
    wait_for(&progress, T, |e| {
        e["status"] == "done" && e["direction"] == "download"
    });
    assert_eq!(fs::read(back.join("renamed.bin")).unwrap(), content);

    // Удалять непустой каталог нельзя (rmdir, как в исходнике), файл — можно.
    assert!(invoke(
        &w,
        "sftp_delete",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/docs", "isDirectory": true } })
    )
    .is_err());
    invoke(&w, "sftp_delete", json!({ "query": { "sessionId": "ssh-s", "remotePath": "/docs/renamed.bin", "isDirectory": false } })).unwrap();
    invoke(
        &w,
        "sftp_delete",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/docs", "isDirectory": true } }),
    )
    .unwrap();

    // Локальная панель.
    let ll = invoke(
        &w,
        "sftp_local_list",
        json!({ "query": { "localPath": local.to_string_lossy(), "showHidden": false } }),
    )
    .unwrap();
    assert_eq!(ll["entries"][0]["name"], "data.bin");
    assert_eq!(ll["entries"][0]["kind"], "file");
    let home = invoke(
        &w,
        "sftp_local_list",
        json!({ "query": { "localPath": "", "showHidden": false, "getHome": true } }),
    )
    .unwrap();
    assert!(home["path"].as_str().is_some_and(|p| !p.is_empty()));

    // Отмена: большой файл, отменяем на первом же прогрессе.
    let big = local.join("big.bin");
    fs::write(&big, vec![7u8; 40 * 1024 * 1024]).unwrap();
    let w2 = w.clone();
    let big_path = big.to_string_lossy().into_owned();
    let worker = std::thread::spawn(move || {
        invoke(
            &w2,
            "sftp_transfer_to_remote",
            json!({ "query": { "sessionId": "ssh-s", "localPath": big_path, "remotePath": "/" } }),
        )
    });
    let active = wait_for(&progress, T, |e| {
        e["status"] == "active" && e["filename"] == "big.bin"
    });
    let cancelled = invoke(
        &w,
        "sftp_cancel_transfer",
        json!({ "query": { "sessionId": "ssh-s", "transferId": active["transferId"] } }),
    )
    .unwrap();
    assert_eq!(cancelled, true);
    assert!(worker.join().unwrap().is_ok());
    wait_for(&progress, T, |e| {
        e["status"] == "cancelled" && e["filename"] == "big.bin"
    });
    assert!(
        !dir.join("srv").join("big.bin").exists(),
        "partial remote file must be removed"
    );
    assert_eq!(
        invoke(
            &w,
            "sftp_cancel_transfer",
            json!({ "query": { "sessionId": "ssh-s", "transferId": "unknown" } })
        )
        .unwrap(),
        false
    );

    invoke(
        &w,
        "sftp_close",
        json!({ "query": { "sessionId": "ssh-s" } }),
    )
    .unwrap();
    assert!(invoke(
        &w,
        "sftp_list",
        json!({ "query": { "sessionId": "ssh-s", "remotePath": "/" } })
    )
    .is_err());
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "ssh-s" } }),
    )
    .unwrap();
}

/// Совместимость с независимой реализацией SSH (публичный демо-сервер Rebex,
/// общеизвестные демо-учётки, только чтение). Нужен интернет: `--ignored`.
#[test]
#[ignore]
fn rebex_public_demo_interop() {
    let dir = test_dir("ssh-rebex");
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    auto_trust(&app, &w);
    let data = events(&app, "ssh:data");
    let progress = events(&app, "sftp:progress");
    let q = json!({ "query": { "id": "rb", "label": "Rebex", "host": "test.rebex.net", "port": 22, "username": "demo",
                               "authType": "password", "password": "password" } });
    invoke(&w, "ssh_save_profile", q).unwrap();
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "rb-1", "profileId": "rb" } }),
    )
    .unwrap();
    let st = wait_for(&status, Duration::from_secs(20), |e| {
        e["sessionId"] == "rb-1" && (e["status"] == "connected" || e["status"] == "error")
    });
    assert_eq!(st["status"], "connected", "{st}");
    let first = wait_for(&data, Duration::from_secs(10), |e| e["sessionId"] == "rb-1");
    println!("shell says: {:?}", first["data"]);

    invoke(&w, "sftp_open", json!({ "query": { "sessionId": "rb-1" } })).unwrap();
    let root = invoke(
        &w,
        "sftp_list",
        json!({ "query": { "sessionId": "rb-1", "remotePath": "/" } }),
    )
    .unwrap();
    let names: Vec<&str> = root["entries"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| e["name"].as_str())
        .collect();
    println!("remote /: {names:?}");
    assert!(names.contains(&"readme.txt"));
    let local = dir.join("dl");
    fs::create_dir_all(&local).unwrap();
    invoke(&w, "sftp_transfer_to_local", json!({ "query": { "sessionId": "rb-1", "localPath": local.to_string_lossy(), "remotePath": "/readme.txt" } })).unwrap();
    wait_for(&progress, Duration::from_secs(20), |e| {
        e["status"] == "done"
    });
    let text = fs::read_to_string(local.join("readme.txt")).unwrap();
    println!("readme.txt: {} bytes", text.len());
    assert!(!text.is_empty());
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "rb-1" } }),
    )
    .unwrap();
    wait_for(&status, Duration::from_secs(10), |e| {
        e["sessionId"] == "rb-1" && e["status"] == "disconnected"
    });
}

fn decide(w: &tauri::WebviewWindow<tauri::test::MockRuntime>, sid: &str, trust: bool) -> Value {
    invoke(
        w,
        "ssh_hostkey_decision",
        json!({ "query": { "sessionId": sid, "trust": trust } }),
    )
    .unwrap()
}

fn known_hosts(dir: &std::path::Path) -> Value {
    fs::read_to_string(dir.join("app").join("ssh-known-hosts.json"))
        .map(|s| serde_json::from_str(&s).unwrap())
        .unwrap_or(Value::Null)
}

/// TOFU целиком: отказ на первом входе, доверие, тихий повтор, смена ключа
/// (отказ по умолчанию и явная замена), закрытие сессии во время вопроса.
#[test]
fn host_key_tofu_cycle() {
    let dir = test_dir("ssh-tofu");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    let hostkey = events(&app, "ssh:hostkey");
    let id = format!("127.0.0.1:{}", srv.port);
    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "pt", "password", Some("secret"), None),
    )
    .unwrap();
    let connect = |sid: &str| {
        invoke(
            &w,
            "ssh_connect",
            json!({ "query": { "sessionId": sid, "profileId": "pt" } }),
        )
        .unwrap()
    };

    // 1. Первый вход: вопрос с реальным fingerprint сервера → «нет» → отказ, ничего не сохранено.
    connect("t1");
    let ev = wait_for(&hostkey, T, |e| e["sessionId"] == "t1");
    assert_eq!(ev["fingerprint"], srv.host_fingerprint.as_str());
    assert_eq!(
        (
            ev["host"].as_str(),
            ev["port"].as_u64(),
            ev["algorithm"].as_str()
        ),
        (
            Some("127.0.0.1"),
            Some(u64::from(srv.port)),
            Some("ssh-ed25519")
        )
    );
    assert!(ev.get("previousFingerprint").is_none());
    assert_eq!(decide(&w, "t1", false), true);
    let e = wait_for(&status, T, status_for("t1", "error"));
    assert!(
        e["error"].as_str().unwrap().contains("не подтверждён"),
        "{e}"
    );
    assert!(known_hosts(&dir).get(&id).is_none());

    // 2. «Да» → вход, ключ сохранён.
    connect("t2");
    wait_for(&hostkey, T, |e| e["sessionId"] == "t2");
    decide(&w, "t2", true);
    wait_for(&status, T, status_for("t2", "connected"));
    assert_eq!(
        known_hosts(&dir)[&id]["fingerprint"],
        srv.host_fingerprint.as_str()
    );
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "t2" } }),
    )
    .unwrap();

    // 3. Повтор — без вопроса.
    connect("t3");
    wait_for(&status, T, status_for("t3", "connected"));
    assert!(
        hostkey.try_iter().next().is_none(),
        "known host must not be asked again"
    );
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "t3" } }),
    )
    .unwrap();

    // 4. Сохранённый ключ «другой» (имитация подмены) → вопрос с предупреждением → «нет» → отказ.
    let fake = json!({ id.clone(): { "algorithm": "ssh-ed25519", "fingerprint": "SHA256:fake", "addedAt": 1 } });
    fs::write(
        dir.join("app").join("ssh-known-hosts.json"),
        fake.to_string(),
    )
    .unwrap();
    connect("t4");
    let ev = wait_for(&hostkey, T, |e| e["sessionId"] == "t4");
    assert_eq!(ev["previousFingerprint"], "SHA256:fake");
    decide(&w, "t4", false);
    let e = wait_for(&status, T, status_for("t4", "error"));
    let msg = e["error"].as_str().unwrap();
    assert!(
        msg.contains("изменился")
            && msg.contains("SHA256:fake")
            && msg.contains(&srv.host_fingerprint),
        "{msg}"
    );
    assert_eq!(known_hosts(&dir)[&id]["fingerprint"], "SHA256:fake");

    // 5. Сессию закрыли, пока висел вопрос → отказ, решение уже неактуально.
    connect("t5");
    wait_for(&hostkey, T, |e| e["sessionId"] == "t5");
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "t5" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("t5", "error"));
    assert_eq!(decide(&w, "t5", true), false);

    // 6. Явная замена ключа в диалоге → вход, сохранён новый ключ.
    connect("t6");
    wait_for(&hostkey, T, |e| e["sessionId"] == "t6");
    decide(&w, "t6", true);
    wait_for(&status, T, status_for("t6", "connected"));
    assert_eq!(
        known_hosts(&dir)[&id]["fingerprint"],
        srv.host_fingerprint.as_str()
    );
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "t6" } }),
    )
    .unwrap();
}

/// Время в диалоге не входит в 15-секундный таймаут подключения.
#[test]
fn host_key_prompt_pauses_connect_timeout() {
    let dir = test_dir("ssh-tofu-wait");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    let hostkey = events(&app, "ssh:hostkey");
    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "pw", "password", Some("secret"), None),
    )
    .unwrap();
    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "slow", "profileId": "pw" } }),
    )
    .unwrap();
    wait_for(&hostkey, T, |e| e["sessionId"] == "slow");
    std::thread::sleep(Duration::from_secs(17));
    assert!(
        status.try_iter().all(|e| e["status"] != "error"),
        "timed out while user was deciding"
    );
    decide(&w, "slow", true);
    wait_for(&status, T, status_for("slow", "connected"));
}

/// После подключения бэкенд определяет ОС сервера (логотип в списке хостов),
/// сохраняет её в профиле и сообщает фронту; редактирование её не стирает.
#[test]
fn os_detected_after_connect_and_kept_on_edit() {
    let dir = test_dir("ssh-os");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    let changed = events(&app, "ssh:profiles-changed");
    auto_trust(&app, &w);

    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "po", "password", Some("secret"), None),
    )
    .unwrap();
    assert!(invoke(&w, "ssh_list_profiles", json!({})).unwrap()[0]
        .get("osId")
        .is_none());

    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "os-1", "profileId": "po" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("os-1", "connected"));
    changed.recv_timeout(T).expect("profiles-changed event");
    assert_eq!(
        invoke(&w, "ssh_list_profiles", json!({})).unwrap()[0]["osId"],
        "ubuntu"
    );
    // Терминал после пробы продолжает работать.
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "os-1" } }),
    )
    .unwrap();

    // Правка названия — ОС остаётся; смена хоста — сбрасывается.
    let mut edit = profile(srv.port, "po", "password", Some("secret"), None);
    edit["query"]["label"] = json!("Renamed");
    assert_eq!(
        invoke(&w, "ssh_save_profile", edit.clone()).unwrap()["osId"],
        "ubuntu"
    );
    edit["query"]["host"] = json!("localhost");
    assert!(invoke(&w, "ssh_save_profile", edit)
        .unwrap()
        .get("osId")
        .is_none());
}

/// TCP-эхо на 127.0.0.1 — «сервис», до которого идут туннели.
fn echo_server() -> u16 {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            std::thread::spawn(move || {
                let mut s = s;
                let mut r = s.try_clone().unwrap();
                let _ = std::io::copy(&mut r, &mut s);
            });
        }
    });
    port
}

fn roundtrip(stream: &mut std::net::TcpStream, msg: &[u8]) -> Vec<u8> {
    use std::io::{Read, Write};
    stream.set_read_timeout(Some(T)).unwrap();
    stream.write_all(msg).unwrap();
    let mut buf = vec![0u8; msg.len()];
    stream.read_exact(&mut buf).unwrap();
    buf
}

fn tunnel(list: &Value, id: &str) -> Value {
    list.as_array()
        .unwrap()
        .iter()
        .find(|t| t["id"] == id)
        .cloned()
        .unwrap_or(Value::Null)
}

#[test]
fn tunnels_local_socks_remote_autostart_and_stop() {
    use std::io::{Read, Write};
    let dir = test_dir("ssh-tunnels");
    let srv = ssh_test_server::start(dir.join("srv"));
    let (app, w) = app_in(&dir.join("app"));
    let status = events(&app, "ssh:status");
    let tun_events = events(&app, "ssh:tunnels");
    auto_trust(&app, &w);
    let echo = echo_server();

    invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "pt", "password", Some("secret"), None),
    )
    .unwrap();
    let saved = invoke(
        &w,
        "ssh_save_tunnels",
        json!({ "query": { "profileId": "pt", "tunnels": [
            { "id": "db", "kind": "local", "bindHost": "127.0.0.1", "bindPort": 0,
              "targetHost": "127.0.0.1", "targetPort": echo, "label": "Echo", "autoStart": true }
        ] } }),
    )
    .unwrap();
    assert_eq!(saved["tunnels"][0]["label"], "Echo");
    // Некорректный туннель не сохраняется.
    let bad = invoke(
        &w,
        "ssh_save_tunnels",
        json!({ "query": { "profileId": "pt", "tunnels": [
            { "id": "x", "kind": "local", "bindHost": "127.0.0.1", "bindPort": 1, "targetHost": "", "targetPort": 0 } ] } }),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "E_INVALID_INPUT");
    // Правка профиля формой не стирает туннели.
    let edited = invoke(
        &w,
        "ssh_save_profile",
        profile(srv.port, "pt", "password", Some("secret"), None),
    )
    .unwrap();
    assert_eq!(edited["tunnels"].as_array().unwrap().len(), 1);

    invoke(
        &w,
        "ssh_connect",
        json!({ "query": { "sessionId": "st", "profileId": "pt" } }),
    )
    .unwrap();
    wait_for(&status, T, status_for("st", "connected"));
    wait_for(&tun_events, T, |e| e["sessionId"] == "st");

    // 1. Автозапущенный -L.
    let list = invoke(
        &w,
        "ssh_tunnel_list",
        json!({ "query": { "sessionId": "st" } }),
    )
    .unwrap();
    let db = tunnel(&list, "db");
    let local_port = db["boundPort"].as_u64().unwrap() as u16;
    assert!(local_port > 0);
    let mut s = std::net::TcpStream::connect(("127.0.0.1", local_port)).unwrap();
    assert_eq!(roundtrip(&mut s, b"hello over -L"), b"hello over -L");

    // 2. SOCKS5 (-D) до эхо-сервера по имени localhost.
    let socks = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "socks", "kind": "dynamic", "bindHost": "127.0.0.1", "bindPort": 0 } } }),
    )
    .unwrap();
    let socks_port = socks["boundPort"].as_u64().unwrap() as u16;
    let mut c = std::net::TcpStream::connect(("127.0.0.1", socks_port)).unwrap();
    c.set_read_timeout(Some(T)).unwrap();
    c.write_all(&[5, 1, 0]).unwrap();
    let mut greet = [0u8; 2];
    c.read_exact(&mut greet).unwrap();
    assert_eq!(greet, [5, 0]);
    let mut req = vec![5, 1, 0, 3, 9];
    req.extend_from_slice(b"127.0.0.1");
    req.extend_from_slice(&echo.to_be_bytes());
    c.write_all(&req).unwrap();
    let mut rep = [0u8; 10];
    c.read_exact(&mut rep).unwrap();
    assert_eq!(rep[1], 0, "SOCKS CONNECT succeeded");
    assert_eq!(roundtrip(&mut c, b"via socks"), b"via socks");

    // 3. -R: порт на сервере → эхо на этом компьютере.
    let remote = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "rev", "kind": "remote", "bindHost": "127.0.0.1", "bindPort": 0,
                                                        "targetHost": "127.0.0.1", "targetPort": echo } } }),
    )
    .unwrap();
    let server_port = remote["boundPort"].as_u64().unwrap() as u16;
    assert!(server_port > 0);
    let mut r = std::net::TcpStream::connect(("127.0.0.1", server_port)).unwrap();
    assert_eq!(roundtrip(&mut r, b"back through -R"), b"back through -R");

    // 4. Ошибки: сервер запрещает внешний адрес, локальный порт занят, повторный id.
    let denied = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "rev2", "kind": "remote", "bindHost": "0.0.0.0", "bindPort": 0,
                                                        "targetHost": "127.0.0.1", "targetPort": echo } } }),
    )
    .unwrap_err();
    assert_eq!(denied["code"], "E_FORWARD_DENIED");
    let busy = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "busy", "kind": "local", "bindHost": "127.0.0.1", "bindPort": local_port,
                                                        "targetHost": "127.0.0.1", "targetPort": echo } } }),
    )
    .unwrap_err();
    assert_eq!(busy["code"], "E_PORT_BUSY");
    let dup = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "db", "kind": "local", "bindHost": "127.0.0.1", "bindPort": 0,
                                                        "targetHost": "127.0.0.1", "targetPort": echo } } }),
    )
    .unwrap_err();
    assert_eq!(dup["code"], "E_BUSY");

    // 5. Статистика.
    let list = invoke(
        &w,
        "ssh_tunnel_list",
        json!({ "query": { "sessionId": "st" } }),
    )
    .unwrap();
    assert_eq!(list.as_array().unwrap().len(), 3);
    let db = tunnel(&list, "db");
    assert!(db["bytesSent"].as_u64().unwrap() >= 13);
    assert!(db["bytesReceived"].as_u64().unwrap() >= 13);
    assert_eq!(db["totalConnections"], 1);
    assert_eq!(db["activeConnections"], 1);
    assert!(tunnel(&list, "rev")["bytesReceived"].as_u64().unwrap() >= 15);

    // 6. Остановка: соединения рвутся, порт закрывается.
    assert_eq!(
        invoke(
            &w,
            "ssh_tunnel_stop",
            json!({ "query": { "sessionId": "st", "tunnelId": "db" } })
        )
        .unwrap(),
        true
    );
    let mut buf = [0u8; 4];
    let n = s.read(&mut buf).unwrap_or(0);
    assert_eq!(n, 0, "existing connection closed on stop");
    assert!(std::net::TcpStream::connect(("127.0.0.1", local_port)).is_err());
    invoke(
        &w,
        "ssh_tunnel_stop",
        json!({ "query": { "sessionId": "st", "tunnelId": "rev" } }),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    // Сервер перестал слушать проброшенный порт.
    assert!(std::net::TcpStream::connect(("127.0.0.1", server_port))
        .map(|mut s| {
            s.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let _ = s.write_all(b"x");
            let mut b = [0u8; 1];
            s.read(&mut b).unwrap_or(0) == 0
        })
        .unwrap_or(true));

    // 7. Отключение сессии гасит оставшиеся туннели.
    invoke(
        &w,
        "ssh_disconnect",
        json!({ "query": { "sessionId": "st" } }),
    )
    .unwrap();
    std::thread::sleep(Duration::from_millis(200));
    assert!(std::net::TcpStream::connect(("127.0.0.1", socks_port)).is_err());
    let list = invoke(
        &w,
        "ssh_tunnel_list",
        json!({ "query": { "sessionId": "st" } }),
    )
    .unwrap();
    assert!(list.as_array().unwrap().is_empty());
    let err = invoke(
        &w,
        "ssh_tunnel_start",
        json!({ "query": { "sessionId": "st", "spec": { "id": "late", "kind": "dynamic", "bindHost": "127.0.0.1", "bindPort": 0 } } }),
    )
    .unwrap_err();
    assert_eq!(err["code"], "E_NOT_CONNECTED");
}
