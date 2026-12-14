//! Мониторинг доступности — новое для Tauri-версии.
//!
//! Цели (`monitors.json`): ping, TCP-порт или HTTP(S)-адрес с интервалом проверки.
//! Для каждой включённой цели — фоновая задача; результат каждой проверки уходит во
//! фронт событием `monitor:update`. Цель считается упавшей после `FAIL_THRESHOLD`
//! неудач подряд (защита от единичных потерь), поднявшейся — после первой удачи.
//! Смена состояния — событие `monitor:alert` и системное уведомление (если включены).
//! История — в памяти (последние `HISTORY_LEN` проверок), после перезапуска начинается заново.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::sync::watch;

use super::ping::{check_tcp, now_ms, PortStatus};
use crate::error::{AppError, AppResult};
use crate::store::JsonStore;

pub const UPDATE_EVENT: &str = "monitor:update";
pub const ALERT_EVENT: &str = "monitor:alert";
const HISTORY_LEN: usize = 360;
const EVENTS_LEN: usize = 50;
pub const FAIL_THRESHOLD: u32 = 2;
const MAX_BODY: usize = 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MonitorKind {
    Ping,
    Tcp,
    Http,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorTarget {
    #[serde(default)]
    pub id: String,
    pub name: String,
    pub kind: MonitorKind,
    /// Хост (ping/tcp) или URL (http).
    pub target: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    pub interval_sec: u32,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default = "yes")]
    pub enabled: bool,
    /// HTTP: подстрока, которая должна быть в теле ответа.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
}

fn default_timeout() -> u64 {
    5000
}

fn yes() -> bool {
    true
}

impl MonitorTarget {
    pub fn validate(&self) -> AppResult<()> {
        let bad = |m: &str| Err(AppError::new("E_INVALID_INPUT", m));
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 80 {
            return bad("Укажите название (до 80 символов)");
        }
        let t = self.target.trim();
        match self.kind {
            MonitorKind::Http => {
                if !(t.starts_with("http://") || t.starts_with("https://"))
                    || t.len() < 10
                    || t.contains(char::is_whitespace)
                {
                    return bad("Адрес должен начинаться с http:// или https://");
                }
            }
            MonitorKind::Ping | MonitorKind::Tcp => {
                if t.is_empty()
                    || t.len() > 253
                    || t.contains(char::is_whitespace)
                    || t.contains('/')
                {
                    return bad("Укажите хост или IP-адрес");
                }
            }
        }
        if self.kind == MonitorKind::Tcp && !matches!(self.port, Some(p) if p > 0) {
            return bad("Укажите порт");
        }
        if !(10..=86_400).contains(&self.interval_sec) {
            return bad("Интервал — от 10 секунд до суток");
        }
        if !(500..=60_000).contains(&self.timeout_ms) {
            return bad("Таймаут — от 0,5 до 60 секунд");
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorFile {
    #[serde(default = "yes")]
    pub notify: bool,
    #[serde(default)]
    pub targets: Vec<MonitorTarget>,
}

/// Без файла уведомления включены (как и при чтении старого файла без поля).
impl Default for MonitorFile {
    fn default() -> Self {
        Self {
            notify: true,
            targets: Vec::new(),
        }
    }
}

// ── Живое состояние ─────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Unknown,
    Up,
    Down,
    Paused,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub ts: u64,
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ms: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// HTTP-код ответа.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<u16>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StateChange {
    pub ts: u64,
    pub health: Health,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub health: Health,
    /// С какого момента в текущем состоянии.
    pub since: u64,
    pub fails_in_row: u32,
    pub checks: u64,
    pub failures: u64,
    pub history: VecDeque<Sample>,
    pub events: VecDeque<StateChange>,
}

impl Default for Live {
    fn default() -> Self {
        Self {
            health: Health::Unknown,
            since: now_ms(),
            fails_in_row: 0,
            checks: 0,
            failures: 0,
            history: VecDeque::new(),
            events: VecDeque::new(),
        }
    }
}

impl Live {
    /// Учесть проверку; `Some(change)` — состояние сменилось (для уведомления).
    pub fn apply(&mut self, s: Sample) -> Option<StateChange> {
        self.checks += 1;
        if s.ok {
            self.fails_in_row = 0;
        } else {
            self.failures += 1;
            self.fails_in_row += 1;
        }
        let next = if s.ok {
            Health::Up
        } else if self.fails_in_row >= FAIL_THRESHOLD || self.health == Health::Down {
            Health::Down
        } else {
            self.health // одна неудача — ещё не падение
        };
        let error = s.error.clone();
        let ts = s.ts;
        self.history.push_back(s);
        while self.history.len() > HISTORY_LEN {
            self.history.pop_front();
        }
        if next == self.health {
            return None;
        }
        // Первая удачная проверка после запуска — не событие, а начальное состояние.
        let notable = !(self.health == Health::Unknown && next == Health::Up);
        self.health = next;
        self.since = ts;
        let change = StateChange {
            ts,
            health: next,
            error,
        };
        if notable {
            self.events.push_back(change.clone());
            while self.events.len() > EVENTS_LEN {
                self.events.pop_front();
            }
            Some(change)
        } else {
            None
        }
    }
}

struct TargetRuntime {
    live: Mutex<Live>,
    stop: watch::Sender<bool>,
}

pub type Notifier = Arc<dyn Fn(&str, &str) + Send + Sync>;

pub struct MonitorState {
    store: JsonStore<MonitorFile>,
    runtime: Mutex<HashMap<String, Arc<TargetRuntime>>>,
    notifier: Mutex<Option<Notifier>>,
}

impl MonitorState {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            store: JsonStore::new(path),
            runtime: Mutex::new(HashMap::new()),
            notifier: Mutex::new(None),
        }
    }

