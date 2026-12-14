//! Сквозные проверки стыка фронт ↔ бэкенд через mock-runtime Tauri.
//!
//! Каждая команда вызывается через настоящий IPC-слой с тем же JSON, который
//! формирует мост `src/bridge/netpulse.ts` (`{ query: {...camelCase} }`), а события
//! ловятся так же, как их получает `listen()` во фронте. Сеть — только 127.0.0.1.

use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tauri::ipc::{CallbackFn, InvokeBody};
use tauri::test::{
    get_ipc_response, mock_builder, mock_context, noop_assets, MockRuntime, INVOKE_KEY,
};
use tauri::webview::InvokeRequest;
use tauri::{App, Listener, WebviewWindow, WebviewWindowBuilder};

/// Уникальный каталог внутри `src-tauri/target/test-tmp` (никогда вне проекта).
pub(crate) fn test_dir(tag: &str) -> std::path::PathBuf {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("test-tmp")
        .join(format!(
            "{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ))
}

pub(crate) fn app() -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    app_in(&test_dir("ipc"))
}

pub(crate) fn app_in(dir: &std::path::Path) -> (App<MockRuntime>, WebviewWindow<MockRuntime>) {
    let dir = dir.to_path_buf();
    let app = crate::app_builder(mock_builder())
        .build(mock_context(noop_assets()))
        .expect("mock app");
    crate::manage_storage(&app, &dir, crate::secrets::Secrets::fixed([42; 32]));
    let webview = WebviewWindowBuilder::new(&app, "main", Default::default())
        .build()
        .expect("webview");
    (app, webview)
}

pub(crate) fn invoke(
    webview: &WebviewWindow<MockRuntime>,
    cmd: &str,
    body: Value,
) -> Result<Value, Value> {
    let url = if cfg!(windows) {
        "http://tauri.localhost"
    } else {
        "tauri://localhost"
    };
    get_ipc_response(
        webview,
        InvokeRequest {
            cmd: cmd.into(),
            callback: CallbackFn(0),
            error: CallbackFn(1),
            url: url.parse().unwrap(),
            body: InvokeBody::Json(body),
            headers: Default::default(),
            invoke_key: INVOKE_KEY.to_string(),
        },
    )
    .map(|b| b.deserialize::<Value>().unwrap())
}

pub(crate) fn events(app: &App<MockRuntime>, name: &str) -> Receiver<Value> {
    let (tx, rx) = channel();
    app.listen_any(name, move |e| {
        let _ = tx.send(serde_json::from_str::<Value>(e.payload()).unwrap());
    });
    rx
}

/// Ждёт событие, удовлетворяющее условию (или паникует по таймауту).
pub(crate) fn wait_for(
    rx: &Receiver<Value>,
    within: Duration,
    pred: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = Instant::now() + within;
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        let ev = rx
            .recv_timeout(left)
            .expect("expected event did not arrive in time");
        if pred(&ev) {
            return ev;
        }
    }
}

fn local_listener() -> (std::net::TcpListener, u16) {
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    (l, port)
}

#[test]
fn app_and_settings_commands() {
    let (_app, w) = app();
    let info = invoke(&w, "app_get_platform_info", json!({})).unwrap();
    assert!(
        info["platform"].is_string()
            && info["tauriVersion"].is_string()
            && info["rawSocketsAvailable"].is_boolean()
    );

    let s = invoke(&w, "app_get_settings", json!({})).unwrap();
    assert_eq!(s["concurrencyLimit"], 64);
    let s = invoke(
        &w,
        "app_set_settings",
        json!({ "patch": { "theme": "dark", "locale": "uz" } }),
    )
    .unwrap();
    assert_eq!(
        (
            s["theme"].as_str(),
            s["locale"].as_str(),
            s["concurrencyLimit"].as_u64()
        ),
        (Some("dark"), Some("uz"), Some(64))
    );
    assert_eq!(
        invoke(&w, "app_get_settings", json!({})).unwrap()["theme"],
        "dark"
    );
}

