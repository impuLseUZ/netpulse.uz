//! Subdomains Finder — порт `services/subdomains.ts` + `ipc/subdomains.ts`.
//!
//! Два независимых best-effort источника:
//!  1. Certificate Transparency (crt.sh) — пассивно, по реально выпущенным сертификатам;
//!  2. DNS-перебор по словарю (+ слова пользователя) — активно, A и AAAA.
//!
//! Найденные хосты и прогресс отдаются инкрементально событиями
//! `subdomains:host` / `subdomains:progress` (те же имена, что были у IPC-каналов).
//! Команда, как и раньше, завершается вместе с поиском; отмена — по `sessionId`.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use hickory_resolver::TokioResolver;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};

use super::settings::SettingsState;
use super::subdomain_wordlist::SUBDOMAIN_WORDLIST;
use crate::error::{AppError, AppResult};
use crate::net::{http_client, system_resolver};

const CRTSH_TIMEOUT: Duration = Duration::from_millis(12_000);
pub const HOST_EVENT: &str = "subdomains:host";
pub const PROGRESS_EVENT: &str = "subdomains:progress";

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SubdomainQuery {
    pub session_id: String,
    pub domain: String,
    pub use_crt_sh: bool,
    pub use_bruteforce: bool,
    pub concurrency: Option<u32>,
    pub timeout_ms: Option<u64>,
    pub extra_words: Option<Vec<String>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArg {
    pub session_id: String,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum SubdomainSource {
    Crtsh,
    Dns,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubdomainHost {
    pub session_id: String,
    pub subdomain: String,
    pub ips: Vec<String>,
    pub source: SubdomainSource,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Crtsh,
    Dns,
    Done,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubdomainProgress {
    pub session_id: String,
    pub phase: Phase,
    pub scanned: usize,
    pub total: usize,
    pub found: usize,
    pub done: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// Активные поиски: sessionId → флаг отмены.
#[derive(Default)]
pub struct SubdomainsState {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

#[derive(Debug, Deserialize)]
struct CrtShEntry {
    name_value: Option<String>,
}

/// Достаёт из имени сертификата валидные поддомены искомого домена (без wildcard).
fn names_from_crt_entry(name_value: &str, domain: &str) -> Vec<String> {
    let d = domain.to_lowercase();
    let suffix = format!(".{d}");
    name_value
        .split('\n')
        .map(|n| n.trim().to_lowercase())
        .filter(|n| !n.is_empty() && !n.contains('*') && (*n == d || n.ends_with(&suffix)))
        .collect()
}

/// Не бросает: ошибку/таймаут возвращает отдельным полем, чтобы UI честно показал
/// «источник не ответил», а не «у домена нет поддоменов».
pub(crate) async fn query_crt_sh(domain: &str) -> (Vec<String>, Option<String>) {
    let url = match reqwest::Url::parse_with_params(
        "https://crt.sh/",
        &[("q", format!("%.{domain}")), ("output", "json".to_string())],
    ) {
        Ok(u) => u,
        Err(_) => return (vec![], Some("crt.sh: недоступен".into())),
    };
    let req = http_client()
        .get(url)
        .header("Accept", "application/json")
        .timeout(CRTSH_TIMEOUT);
    let res = match req.send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return (vec![], Some("crt.sh: таймаут".into())),
        Err(_) => return (vec![], Some("crt.sh: недоступен".into())),
    };
    if !res.status().is_success() {
        return (
            vec![],
            Some(format!("crt.sh: HTTP {}", res.status().as_u16())),
        );
    }
    let bytes = match res.bytes().await {
        Ok(b) => b,
        Err(e) if e.is_timeout() => return (vec![], Some("crt.sh: таймаут".into())),
        Err(_) => return (vec![], Some("crt.sh: недоступен".into())),
    };
    let Ok(entries) = serde_json::from_slice::<Vec<CrtShEntry>>(&bytes) else {
        return (vec![], Some("crt.sh: недоступен".into()));
    };
    // Set с порядком вставки, как `new Set()` в JS.
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for e in entries {
        for n in names_from_crt_entry(e.name_value.as_deref().unwrap_or(""), domain) {
            if seen.insert(n.clone()) {
                names.push(n);
            }
        }
    }
    (names, None)
}

/// A и AAAA параллельно: поддомен может жить только на IPv6.
pub(crate) async fn resolve_ips(r: &TokioResolver, host: &str, timeout: Duration) -> Vec<String> {
    let v4 = async {
        match tokio::time::timeout(timeout, r.ipv4_lookup(host)).await {
            Ok(Ok(l)) => l.iter().map(|a| a.0.to_string()).collect(),
            _ => Vec::new(),
        }
    };
    let v6 = async {
        match tokio::time::timeout(timeout, r.ipv6_lookup(host)).await {
            Ok(Ok(l)) => l.iter().map(|a| a.0.to_string()).collect(),
            _ => Vec::new(),
        }
    };
    let (mut a, b): (Vec<String>, Vec<String>) = tokio::join!(v4, v6);
    a.extend(b);
    a
}

/// `domain.trim().toLowerCase().replace(/^https?:\/\//, '').replace(/\/.*$/, '')`
fn normalize_domain(raw: &str) -> String {
    let s = raw.trim().to_lowercase();
    let s = s
        .strip_prefix("https://")
        .or_else(|| s.strip_prefix("http://"))
        .unwrap_or(&s);
    s.split('/').next().unwrap_or("").to_string()
}

/// Кандидаты для перебора: словарь + слова пользователя, без повторов, в порядке вставки.
fn candidates(target: &str, extra: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    SUBDOMAIN_WORDLIST
        .iter()
        .map(|w| w.to_string())
        .chain(extra.iter().cloned())
        .filter(|w| seen.insert(w.clone()))
        .map(|w| format!("{w}.{target}"))
        .collect()
}

struct Search<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    session_id: &'a str,
    cancelled: &'a AtomicBool,
    seen: Mutex<HashSet<String>>,
}

impl<R: Runtime> Search<'_, R> {
    fn found(&self) -> usize {
        self.seen.lock().map(|s| s.len()).unwrap_or(0)
    }

    /// true, если имя новое (и теперь помечено как найденное).
    fn mark(&self, name: &str) -> bool {
        self.seen
            .lock()
            .map(|mut s| s.insert(name.to_string()))
            .unwrap_or(false)
    }

    fn progress(
        &self,
        phase: Phase,
        scanned: usize,
        total: usize,
        done: bool,
        error: Option<String>,
    ) {
        let ev = SubdomainProgress {
            session_id: self.session_id.to_string(),
            phase,
            scanned,
            total,
            found: self.found(),
            done,
            error,
        };
        let _ = self.app.emit(PROGRESS_EVENT, ev);
    }

    fn host(&self, subdomain: String, ips: Vec<String>, source: SubdomainSource) {
        let ev = SubdomainHost {
            session_id: self.session_id.to_string(),
            subdomain,
            ips,
            source,
        };
        let _ = self.app.emit(HOST_EVENT, ev);
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

async fn run<R: Runtime>(
    s: &Search<'_, R>,
    target: &str,
    q: &SubdomainQuery,
    concurrency: usize,
    timeout: Duration,
) -> AppResult<()> {
    let resolver = system_resolver(timeout, 1)?;

    // ── Фаза 1: Certificate Transparency (crt.sh) ──
    if q.use_crt_sh && !s.is_cancelled() {
        s.progress(Phase::Crtsh, 0, 0, false, None);
        let (names, error) = query_crt_sh(target).await;
        if error.is_some() {
            s.progress(Phase::Crtsh, 0, 0, false, error);
        }
        let total = names.len();
        let scanned = AtomicUsize::new(0);
        stream::iter(names)
            .map(|name| {
                let (resolver, scanned) = (&resolver, &scanned);
                async move {
                    if s.is_cancelled() {
                        return;
                    }
                    scanned.fetch_add(1, Ordering::Relaxed);
                    if s.mark(&name) {
                        let ips = resolve_ips(resolver, &name, timeout).await;
                        s.host(name, ips, SubdomainSource::Crtsh);
                    }
                    let n = scanned.load(Ordering::Relaxed);
                    if n.is_multiple_of(5) || n == total {
                        s.progress(Phase::Crtsh, n, total, false, None);
                    }
                }
            })
            .buffer_unordered(concurrency)
            .collect::<()>()
            .await;
    }

    // ── Фаза 2: DNS-перебор по словарю (+ слова пользователя) ──
    if q.use_bruteforce && !s.is_cancelled() {
        let list = candidates(target, q.extra_words.as_deref().unwrap_or(&[]));
        let total = list.len();
        let scanned = AtomicUsize::new(0);
        s.progress(Phase::Dns, 0, total, false, None);
        stream::iter(list)
            .map(|name| {
                let (resolver, scanned) = (&resolver, &scanned);
                async move {
                    if s.is_cancelled() {
                        return;
                    }
                    let ips = resolve_ips(resolver, &name, timeout).await;
                    let n = scanned.fetch_add(1, Ordering::Relaxed) + 1;
                    if !ips.is_empty() && s.mark(&name) {
                        s.host(name, ips, SubdomainSource::Dns);
                    }
                    if n.is_multiple_of(5) || n == total {
                        s.progress(Phase::Dns, n, total, false, None);
                    }
                }
            })
            .buffer_unordered(concurrency)
            .collect::<()>()
            .await;
    }
    Ok(())
}

#[tauri::command]
pub async fn subdomains_start<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SubdomainsState>,
    settings: State<'_, SettingsState>,
    query: SubdomainQuery,
) -> AppResult<()> {
    let target = normalize_domain(&query.domain);
    if target.is_empty() {
        return Err(AppError::new("E_INVALID_INPUT", "Пустой домен"));
    }
    let cfg = settings.get();
    let concurrency = query.concurrency.unwrap_or(cfg.concurrency_limit).max(1) as usize;
    let timeout = Duration::from_millis(
        query
            .timeout_ms
            .unwrap_or(cfg.default_timeout_ms as u64)
            .max(1),
    );

    let flag = Arc::new(AtomicBool::new(false));
    if let Ok(mut m) = state.active.lock() {
        m.insert(query.session_id.clone(), flag.clone());
    }
    let search = Search {
        app: &app,
        session_id: &query.session_id,
        cancelled: &flag,
        seen: Mutex::new(HashSet::new()),
    };

    let result = run(&search, &target, &query, concurrency, timeout).await;

    // finally: всегда финальный прогресс и снятие сессии.
    let found = search.found();
    search.progress(Phase::Done, found, found, true, None);
    if let Ok(mut m) = state.active.lock() {
        m.remove(&query.session_id);
    }
    result
}

#[tauri::command]
pub fn subdomains_cancel(state: State<'_, SubdomainsState>, query: SessionArg) {
    if let Ok(m) = state.active.lock() {
        if let Some(flag) = m.get(&query.session_id) {
            flag.store(true, Ordering::Relaxed);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crt_names_filtered() {
        let names = names_from_crt_entry(
            "*.Example.com\nwww.example.com\nexample.com\nevil-example.com\n\n",
            "example.com",
        );
        assert_eq!(names, vec!["www.example.com", "example.com"]);
    }

    #[test]
    fn domain_normalized() {
        assert_eq!(
            normalize_domain("  HTTPS://Example.com/path "),
            "example.com"
        );
        assert_eq!(normalize_domain("sub.a.b"), "sub.a.b");
    }

    #[test]
    fn candidates_dedup_keep_order() {
        let c = candidates("x.io", &["www".into(), "custom".into(), "custom".into()]);
        assert_eq!(c.first().map(String::as_str), Some("www.x.io"));
        assert_eq!(c.last().map(String::as_str), Some("custom.x.io"));
        assert_eq!(c.len(), SUBDOMAIN_WORDLIST.len() + 1);
    }

    #[test]
    fn progress_shape() {
        let p = SubdomainProgress {
            session_id: "s".into(),
            phase: Phase::Crtsh,
            scanned: 0,
            total: 0,
            found: 0,
            done: false,
            error: Some("crt.sh: таймаут".into()),
        };
        let v = serde_json::to_value(p).unwrap();
        assert_eq!(v["sessionId"], "s");
        assert_eq!(v["phase"], "crtsh");
        assert_eq!(v["error"], "crt.sh: таймаут");
    }
}