    /// Как показывать системное уведомление (в main — tauri-plugin-notification).
    pub fn set_notifier(&self, n: Notifier) {
        if let Ok(mut g) = self.notifier.lock() {
            *g = Some(n);
        }
    }

    fn live_of(&self, id: &str) -> Option<Live> {
        let rt = self.runtime.lock().ok()?.get(id).cloned()?;
        let live = rt.live.lock().ok()?.clone();
        Some(live)
    }

    fn view(&self, t: &MonitorTarget) -> MonitorView {
        let mut live = self.live_of(&t.id).unwrap_or_default();
        if !t.enabled {
            live.health = Health::Paused;
        }
        MonitorView {
            target: t.clone(),
            live,
        }
    }

    fn stop_task(&self, id: &str) -> Option<Live> {
        let rt = self.runtime.lock().ok()?.remove(id)?;
        let _ = rt.stop.send(true);
        let live = rt.live.lock().ok()?.clone();
        Some(live)
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorView {
    pub target: MonitorTarget,
    pub live: Live,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorOverview {
    pub notify: bool,
    pub monitors: Vec<MonitorView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorAlert {
    pub id: String,
    pub name: String,
    pub health: Health,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

// ── Проверки ────────────────────────────────────────────────────────────────

fn http_client() -> &'static reqwest::Client {
    static C: OnceLock<reqwest::Client> = OnceLock::new();
    C.get_or_init(|| {
        reqwest::Client::builder()
            .user_agent(crate::net::USER_AGENT)
            .redirect(reqwest::redirect::Policy::limited(5))
            .build()
            .expect("static HTTP client config")
    })
}

fn sample(ok: bool, ms: Option<f64>, error: Option<String>, code: Option<u16>) -> Sample {
    Sample {
        ts: now_ms(),
        ok,
        ms: ms.map(|v| (v * 10.0).round() / 10.0),
        error,
        code,
    }
}

pub async fn check(t: &MonitorTarget) -> Sample {
    let timeout = Duration::from_millis(t.timeout_ms);
    let host = t.target.trim();
    match t.kind {
        MonitorKind::Ping => {
            let p = crate::icmp::system_ping(host, timeout).await;
            if p.alive {
                sample(true, p.time_ms, None, None)
            } else {
                sample(false, None, Some("Нет ответа на ping".into()), None)
            }
        }
        MonitorKind::Tcp => {
            let port = t.port.unwrap_or(0);
            let r = check_tcp(host, port, timeout).await;
            match r.status {
                PortStatus::Open => sample(true, r.time_ms.map(|v| v as f64), None, None),
                PortStatus::Closed => {
                    sample(false, None, Some(format!("Порт {port} закрыт")), None)
                }
                PortStatus::Filtered => {
                    sample(false, None, Some(format!("Порт {port} не отвечает")), None)
                }
            }
        }
        MonitorKind::Http => {
            let start = Instant::now();
            let resp = match http_client().get(host).timeout(timeout).send().await {
                Ok(r) => r,
                Err(e) => {
                    let msg = if e.is_timeout() {
                        "Таймаут ответа".to_string()
                    } else if e.is_connect() {
                        "Не удалось подключиться".to_string()
                    } else {
                        format!("Ошибка запроса: {e}")
                    };
                    return sample(false, None, Some(msg), None);
                }
            };
            let ms = start.elapsed().as_secs_f64() * 1000.0;
            let code = resp.status().as_u16();
            if !(200..400).contains(&code) {
                return sample(false, Some(ms), Some(format!("Ответ {code}")), Some(code));
            }
            if let Some(kw) = t.keyword.as_deref().filter(|k| !k.is_empty()) {
                let mut body = Vec::new();
                let mut stream = resp.bytes_stream();
                use futures_util::StreamExt;
                while let Some(Ok(chunk)) = stream.next().await {
                    body.extend_from_slice(&chunk);
                    if body.len() >= MAX_BODY {
                        break;
                    }
                }
                if !String::from_utf8_lossy(&body).contains(kw) {
                    return sample(
                        false,
                        Some(ms),
                        Some(format!("В ответе нет «{kw}»")),
                        Some(code),
                    );
                }
            }
            sample(true, Some(ms), None, Some(code))
        }
    }
}

/// Проверить цель, обновить состояние, разослать события. Возвращает снимок.
async fn run_check<R: Runtime>(app: &AppHandle<R>, rt: &TargetRuntime, t: &MonitorTarget) {
    let s = check(t).await;
    let (change, live) = {
        let Ok(mut live) = rt.live.lock() else { return };
        let change = live.apply(s);
        (change, live.clone())
    };
    let _ = app.emit(
        UPDATE_EVENT,
        MonitorView {
            target: t.clone(),
            live,
        },
    );
    if let Some(c) = change {
        let state = app.state::<MonitorState>();
        let alert = MonitorAlert {
            id: t.id.clone(),
            name: t.name.clone(),
            health: c.health,
            error: c.error.clone(),
        };
        let _ = app.emit(ALERT_EVENT, alert);
        let notify = state.store.read().notify;
        let notifier = state.notifier.lock().ok().and_then(|n| n.clone());
        if let (true, Some(n)) = (notify, notifier) {
            let (title, body) = match c.health {
                Health::Down => (
                    format!("{} недоступен", t.name),
                    c.error.unwrap_or_else(|| "Проверка не прошла".into()),
                ),
                _ => (format!("{} снова доступен", t.name), t.target.clone()),
            };
            n(&title, &body);
        }
    }
}

fn spawn_task<R: Runtime>(app: &AppHandle<R>, t: MonitorTarget, keep: Option<Live>) {
    let state = app.state::<MonitorState>();
    state.stop_task(&t.id);
    if !t.enabled {
        return;
    }
    let (stop, mut stop_rx) = watch::channel(false);
    let rt = Arc::new(TargetRuntime {
        live: Mutex::new(keep.unwrap_or_default()),
        stop,
    });
    if let Ok(mut m) = state.runtime.lock() {
        m.insert(t.id.clone(), rt.clone());
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let every = Duration::from_secs(u64::from(t.interval_sec));
        loop {
            run_check(&app, &rt, &t).await;
            tokio::select! {
                _ = stop_rx.wait_for(|v| *v) => break,
                _ = tokio::time::sleep(every) => {}
            }
        }
    });
}

/// Поднять задачи всех включённых целей (при старте приложения).
pub fn resume_all<R: Runtime>(app: &AppHandle<R>) {
    let targets = app.state::<MonitorState>().store.read().targets;
    for t in targets {
        spawn_task(app, t, None);
    }
}

fn new_id() -> String {
    use std::sync::atomic::{AtomicU32, Ordering};
    static N: AtomicU32 = AtomicU32::new(0);
    format!("mon-{:x}-{:x}", now_ms(), N.fetch_add(1, Ordering::Relaxed))
}

// ── Команды ─────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct IdQuery {
    pub id: String,
}

#[derive(Debug, Deserialize)]
pub struct EnabledQuery {
    pub id: String,
    pub enabled: bool,
}

#[derive(Debug, Deserialize)]
pub struct NotifyQuery {
    pub notify: bool,
}

#[tauri::command]
pub fn monitor_list(state: State<'_, MonitorState>) -> MonitorOverview {
    let file = state.store.read();
    MonitorOverview {
        notify: file.notify,
        monitors: file.targets.iter().map(|t| state.view(t)).collect(),
    }
}

/// Создать (пустой `id`) или изменить цель; задача перезапускается сразу.
#[tauri::command]
pub fn monitor_save<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, MonitorState>,
    query: MonitorTarget,
) -> AppResult<MonitorView> {
    let mut t = query;
    if t.kind != MonitorKind::Http {
        if let Some(host) = crate::net::host_from_input(&t.target) {
            t.target = host;
        }
    }
    t.validate()?;
    t.name = t.name.trim().to_string();
    t.target = t.target.trim().to_string();
    t.keyword = t
        .keyword
        .map(|k| k.trim().to_string())
        .filter(|k| !k.is_empty());
    if t.kind != MonitorKind::Tcp {
        t.port = None;
    }
    let mut keep = None;
    let saved = state.store.update(|f| {
        if t.id.is_empty() {
            t.id = new_id();
            f.targets.push(t.clone());
        } else {
            let slot = f
                .targets
                .iter_mut()
                .find(|x| x.id == t.id)
                .ok_or_else(|| AppError::new("E_NOT_FOUND", "Цель не найдена"))?;
            // Тот же адрес — история сохраняется, другой — начинается заново.
            if slot.kind == t.kind && slot.target == t.target && slot.port == t.port {
                keep = state.live_of(&t.id);
            }
            *slot = t.clone();
        }
        Ok(t.clone())
    })?;
    spawn_task(&app, saved.clone(), keep);
    Ok(state.view(&saved))
}

#[tauri::command]
pub fn monitor_delete(state: State<'_, MonitorState>, query: IdQuery) -> AppResult<()> {
    state.stop_task(&query.id);
    state.store.update(|f| {
        f.targets.retain(|t| t.id != query.id);
        Ok(())
    })
}

#[tauri::command]
pub fn monitor_set_enabled<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, MonitorState>,
    query: EnabledQuery,
) -> AppResult<MonitorView> {
    let t = state.store.update(|f| {
        let t = f
            .targets
            .iter_mut()
            .find(|t| t.id == query.id)
            .ok_or_else(|| AppError::new("E_NOT_FOUND", "Цель не найдена"))?;
        t.enabled = query.enabled;
        Ok(t.clone())
    })?;
    let keep = state.stop_task(&t.id);
    spawn_task(&app, t.clone(), keep);
    Ok(state.view(&t))
}