#[test]
fn errors_keep_ipc_error_shape() {
    let (_app, w) = app();
    // AppError → { code, message } — мост превращает его в { ok:false, error }.
    let e = invoke(
        &w,
        "dns_lookup",
        json!({ "query": { "host": "a.b", "type": "A", "server": "bad" } }),
    )
    .unwrap_err();
    assert_eq!(e["code"], "E_INVALID_IP");
    assert!(e["message"].is_string());
    let e = invoke(
        &w,
        "scanner_start",
        json!({ "query": { "sessionId": "scan-1", "range": "10.0.0.5-10.0.0.1" } }),
    )
    .unwrap_err();
    assert_eq!(e["code"], "E_INVALID_RANGE");
    // Ошибка формы запроса — строка от Tauri; мост приводит её к E_INTERNAL.
    assert!(
        invoke(&w, "dns_lookup", json!({ "query": { "type": "A" } }))
            .unwrap_err()
            .is_string()
    );
}

#[test]
fn ping_check_ports_and_subnet() {
    let (_app, w) = app();
    let (_l, port) = local_listener();
    let r = invoke(
        &w,
        "ping_check_ports",
        json!({ "query": { "host": "127.0.0.1", "ports": [port], "timeoutMs": 1000 } }),
    )
    .unwrap();
    assert_eq!(r[0]["port"], port);
    assert_eq!(r[0]["status"], "open");
    let once = invoke(
        &w,
        "ping_once",
        json!({ "query": { "host": "127.0.0.1", "timeoutMs": 1000 } }),
    )
    .unwrap();
    assert_eq!(once["alive"], true);
    assert!(once["raw"].is_string());
    let subnet = invoke(&w, "scanner_detect_subnet", json!({})).unwrap();
    assert!(subnet.is_null() || subnet["cidr"].is_string());
}

#[test]
fn portscan_emits_host_and_done_progress() {
    let (app, w) = app();
    let hosts = events(&app, "portscan:host");
    let progress = events(&app, "portscan:progress");
    let (_l, port) = local_listener();
    let q = json!({ "query": { "sessionId": "portscan-1", "host": "127.0.0.1", "preset": "custom",
                               "customRange": port.to_string(), "timeoutMs": 1000, "grabBanner": false } });
    invoke(&w, "portscan_start", q).unwrap();
    let h = wait_for(&hosts, Duration::from_secs(5), |e| e["port"] == port);
    assert_eq!(
        (h["sessionId"].as_str(), h["status"].as_str()),
        (Some("portscan-1"), Some("open"))
    );
    let done = wait_for(&progress, Duration::from_secs(5), |e| e["done"] == true);
    assert_eq!(
        (
            done["scanned"].as_u64(),
            done["total"].as_u64(),
            done["openCount"].as_u64()
        ),
        (Some(1), Some(1), Some(1))
    );
}

#[test]
fn scanner_emits_host_and_method() {
    let (app, w) = app();
    let hosts = events(&app, "scanner:host");
    let progress = events(&app, "scanner:progress");
    let q = json!({ "query": { "sessionId": "scan-2", "range": "127.0.0.1", "timeoutMs": 1000, "resolveNames": false } });
    invoke(&w, "scanner_start", q).unwrap();
    let h = wait_for(&hosts, Duration::from_secs(5), |e| {
        e["host"]["ip"] == "127.0.0.1"
    });
    assert_eq!(h["host"]["alive"], true);
    let done = wait_for(&progress, Duration::from_secs(10), |e| e["done"] == true);
    assert!(matches!(done["method"].as_str(), Some("raw" | "system")));
    assert_eq!(done["found"], 1);
}

#[test]
fn continuous_ping_ticks_until_stopped() {
    let (app, w) = app();
    let ticks = events(&app, "ping:tick");
    invoke(&w, "ping_start_continuous", json!({ "query": { "sessionId": "ping-1", "host": "127.0.0.1", "intervalMs": 200, "timeoutMs": 1000 } })).unwrap();
    let first = wait_for(&ticks, Duration::from_secs(5), |e| {
        e["sessionId"] == "ping-1"
    });
    let second = wait_for(&ticks, Duration::from_secs(5), |e| {
        e["sessionId"] == "ping-1"
    });
    assert_eq!(
        (first["seq"].as_u64(), second["seq"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(first["alive"], true);
    invoke(
        &w,
        "ping_stop_continuous",
        json!({ "query": { "sessionId": "ping-1" } }),
    )
    .unwrap();
    // После stop новых тиков нет (допускаем один, уже летевший в момент остановки).
    std::thread::sleep(Duration::from_millis(1500));
    let late: Vec<Value> = ticks.try_iter().collect();
    assert!(late.len() <= 1, "ticks after stop: {late:?}");
}

#[test]
fn tracer_route_and_samples_until_stopped() {
    let (app, w) = app();
    let routes = events(&app, "tracer:route");
    let samples = events(&app, "tracer:sample");
    // Вставленный URL трассируется по хосту.
    let q = json!({ "query": { "sessionId": "trace-1", "target": "http://127.0.0.1:8080/path", "maxHops": 3, "intervalMs": 300,
                               "timeoutMs": 500, "resolveNames": false } });
    invoke(&w, "tracer_start", q).unwrap();
    let r = wait_for(&routes, Duration::from_secs(10), |e| {
        e["sessionId"] == "trace-1"
    });
    assert_eq!(r["target"], "127.0.0.1");
    // Windows — ICMP API, как у tracert; другие ОС — raw-сокеты или системная утилита.
    let expected = if cfg!(windows) {
        &["api"][..]
    } else {
        &["raw", "system"][..]
    };
    assert!(
        expected.contains(&r["method"].as_str().unwrap()),
        "method: {}",
        r["method"]
    );
    assert_eq!(
        r["hops"].as_array().unwrap().last().unwrap()["ip"],
        "127.0.0.1"
    );
    let s = wait_for(&samples, Duration::from_secs(10), |e| {
        e["sessionId"] == "trace-1"
    });
    assert!(s["hop"].is_u64());
    let updated = wait_for(&routes, Duration::from_secs(10), |e| {
        e["hops"][0]["sent"].as_u64() >= Some(1)
    });
    assert_eq!(updated["monitoring"], true);
    invoke(
        &w,
        "tracer_stop",
        json!({ "query": { "sessionId": "trace-1" } }),
    )
    .unwrap();
}

#[test]
fn tracer_reports_bad_and_unknown_targets() {
    let (_app, w) = app();
    let start = |target: &str| {
        invoke(
            &w,
            "tracer_start",
            json!({ "query": { "sessionId": "trace-bad", "target": target, "maxHops": 2 } }),
        )
        .unwrap_err()
    };
    assert_eq!(start("https://")["code"], "E_INVALID_INPUT");
    // .invalid по RFC 2606 никогда не резолвится.
    let e = start("https://no-such-host.invalid/");
    assert_eq!(e["code"], "E_DNS");
    assert!(e["message"]
        .as_str()
        .unwrap()
        .contains("no-such-host.invalid"));
}

#[test]
fn local_ports_list_shape() {
    let (_app, w) = app();
    let (_l, port) = local_listener();
    let list = invoke(&w, "localports_list", json!({})).unwrap();
    let mine = list
        .as_array()
        .unwrap()
        .iter()
        .find(|e| e["port"] == port && e["protocol"] == "TCP");
    assert!(mine.is_some(), "own listener {port} not found");
    assert!(mine.unwrap()["pid"].is_u64());
}

#[test]
fn subdomains_emits_done_progress() {
    let (app, w) = app();
    let progress = events(&app, "subdomains:progress");
    // Оба источника выключены: без сети проверяем только контракт команды и события.
    let q = json!({ "query": { "sessionId": "subdomains-1", "domain": "https://Example.com/x", "useCrtSh": false, "useBruteforce": false } });
    invoke(&w, "subdomains_start", q).unwrap();
    let done = wait_for(&progress, Duration::from_secs(5), |e| e["done"] == true);
    assert_eq!(
        (
            done["sessionId"].as_str(),
            done["phase"].as_str(),
            done["found"].as_u64()
        ),
        (Some("subdomains-1"), Some("done"), Some(0))
    );
    invoke(
        &w,
        "subdomains_cancel",
        json!({ "query": { "sessionId": "subdomains-1" } }),
    )
    .unwrap();
    let e = invoke(&w, "subdomains_start", json!({ "query": { "sessionId": "s", "domain": "  ", "useCrtSh": true, "useBruteforce": true } })).unwrap_err();
    assert_eq!(e["code"], "E_INVALID_INPUT");
}

/// Мини-HTTP-сервер: на каждый запрос отвечает `(status, body)` из очереди.
fn fake_http(responses: Vec<(u16, String)>) -> String {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener =
        tauri::async_runtime::block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let addr = listener.local_addr().unwrap();
    tauri::async_runtime::spawn(async move {
        for (code, body) in responses {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            let resp = format!(
                "HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });
    format!("http://{addr}/repos/x/y/releases/latest")
}

#[test]
fn updater_check_states_and_open_releases() {
    use std::sync::{Arc, Mutex};
    use tauri::Manager;

    let (app, w) = app();
    let url = fake_http(vec![
        (200, json!({ "tag_name": "v99.0.0", "name": "Big", "body": "notes", "published_at": "2026-12-01" }).to_string()),
        (200, json!({ "tag_name": "v0.0.1" }).to_string()),
        (403, "{}".into()),
    ]);
    let opened: Arc<Mutex<Vec<String>>> = Arc::default();
    let rec = opened.clone();
    app.manage(crate::commands::updater::UpdaterState::new(
        url,
        Box::new(move |u| {
            rec.lock().unwrap().push(u.to_string());
            Ok(())
        }),
    ));
    let states = events(&app, "updater:state");

    assert_eq!(
        invoke(&w, "updater_get_state", json!({})).unwrap(),
        json!({ "status": "idle" })
    );

    invoke(&w, "updater_check", json!({})).unwrap();
    wait_for(&states, Duration::from_secs(5), |e| {
        e["status"] == "checking"
    });
    let avail = wait_for(&states, Duration::from_secs(5), |e| {
        e["status"] == "available"
    });
    assert_eq!(
        (
            avail["info"]["version"].as_str(),
            avail["info"]["releaseNotes"].as_str()
        ),
        (Some("99.0.0"), Some("notes"))
    );
    assert_eq!(
        avail["info"]["downloadUrl"],
        "https://github.com/impuLseUZ/netpulse.uz/releases/latest"
    );
    assert_eq!(
        invoke(&w, "updater_get_state", json!({})).unwrap()["status"],
        "available"
    );

    invoke(&w, "updater_check", json!({})).unwrap();
    wait_for(&states, Duration::from_secs(5), |e| {
        e["status"] == "not-available"
    });

    invoke(&w, "updater_check", json!({})).unwrap();
    let err = wait_for(&states, Duration::from_secs(5), |e| e["status"] == "error");
    assert_eq!(err["error"], "GitHub API: 403");

    invoke(&w, "updater_open_releases", json!({})).unwrap();
    assert_eq!(
        *opened.lock().unwrap(),
        vec!["https://github.com/impuLseUZ/netpulse.uz/releases/latest".to_string()]
    );
}

/// Сырой HTTP-сервер для тестов инспектора: на каждое соединение — ответ из списка
/// (`None` — принять соединение и молчать, чтобы проверить отмену).
fn raw_http(responses: Vec<Option<String>>) -> u16 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener =
        tauri::async_runtime::block_on(tokio::net::TcpListener::bind("127.0.0.1:0")).unwrap();
    let port = listener.local_addr().unwrap().port();
    tauri::async_runtime::spawn(async move {
        for resp in responses {
            let Ok((mut sock, _)) = listener.accept().await else {
                return;
            };
            let mut buf = [0u8; 4096];
            let _ = sock.read(&mut buf).await;
            match resp {
                Some(r) => {
                    let _ = sock.write_all(r.as_bytes()).await;
                }
                None => {
                    tokio::time::sleep(Duration::from_secs(30)).await;
                }
            }
        }
    });
    port
}

#[test]
fn httpinspect_redirect_timing_version_remote_addr() {
    let (_app, w) = app();
    let port = raw_http(vec![
        Some(
            "HTTP/1.1 302 Found
Location: /final
Content-Length: 0
Connection: close

"
            .into(),
        ),
        Some(
            "HTTP/1.1 200 OK
Content-Type: application/json
Set-Cookie: sid=1; HttpOnly
Content-Length: 11
Connection: close

{\"ok\":true}"
                .into(),
        ),
    ]);
    let q = json!({ "query": { "url": format!("http://127.0.0.1:{port}/start"), "method": "GET", "headers": [],
                               "followRedirects": true, "requestId": "r1" } });
    let r = invoke(&w, "httpinspect_send", q).unwrap();
    assert_eq!(r["status"], 200);
    assert_eq!(r["httpVersion"], "HTTP/1.1");
    assert_eq!(r["remoteAddr"], format!("127.0.0.1:{port}"));
    assert_eq!(r["isJson"], true);
    assert_eq!(r["redirectChain"][0]["status"], 302);
    assert!(r["redirectChain"][0]["timeMs"].is_u64());
    assert!(r["ttfbMs"].as_u64().unwrap() <= r["elapsedMs"].as_u64().unwrap());
    assert!(r["headers"]
        .as_array()
        .unwrap()
        .iter()
        .any(|h| h["key"] == "set-cookie"));
}

#[test]
fn httpinspect_cancel_in_flight_request() {
    let (_app, w) = app();
    let port = raw_http(vec![None]);
    let w2 = w.clone();
    let started = Instant::now();
    let worker = std::thread::spawn(move || {
        invoke(
            &w2,
            "httpinspect_send",
            json!({ "query": { "url": format!("http://127.0.0.1:{port}/slow"),
            "method": "GET", "headers": [], "followRedirects": true, "requestId": "slow-1", "timeoutMs": 20000 } }),
        )
    });
    // Ждём, пока запрос зарегистрируется, и отменяем.
    let mut cancelled = false;
    for _ in 0..50 {
        std::thread::sleep(Duration::from_millis(50));
        if invoke(
            &w,
            "httpinspect_cancel",
            json!({ "query": { "requestId": "slow-1" } }),
        )
        .unwrap()
            == true
        {
            cancelled = true;
            break;
        }
    }
    assert!(cancelled);
    let err = worker.join().unwrap().unwrap_err();
    assert_eq!(err["code"], "E_CANCELLED");
    assert!(started.elapsed() < Duration::from_secs(10));
    assert_eq!(
        invoke(
            &w,
            "httpinspect_cancel",
            json!({ "query": { "requestId": "slow-1" } })
        )
        .unwrap(),
        false
    );
}

#[test]
fn iplocation_commands_over_ipc() {
    use crate::commands::iplocation::test_mmdb;
    let dir = test_dir("ipc-geoip");
    std::fs::create_dir_all(dir.join("geoip")).unwrap();
    std::fs::write(
        dir.join("geoip").join("dbip-city-lite.mmdb"),
        test_mmdb::build(test_mmdb::city_record(), "DBIP-City-Lite"),
    )
    .unwrap();
    let (_app, w) = app_in(&dir);

    let st = invoke(&w, "iplocation_status", json!({})).unwrap();
    let ds = st["datasets"].as_array().unwrap();
    assert_eq!(ds.len(), 3);
    assert_eq!(
        ds.iter().find(|d| d["id"] == "city").unwrap()["installed"],
        true
    );
    assert_eq!(
        ds.iter().find(|d| d["id"] == "asn").unwrap()["installed"],
        false
    );

    let items = invoke(
        &w,
        "iplocation_lookup",
        json!({ "query": { "targets": ["84.54.70.1", "10.0.0.1"], "ptr": false } }),
    )
    .unwrap();
    assert_eq!(items[0]["ips"][0]["geo"]["countryCode"], "UZ");
    assert_eq!(items[0]["ips"][0]["geo"]["city"]["ru"], "Ташкент");
    assert_eq!(items[1]["ips"][0]["scope"], "private");

    let after = invoke(
        &w,
        "iplocation_delete",
        json!({ "query": { "dataset": "city" } }),
    )
    .unwrap();
    assert_eq!(after["installed"], false);
    assert!(!dir.join("geoip").join("dbip-city-lite.mmdb").exists());

    let err = invoke(&w, "iplocation_rdap", json!({ "query": { "ip": "nope" } })).unwrap_err();
    assert_eq!(err["code"], "E_INVALID_IP");
    assert_eq!(
        invoke(&w, "iplocation_cancel_download", json!({})).unwrap(),
        false
    );
}

#[test]
fn monitor_tcp_down_up_alerts_http_keyword_pause_delete() {
    use std::sync::{Arc, Mutex};
    use tauri::Manager;
    let dir = test_dir("ipc-monitor");
    let (app, w) = app_in(&dir);
    let notes: Arc<Mutex<Vec<String>>> = Arc::default();
    let n2 = notes.clone();
    app.state::<crate::commands::monitor::MonitorState>()
        .set_notifier(Arc::new(move |title: &str, _body: &str| {
            n2.lock().unwrap().push(title.to_string())
        }));
    let updates = events(&app, "monitor:update");
    let alerts = events(&app, "monitor:alert");

    // TCP-цель: слушатель, который потом закроем.
    let (listener, port) = local_listener();
    let accept = std::thread::spawn(move || {
        listener.set_nonblocking(true).unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            let _ = listener.accept();
            std::thread::sleep(Duration::from_millis(20));
        }
    });
    let saved = invoke(
        &w,
        "monitor_save",
        json!({ "query": { "name": "DB", "kind": "tcp", "target": "127.0.0.1", "port": port, "intervalSec": 3600, "timeoutMs": 1000 } }),
    )
    .unwrap();
    let id = saved["target"]["id"].as_str().unwrap().to_string();
    assert!(id.starts_with("mon-"));
    let up = wait_for(&updates, Duration::from_secs(5), |e| {
        e["target"]["id"] == id.as_str()
    });
    assert_eq!(up["live"]["health"], "up");
    assert!(up["live"]["history"][0]["ms"].is_number());

    // Слушатель закрыт → две неудачи подряд → down + уведомление.
    accept.join().unwrap();
    let first = invoke(&w, "monitor_check_now", json!({ "query": { "id": id } })).unwrap();
    assert_eq!(first["live"]["health"], "up", "one failure is tolerated");
    let second = invoke(&w, "monitor_check_now", json!({ "query": { "id": id } })).unwrap();
    assert_eq!(second["live"]["health"], "down");
    let alert = wait_for(&alerts, Duration::from_secs(5), |e| e["health"] == "down");
    assert_eq!(alert["name"], "DB");
    assert!(alert["error"].as_str().unwrap().contains(&port.to_string()));
    assert_eq!(notes.lock().unwrap().as_slice(), ["DB недоступен"]);

    // Порт снова слушает → up и уведомление о восстановлении.
    let again = std::net::TcpListener::bind(("127.0.0.1", port)).unwrap();
    let back = invoke(&w, "monitor_check_now", json!({ "query": { "id": id } })).unwrap();
    assert_eq!(back["live"]["health"], "up");
    wait_for(&alerts, Duration::from_secs(5), |e| e["health"] == "up");
    assert_eq!(notes.lock().unwrap().len(), 2);
    drop(again);

    // HTTP с ключевым словом.
    let ok_body = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nstatus: ok";
    let http_port = raw_http(vec![
        Some(ok_body.into()),
        Some(ok_body.into()),
        Some(ok_body.into()),
    ]);
    let url = format!("http://127.0.0.1:{http_port}/health");
    let web = invoke(
        &w,
        "monitor_save",
        json!({ "query": { "name": "API", "kind": "http", "target": url, "intervalSec": 3600, "timeoutMs": 2000, "keyword": "ok" } }),
    )
    .unwrap();
    let web_id = web["target"]["id"].as_str().unwrap().to_string();
    let h = wait_for(&updates, Duration::from_secs(5), |e| {
        e["target"]["id"] == web_id.as_str()
    });
    assert_eq!(h["live"]["health"], "up");
    assert_eq!(h["live"]["history"][0]["code"], 200);
    // Тот же адрес, другое слово — история сохраняется, проверка не проходит.
    let mut changed = web["target"].clone();
    changed["keyword"] = json!("degraded");
    invoke(&w, "monitor_save", json!({ "query": changed })).unwrap();
    let miss = wait_for(&updates, Duration::from_secs(5), |e| {
        e["target"]["id"] == web_id.as_str() && e["live"]["checks"] == 2
    });
    assert_eq!(miss["live"]["history"][1]["ok"], false);
    assert!(miss["live"]["history"][1]["error"]
        .as_str()
        .unwrap()
        .contains("degraded"));

    // Пауза, уведомления, удаление, файл на диске.
    let paused = invoke(
        &w,
        "monitor_set_enabled",
        json!({ "query": { "id": web_id, "enabled": false } }),
    )
    .unwrap();
    assert_eq!(paused["live"]["health"], "paused");
    assert_eq!(
        invoke(
            &w,
            "monitor_set_notify",
            json!({ "query": { "notify": false } })
        )
        .unwrap(),
        false
    );
    let list = invoke(&w, "monitor_list", json!({})).unwrap();
    assert_eq!(list["notify"], false);
    assert_eq!(list["monitors"].as_array().unwrap().len(), 2);
    let invalid = invoke(
        &w,
        "monitor_save",
        json!({ "query": { "name": "x", "kind": "tcp", "target": "127.0.0.1", "intervalSec": 60, "timeoutMs": 1000 } }),
    )
    .unwrap_err();
    assert_eq!(invalid["code"], "E_INVALID_INPUT");
    invoke(&w, "monitor_delete", json!({ "query": { "id": id } })).unwrap();
    let on_disk = std::fs::read_to_string(dir.join("monitors.json")).unwrap();
    assert!(on_disk.contains("API") && !on_disk.contains("\"DB\""));
}

#[test]
fn wol_devices_save_dedupe_wake_delete() {
    let dir = test_dir("ipc-wol");
    let (_app, w) = app_in(&dir);
    let rx = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    rx.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
    let port = rx.local_addr().unwrap().port();

    let d = invoke(
        &w,
        "wol_save",
        json!({ "query": { "name": " NAS ", "mac": "aa-bb-cc-dd-ee-ff", "broadcast": "127.0.0.1", "port": port } }),
    )
    .unwrap();
    assert_eq!(d["mac"], "AA:BB:CC:DD:EE:FF");
    assert_eq!(d["name"], "NAS");
    let id = d["id"].as_str().unwrap().to_string();
    // Тот же MAC — обновление, а не дубль.
    let again = invoke(
        &w,
        "wol_save",
        json!({ "query": { "name": "NAS-2", "mac": "AABBCCDDEEFF", "broadcast": "127.0.0.1", "port": port } }),
    )
    .unwrap();
    assert_eq!(again["id"], id.as_str());
    assert_eq!(
        invoke(&w, "wol_list", json!({}))
            .unwrap()
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let r = invoke(&w, "wol_wake", json!({ "query": { "id": id } })).unwrap();
    assert_eq!(r["sentTo"][0], format!("127.0.0.1:{port}"));
    let mut buf = [0u8; 200];
    let n = rx.recv(&mut buf).unwrap();
    assert_eq!(n, 102);
    assert_eq!(&buf[6..12], &[0xAA, 0xBB, 0xCC, 0xDD, 0xEE, 0xFF]);
    assert!(invoke(&w, "wol_list", json!({})).unwrap()[0]["lastSentAt"].is_u64());

    let bad = invoke(
        &w,
        "wol_save",
        json!({ "query": { "name": "x", "mac": "12:34" } }),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "E_INVALID_INPUT");
    invoke(&w, "wol_delete", json!({ "query": { "id": id } })).unwrap();
    assert!(invoke(&w, "wol_list", json!({}))
        .unwrap()
        .as_array()
        .unwrap()
        .is_empty());
}

#[test]
fn http_collections_roundtrip_without_plaintext_secrets() {
    let dir = test_dir("ipc-httpcol");
    let (_app, w) = app_in(&dir);
    assert_eq!(
        invoke(&w, "httpcol_load", json!({})).unwrap()["collections"],
        json!([])
    );
    let doc = json!({ "query": {
        "collections": [{ "id": "c1", "name": "API", "requests": [{ "id": "r1", "name": "Me",
            "draft": { "method": "GET", "url": "{{baseUrl}}/me",
                       "headers": [{ "id": "h", "key": "Authorization", "value": "Bearer topsecret", "enabled": true }],
                       "auth": { "mode": "bearer", "token": "tok-123", "username": "", "password": "" } } }] }],
        "environments": [{ "id": "e1", "name": "Prod", "variables": [
            { "key": "baseUrl", "value": "https://api.example.com", "secret": false, "enabled": true },
            { "key": "apiKey", "value": "k-999", "secret": true, "enabled": true } ] }],
        "activeEnvironment": "e1" } });
    invoke(&w, "httpcol_save", doc.clone()).unwrap();
    let disk = std::fs::read_to_string(dir.join("http-collections.json")).unwrap();
    for leaked in ["topsecret", "tok-123", "k-999"] {
        assert!(!disk.contains(leaked), "{leaked} leaked to disk");
    }
    let loaded = invoke(&w, "httpcol_load", json!({})).unwrap();
    assert_eq!(loaded, doc["query"]);
    let bad = invoke(
        &w,
        "httpcol_save",
        json!({ "query": { "collections": [{ "id": "c", "name": "" }] } }),
    )
    .unwrap_err();
    assert_eq!(bad["code"], "E_INVALID_INPUT");
}