/// Проверить вне расписания (кнопка «Проверить сейчас»).
#[tauri::command]
pub async fn monitor_check_now<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, MonitorState>,
    query: IdQuery,
) -> AppResult<MonitorView> {
    let t = state
        .store
        .read()
        .targets
        .into_iter()
        .find(|t| t.id == query.id)
        .ok_or_else(|| AppError::new("E_NOT_FOUND", "Цель не найдена"))?;
    let rt = state
        .runtime
        .lock()
        .ok()
        .and_then(|m| m.get(&t.id).cloned());
    match rt {
        Some(rt) => run_check(&app, &rt, &t).await,
        // Цель на паузе: разовая проверка без изменения истории.
        None => {
            let s = check(&t).await;
            let mut view = state.view(&t);
            view.live.history.push_back(s);
            return Ok(view);
        }
    }
    Ok(state.view(&t))
}

#[tauri::command]
pub fn monitor_set_notify(state: State<'_, MonitorState>, query: NotifyQuery) -> AppResult<bool> {
    state.store.update(|f| {
        f.notify = query.notify;
        Ok(f.notify)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(ok: bool, ts: u64) -> Sample {
        Sample {
            ts,
            ok,
            ms: ok.then_some(12.0),
            error: (!ok).then(|| "boom".into()),
            code: None,
        }
    }

    #[test]
    fn state_machine_needs_two_failures_and_recovers_on_first_success() {
        let mut l = Live::default();
        assert_eq!(
            l.apply(s(true, 1)),
            None,
            "first success is the initial state, not an alert"
        );
        assert_eq!(l.health, Health::Up);
        assert_eq!(l.apply(s(false, 2)), None, "single failure is tolerated");
        assert_eq!(l.health, Health::Up);
        let down = l.apply(s(false, 3)).expect("down after 2 failures");
        assert_eq!(down.health, Health::Down);
        assert_eq!(down.error.as_deref(), Some("boom"));
        assert_eq!(l.since, 3);
        assert_eq!(l.apply(s(false, 4)), None);
        let up = l.apply(s(true, 5)).expect("recovered");
        assert_eq!(up.health, Health::Up);
        assert_eq!((l.checks, l.failures, l.events.len()), (5, 3, 2));
    }

    #[test]
    fn unknown_to_down_is_an_alert() {
        let mut l = Live::default();
        assert_eq!(l.apply(s(false, 1)), None);
        assert_eq!(l.health, Health::Unknown);
        assert_eq!(l.apply(s(false, 2)).unwrap().health, Health::Down);
    }

    #[test]
    fn history_is_bounded() {
        let mut l = Live::default();
        for i in 0..(HISTORY_LEN as u64 + 50) {
            l.apply(s(i % 7 != 0, i));
        }
        assert_eq!(l.history.len(), HISTORY_LEN);
        assert!(l.events.len() <= EVENTS_LEN);
    }

    #[test]
    fn validation() {
        let mut t = MonitorTarget {
            id: String::new(),
            name: "Site".into(),
            kind: MonitorKind::Http,
            target: "https://example.com".into(),
            port: None,
            interval_sec: 60,
            timeout_ms: 5000,
            enabled: true,
            keyword: None,
        };
        assert!(t.validate().is_ok());
        t.target = "example.com".into();
        assert!(t.validate().is_err());
        t.kind = MonitorKind::Tcp;
        assert!(t.validate().is_err(), "tcp needs a port");
        t.port = Some(443);
        assert!(t.validate().is_ok());
        t.interval_sec = 5;
        assert!(t.validate().is_err());
        t.interval_sec = 30;
        t.target = "bad host".into();
        assert!(t.validate().is_err());
        t.target = "10.0.0.1".into();
        t.name = "  ".into();
        assert!(t.validate().is_err());
    }
}
