//! Subdomains Finder — порт `services/subdomains.ts` + `ipc/subdomains.ts`, переработанный.
//!
//! Два независимых best-effort источника:
//!  1. Certificate Transparency (crt.sh) — пассивно, по реально выпущенным сертификатам;
//!  2. DNS-перебор по словарю (+ слова пользователя) — активно, A и AAAA.
//!
//! Найденные хосты и прогресс отдаются инкрементально событиями
//! `subdomains:host` / `subdomains:progress` (те же имена, что были у IPC-каналов).
//! Команда, как и раньше, завершается вместе с поиском; отмена — по `sessionId`.
//!
//! Почему результаты раньше «плавали» от запуска к запуску: домашние роутеры и
//! провайдерские DNS ограничивают всплески запросов и отвечают SERVFAIL/REFUSED или
//! молчат. Библиотека отдаёт SERVFAIL/REFUSED той же ошибкой, что и «имени нет», и
//! такие имена тихо пропадали. Теперь:
//!  - «имени нет» (NXDOMAIN/NODATA) отличается от «сервер не ответил» (`Lookup::Failed`);
//!  - неудавшиеся имена перепроверяются раундами с паузой, малой конкурентностью и
//!    свежим резолвером (без закэшированных ошибок);
//!  - что не удалось проверить и после повторов, честно возвращается числом;
//!  - wildcard DNS (`*.domain`) определяется заранее, совпадающие с ним имена скрыты.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::stream::{self, StreamExt};
use hickory_resolver::proto::op::ResponseCode;
use hickory_resolver::proto::ProtoErrorKind;
use hickory_resolver::{ResolveError, TokioResolver};
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Runtime, State};

use super::settings::SettingsState;
use super::subdomain_wordlist::SUBDOMAIN_WORDLIST;
use crate::error::{AppError, AppResult};
use crate::net::{http_client, system_resolver, tcp_resolver};

const CRTSH_TIMEOUT: Duration = Duration::from_secs(60);
const CRTSH_ATTEMPTS: usize = 2;
pub const HOST_EVENT: &str = "subdomains:host";
pub const PROGRESS_EVENT: &str = "subdomains:progress";

/// Одновременных DNS-запросов в первом проходе. Больше — и домашние роутеры начинают
/// отбрасывать запросы (проверено: при 64 терялась треть ответов).
const DNS_CONCURRENCY: usize = 12;
/// Нижняя граница таймаута одного запроса: общая настройка (1 с) для DNS под
/// нагрузкой мала.
const MIN_DNS_TIMEOUT: Duration = Duration::from_millis(2500);
/// Паузы перед раундами повторной проверки и их конкурентность.
const RETRY_DELAYS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(5),
    Duration::from_secs(10),
];
const RETRY_CONCURRENCY: usize = 4;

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
    /// Каким DNS проверять имена; по умолчанию — системным.
    #[serde(default)]
    pub resolver: DnsChoice,
}

/// DNS-сервер для проверки имён.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum DnsChoice {
    /// Системный (обычно роутер или провайдер) — как у остальных программ.
    #[default]
    System,
    /// Cloudflare 1.1.1.1 по TCP.
    Cloudflare,
    /// Google 8.8.8.8 по TCP.
    Google,
}

impl DnsChoice {
    fn resolver(self, timeout: Duration, attempts: usize) -> AppResult<TokioResolver> {
        let ip = match self {
            DnsChoice::System => return system_resolver(timeout, attempts),
            DnsChoice::Cloudflare => [1, 1, 1, 1],
            DnsChoice::Google => [8, 8, 8, 8],
        };
        Ok(tcp_resolver(std::net::IpAddr::from(ip), timeout, attempts))
    }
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

/// Состояние имени в DNS на момент проверки.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum HostStatus {
    /// Есть A/AAAA.
    Active,
    /// DNS точно ответил: адресов нет (есть только в старых сертификатах и т.п.).
    NoAddress,
    /// DNS так и не ответил — существование не проверено.
    Unchecked,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SubdomainHost {
    pub session_id: String,
    pub subdomain: String,
    pub ips: Vec<String>,
    pub source: SubdomainSource,
    pub status: HostStatus,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Phase {
    Crtsh,
    Dns,
    /// Повторная проверка имён, на которые DNS не ответил.
    Retry,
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
    /// Номер раунда повторной проверки (1..), только для `phase = retry`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub round: Option<u32>,
    /// Итог: сколько имён словаря так и не удалось проверить.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub unchecked: Option<usize>,
    /// Адреса wildcard-записи `*.domain`, если она есть.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wildcard_ips: Option<Vec<String>>,
    /// Сколько имён словаря скрыто как совпадения с wildcard.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub wildcard_hidden: Option<usize>,
    /// Итог: домен, который реально искали (после разбора ввода вроде `https://x.com/`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub target: Option<String>,
}

/// Активные поиски: sessionId → флаг отмены.
#[derive(Default)]
pub struct SubdomainsState {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

// ── Имена ───────────────────────────────────────────────────────────────────

/// Метка DNS: 1–63 символа `a-z0-9-_`, без дефиса по краям.
fn valid_label(l: &str) -> bool {
    !l.is_empty()
        && l.len() <= 63
        && !l.starts_with('-')
        && !l.ends_with('-')
        && l.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

fn valid_host(h: &str) -> bool {
    h.len() <= 253 && h.split('.').all(valid_label)
}

/// Поддомен `domain` из имени в сертификате: `*.dev.x.com` → `dev.x.com`; сам домен,
/// чужие имена, e-mail и прочий мусор отбрасываются.
fn subdomain_from_cert_name(raw: &str, domain: &str) -> Option<String> {
    let mut n = raw.trim().trim_end_matches('.').to_lowercase();
    while let Some(rest) = n.strip_prefix("*.") {
        n = rest.to_string();
    }
    let suffix = format!(".{domain}");
    (n.ends_with(&suffix) && n.len() > suffix.len() && valid_host(&n)).then_some(n)
}

/// Достаёт из поля `name_value` crt.sh поддомены искомого домена.
fn names_from_crt_entry(name_value: &str, domain: &str) -> Vec<String> {
    let d = domain.to_lowercase();
    name_value
        .split('\n')
        .filter_map(|n| subdomain_from_cert_name(n, &d))
        .collect()
}

/// Слово пользователя → метка(и) для перебора. Принимает и полное имя
/// (`api.example.com` при домене `example.com` → `api`), `*.`-префикс и регистр.
fn normalize_word(raw: &str, target: &str) -> Option<String> {
    let mut w = raw.trim().trim_end_matches('.').to_lowercase();
    if let Some(rest) = w.split_once("://").map(|(_, r)| r.to_string()) {
        w = rest;
    }
    while let Some(rest) = w.strip_prefix("*.") {
        w = rest.to_string();
    }
    if w == target {
        return None;
    }
    if let Some(stripped) = w.strip_suffix(&format!(".{target}")) {
        w = stripped.to_string();
    }
    valid_host(&w).then_some(w)
}

/// Кандидаты для перебора: словарь + слова пользователя, без повторов, в порядке вставки.
fn candidates(target: &str, extra: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    SUBDOMAIN_WORDLIST
        .iter()
        .map(|w| w.to_string())
        .chain(extra.iter().filter_map(|w| normalize_word(w, target)))
        .filter(|w| seen.insert(w.clone()))
        .map(|w| format!("{w}.{target}"))
        .collect()
}

// ── crt.sh ──────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
struct CrtShEntry {
    name_value: Option<String>,
}

enum CrtAttempt {
    Ok(Vec<u8>),
    /// Временная ошибка — имеет смысл повторить.
    Retry(String),
    Fatal(String),
}

async fn crt_sh_once(url: reqwest::Url) -> CrtAttempt {
    let req = http_client()
        .get(url)
        .header("Accept", "application/json")
        .timeout(CRTSH_TIMEOUT);
    let res = match req.send().await {
        Ok(r) => r,
        Err(e) if e.is_timeout() => return CrtAttempt::Retry("crt.sh: таймаут".into()),
        Err(_) => return CrtAttempt::Retry("crt.sh: недоступен".into()),
    };
    let status = res.status();
    if !status.is_success() {
        let msg = format!("crt.sh: HTTP {}", status.as_u16());
        // 404 crt.sh отдаёт при перегрузке (пустой результат — это 200 и `[]`).
        return if status.is_server_error() || matches!(status.as_u16(), 404 | 429) {
            CrtAttempt::Retry(msg)
        } else {
            CrtAttempt::Fatal(msg)
        };
    }
    match res.bytes().await {
        Ok(b) => CrtAttempt::Ok(b.to_vec()),
        Err(e) if e.is_timeout() => CrtAttempt::Retry("crt.sh: таймаут".into()),
        Err(_) => CrtAttempt::Retry("crt.sh: недоступен".into()),
    }
}

fn crt_sh_url(domain: &str, exclude_expired: bool) -> Option<reqwest::Url> {
    let mut params = vec![("q", format!("%.{domain}")), ("output", "json".to_string())];
    if exclude_expired {
        params.push(("exclude", "expired".to_string()));
    }
    reqwest::Url::parse_with_params("https://crt.sh/", &params).ok()
}

/// Не бросает: ошибку/таймаут возвращает отдельным полем, чтобы UI честно показал
/// «источник не ответил», а не «у домена нет поддоменов».
///
/// crt.sh медленный и перегруженный: по крупному домену ответ идёт ~40–60 с, при
/// нагрузке он отдаёт 404/502. Первая попытка — все сертификаты; при сбое вторая —
/// только действующие (запрос заметно легче).
pub(crate) async fn query_crt_sh(domain: &str) -> (Vec<String>, Option<String>) {
    let mut last_error = String::from("crt.sh: недоступен");
    let mut body = None;
    for attempt in 0..CRTSH_ATTEMPTS {
        if attempt > 0 {
            tokio::time::sleep(Duration::from_secs(3)).await;
        }
        let Some(url) = crt_sh_url(domain, attempt > 0) else {
            return (vec![], Some(last_error));
        };
        match crt_sh_once(url).await {
            CrtAttempt::Ok(b) => {
                body = Some(b);
                break;
            }
            CrtAttempt::Retry(e) => last_error = e,
            CrtAttempt::Fatal(e) => return (vec![], Some(e)),
        }
    }
    let Some(bytes) = body else {
        return (vec![], Some(last_error));
    };
    let Ok(entries) = serde_json::from_slice::<Vec<CrtShEntry>>(&bytes) else {
        return (vec![], Some("crt.sh: некорректный ответ".into()));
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

// ── DNS ─────────────────────────────────────────────────────────────────────

/// Итог проверки имени.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Lookup {
    Found(Vec<String>),
    /// DNS ответил: адресов нет. `nx` — имени не существует вовсе (NXDOMAIN).
    Missing {
        nx: bool,
    },
    /// Таймаут, SERVFAIL, REFUSED, сетевая ошибка — ответа по существу нет.
    Failed,
}

/// Окончательный ли это ответ «адресов нет». SERVFAIL/REFUSED библиотека отдаёт тем
/// же `NoRecordsFound`, поэтому смотрим на код ответа. `Some(nx)` — окончательный.
fn absence(e: &ResolveError) -> Option<bool> {
    match e.proto().map(|p| p.kind()) {
        Some(ProtoErrorKind::NoRecordsFound { response_code, .. }) => match *response_code {
            ResponseCode::NXDomain => Some(true),
            ResponseCode::NoError => Some(false),
            _ => None,
        },
        _ => None,
    }
}

fn outcome<L>(
    res: Result<Result<L, ResolveError>, tokio::time::error::Elapsed>,
    ips: impl FnOnce(L) -> Vec<String>,
) -> Lookup {
    match res {
        Ok(Ok(l)) => {
            let v = ips(l);
            if v.is_empty() {
                Lookup::Missing { nx: false }
            } else {
                Lookup::Found(v)
            }
        }
        Ok(Err(e)) => match absence(&e) {
            Some(nx) => Lookup::Missing { nx },
            None => Lookup::Failed,
        },
        Err(_) => Lookup::Failed,
    }
}

/// Сводит ответы A и AAAA: любой адрес — найдено; NXDOMAIN по любому типу — имени нет
/// совсем; оба «нет адресов» — нет адресов; иначе — не проверено.
fn combine(a: Lookup, aaaa: Lookup) -> Lookup {
    match (a, aaaa) {
        (Lookup::Found(mut x), Lookup::Found(y)) => {
            x.extend(y);
            Lookup::Found(x)
        }
        (Lookup::Found(x), _) | (_, Lookup::Found(x)) => Lookup::Found(x),
        (Lookup::Missing { nx: true }, _) | (_, Lookup::Missing { nx: true }) => {
            Lookup::Missing { nx: true }
        }
        (Lookup::Missing { .. }, Lookup::Missing { .. }) => Lookup::Missing { nx: false },
        _ => Lookup::Failed,
    }
}

/// A и AAAA параллельно: поддомен может жить только на IPv6.
pub(crate) async fn lookup_name(r: &TokioResolver, host: &str, timeout: Duration) -> Lookup {
    let (a, aaaa) = tokio::join!(
        tokio::time::timeout(timeout, r.ipv4_lookup(host)),
        tokio::time::timeout(timeout, r.ipv6_lookup(host)),
    );
    combine(
        outcome(a, |l| l.iter().map(|x| x.0.to_string()).collect()),
        outcome(aaaa, |l| l.iter().map(|x| x.0.to_string()).collect()),
    )
}

/// Событие проверки списка имён.
pub(crate) enum ScanEvent<'a> {
    /// Имя проверено (найдено или точно отсутствует).
    Checked { name: &'a str, result: &'a Lookup },
    /// Прогресс: `round` 0 — основной проход, 1.. — повторные.
    Progress {
        round: u32,
        scanned: usize,
        total: usize,
    },
}

/// Проверяет имена с повторами для тех, на которые DNS не ответил. Возвращает имена,
/// которые так и не удалось проверить.
pub(crate) async fn scan_names(
    names: Vec<String>,
    timeout: Duration,
    concurrency: usize,
    dns: DnsChoice,
    cancelled: &AtomicBool,
    on: &(dyn Fn(ScanEvent<'_>) + Sync),
) -> AppResult<Vec<String>> {
    let mut pending = names;
    for round in 0..=RETRY_DELAYS.len() as u32 {
        if pending.is_empty() || cancelled.load(Ordering::Relaxed) {
            break;
        }
        if round > 0 {
            let delay = RETRY_DELAYS[round as usize - 1];
            // Паузу можно прервать отменой.
            let step = Duration::from_millis(200);
            let mut waited = Duration::ZERO;
            while waited < delay && !cancelled.load(Ordering::Relaxed) {
                tokio::time::sleep(step).await;
                waited += step;
            }
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
        }
        // Свежий резолвер на раунд: в кэше прошлого могли остаться ошибки.
        let resolver = dns.resolver(timeout, if round == 0 { 1 } else { 2 })?;
        let conc = if round == 0 {
            concurrency
        } else {
            RETRY_CONCURRENCY
        };
        let total = pending.len();
        let scanned = AtomicUsize::new(0);
        let failed = Mutex::new(Vec::new());
        on(ScanEvent::Progress {
            round,
            scanned: 0,
            total,
        });
        stream::iter(pending)
            .map(|name| {
                let (resolver, scanned, failed) = (&resolver, &scanned, &failed);
                async move {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let result = lookup_name(resolver, &name, timeout).await;
                    if result == Lookup::Failed {
                        if let Ok(mut f) = failed.lock() {
                            f.push(name);
                        }
                    } else {
                        on(ScanEvent::Checked {
                            name: &name,
                            result: &result,
                        });
                    }
                    let n = scanned.fetch_add(1, Ordering::Relaxed) + 1;
                    if n.is_multiple_of(5) || n == total {
                        on(ScanEvent::Progress {
                            round,
                            scanned: n,
                            total,
                        });
                    }
                }
            })
            .buffer_unordered(conc.max(1))
            .collect::<()>()
            .await;
        pending = failed.into_inner().unwrap_or_default();
    }
    Ok(pending)
}

/// Завершается, когда поиск отменили.
async fn wait_cancelled(flag: &AtomicBool) {
    while !flag.load(Ordering::Relaxed) {
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Метка, которой заведомо нет: для проверки wildcard-записи.
fn random_label() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed) as u128;
    format!(
        "np-{:x}",
        (nanos ^ (n << 64) ^ u128::from(std::process::id())) & 0xffff_ffff_ffff
    )
}

/// Адреса wildcard-записи `*.target`, если она есть: две случайные метки, обе должны
/// разрешиться. `None` — wildcard нет (или DNS не ответил — тогда фильтровать нечем).
async fn detect_wildcard(
    target: &str,
    timeout: Duration,
    dns: DnsChoice,
) -> AppResult<Option<HashSet<String>>> {
    let resolver = dns.resolver(timeout, 2)?;
    let mut ips = HashSet::new();
    for _ in 0..2 {
        match lookup_name(&resolver, &format!("{}.{target}", random_label()), timeout).await {
            Lookup::Found(v) => ips.extend(v),
            _ => return Ok(None),
        }
    }
    Ok(Some(ips))
}

/// Совпадение с wildcard: все адреса имени — из адресов `*.domain`.
fn is_wildcard_hit(ips: &[String], wildcard: &HashSet<String>) -> bool {
    !ips.is_empty() && ips.iter().all(|ip| wildcard.contains(ip))
}

// ── Поиск ───────────────────────────────────────────────────────────────────

struct Search<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    session_id: &'a str,
    cancelled: &'a AtomicBool,
    seen: Mutex<HashSet<String>>,
}

#[derive(Default)]
struct Summary {
    unchecked: usize,
    wildcard_ips: Option<Vec<String>>,
    wildcard_hidden: usize,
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

    fn emit_progress(&self, p: SubdomainProgress) {
        let _ = self.app.emit(PROGRESS_EVENT, p);
    }

    fn progress(&self, phase: Phase, scanned: usize, total: usize, error: Option<String>) {
        self.emit_progress(SubdomainProgress {
            session_id: self.session_id.to_string(),
            phase,
            scanned,
            total,
            found: self.found(),
            done: false,
            error,
            round: None,
            unchecked: None,
            wildcard_ips: None,
            wildcard_hidden: None,
            target: None,
        });
    }

    fn scan_progress(&self, base: Phase, round: u32, scanned: usize, total: usize) {
        self.emit_progress(SubdomainProgress {
            session_id: self.session_id.to_string(),
            phase: if round == 0 { base } else { Phase::Retry },
            scanned,
            total,
            found: self.found(),
            done: false,
            error: None,
            round: (round > 0).then_some(round),
            unchecked: None,
            wildcard_ips: None,
            wildcard_hidden: None,
            target: None,
        });
    }

    fn host(&self, subdomain: &str, ips: Vec<String>, source: SubdomainSource, status: HostStatus) {
        let ev = SubdomainHost {
            session_id: self.session_id.to_string(),
            subdomain: subdomain.to_string(),
            ips,
            source,
            status,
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
) -> AppResult<Summary> {
    let mut summary = Summary::default();

    // ── Фаза 1: Certificate Transparency (crt.sh) ──
    // Имена из сертификатов реальны, даже если сейчас не резолвятся — показываем все,
    // со статусом.
    if q.use_crt_sh && !s.is_cancelled() {
        s.progress(Phase::Crtsh, 0, 0, None);
        // Ожидание crt.sh (до пары минут) прерывается кнопкой «Остановить».
        let (names, error) = tokio::select! {
            r = query_crt_sh(target) => r,
            _ = wait_cancelled(s.cancelled) => (vec![], None),
        };
        if error.is_some() {
            s.progress(Phase::Crtsh, 0, 0, error);
        }
        let names: Vec<String> = names.into_iter().filter(|n| s.mark(n)).collect();
        let unchecked = scan_names(
            names,
            timeout,
            concurrency,
            q.resolver,
            s.cancelled,
            &|ev| match ev {
                ScanEvent::Checked { name, result } => match result {
                    Lookup::Found(ips) => s.host(
                        name,
                        ips.clone(),
                        SubdomainSource::Crtsh,
                        HostStatus::Active,
                    ),
                    _ => s.host(name, vec![], SubdomainSource::Crtsh, HostStatus::NoAddress),
                },
                ScanEvent::Progress {
                    round,
                    scanned,
                    total,
                } => s.scan_progress(Phase::Crtsh, round, scanned, total),
            },
        )
        .await?;
        for name in unchecked {
            s.host(&name, vec![], SubdomainSource::Crtsh, HostStatus::Unchecked);
        }
    }

    // ── Фаза 2: DNS-перебор по словарю (+ слова пользователя) ──
    if q.use_bruteforce && !s.is_cancelled() {
        let wildcard = detect_wildcard(target, timeout, q.resolver).await?;
        summary.wildcard_ips = wildcard.as_ref().map(|w| {
            let mut v: Vec<String> = w.iter().cloned().collect();
            v.sort();
            v
        });
        let hidden = AtomicUsize::new(0);
        let list: Vec<String> = candidates(target, q.extra_words.as_deref().unwrap_or(&[]))
            .into_iter()
            .filter(|n| !s.seen.lock().map(|seen| seen.contains(n)).unwrap_or(false))
            .collect();
        let unchecked =
            scan_names(
                list,
                timeout,
                concurrency,
                q.resolver,
                s.cancelled,
                &|ev| match ev {
                    ScanEvent::Checked {
                        name,
                        result: Lookup::Found(ips),
                    } => {
                        if wildcard.as_ref().is_some_and(|w| is_wildcard_hit(ips, w)) {
                            hidden.fetch_add(1, Ordering::Relaxed);
                        } else if s.mark(name) {
                            s.host(name, ips.clone(), SubdomainSource::Dns, HostStatus::Active);
                        }
                    }
                    ScanEvent::Checked { .. } => {}
                    ScanEvent::Progress {
                        round,
                        scanned,
                        total,
                    } => s.scan_progress(Phase::Dns, round, scanned, total),
                },
            )
            .await?;
        summary.unchecked = unchecked.len();
        summary.wildcard_hidden = hidden.load(Ordering::Relaxed);
    }
    Ok(summary)
}

#[tauri::command]
pub async fn subdomains_start<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, SubdomainsState>,
    settings: State<'_, SettingsState>,
    query: SubdomainQuery,
) -> AppResult<()> {
    let target = crate::net::host_from_input(&query.domain)
        .filter(|h| h.parse::<std::net::IpAddr>().is_err() && h.contains('.'))
        .ok_or_else(|| AppError::new("E_INVALID_INPUT", "Укажите домен, например example.com"))?;
    let cfg = settings.get();
    let concurrency = query
        .concurrency
        .map(|c| c as usize)
        .unwrap_or(DNS_CONCURRENCY)
        .clamp(1, 64);
    let timeout = Duration::from_millis(
        query
            .timeout_ms
            .unwrap_or(cfg.default_timeout_ms as u64)
            .max(1),
    )
    .max(MIN_DNS_TIMEOUT);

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
    let summary = result.as_ref().ok();
    search.emit_progress(SubdomainProgress {
        session_id: query.session_id.clone(),
        phase: Phase::Done,
        scanned: found,
        total: found,
        found,
        done: true,
        error: None,
        round: None,
        unchecked: summary.map(|s| s.unchecked).filter(|n| *n > 0),
        wildcard_ips: summary.and_then(|s| s.wildcard_ips.clone()),
        wildcard_hidden: summary.map(|s| s.wildcard_hidden).filter(|n| *n > 0),
        target: Some(target.clone()),
    });
    if let Ok(mut m) = state.active.lock() {
        m.remove(&query.session_id);
    }
    result.map(|_| ())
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
            "*.Example.com\nwww.example.com\nexample.com\nevil-example.com\n\
             *.dev.example.com\nadmin@mail.example.com\nbad_.label-.example.com\n\n",
            "example.com",
        );
        // `*.example.com` → сам домен (не поддомен) — отброшен; `*.dev…` → `dev…`;
        // e-mail и метка с дефисом на конце — мусор.
        assert_eq!(names, vec!["www.example.com", "dev.example.com"]);
    }

    #[test]
    fn user_words_normalized() {
        let t = "example.com";
        assert_eq!(normalize_word(" API ", t).as_deref(), Some("api"));
        assert_eq!(normalize_word("api.example.com", t).as_deref(), Some("api"));
        assert_eq!(
            normalize_word("*.dev.example.com.", t).as_deref(),
            Some("dev")
        );
        assert_eq!(
            normalize_word("https://shop.example.com", t).as_deref(),
            Some("shop")
        );
        assert_eq!(normalize_word("a.b", t).as_deref(), Some("a.b"));
        assert_eq!(normalize_word("example.com", t), None);
        assert_eq!(normalize_word("bad word", t), None);
        assert_eq!(normalize_word("-x", t), None);
    }

    #[test]
    fn candidates_dedup_keep_order() {
        let c = candidates(
            "x.io",
            &[
                "www".into(),
                "custom".into(),
                "Custom.x.io".into(),
                "no pe".into(),
            ],
        );
        assert_eq!(c.first().map(String::as_str), Some("www.x.io"));
        assert_eq!(c.last().map(String::as_str), Some("custom.x.io"));
        assert_eq!(c.len(), SUBDOMAIN_WORDLIST.len() + 1);
    }

    #[test]
    fn lookups_combine() {
        let found = |s: &str| Lookup::Found(vec![s.to_string()]);
        let nx = Lookup::Missing { nx: true };
        let nodata = Lookup::Missing { nx: false };
        assert_eq!(
            combine(found("1.1.1.1"), found("::1")),
            Lookup::Found(vec!["1.1.1.1".into(), "::1".into()])
        );
        assert_eq!(combine(Lookup::Failed, found("::1")), found("::1"));
        assert_eq!(combine(nx.clone(), Lookup::Failed), nx);
        assert_eq!(combine(nodata.clone(), nodata.clone()), nodata);
        // Ответ только по одному типу без NXDOMAIN — существование не доказано.
        assert_eq!(combine(nodata, Lookup::Failed), Lookup::Failed);
        assert_eq!(combine(Lookup::Failed, Lookup::Failed), Lookup::Failed);
    }

    #[test]
    fn wildcard_hits() {
        let w: HashSet<String> = ["1.2.3.4".to_string()].into();
        assert!(is_wildcard_hit(&["1.2.3.4".into()], &w));
        assert!(!is_wildcard_hit(&["1.2.3.4".into(), "5.6.7.8".into()], &w));
        assert!(!is_wildcard_hit(&[], &w));
        assert_ne!(random_label(), random_label());
        assert!(valid_label(&random_label()));
    }

    #[test]
    fn progress_shape() {
        let p = SubdomainProgress {
            session_id: "s".into(),
            phase: Phase::Retry,
            scanned: 0,
            total: 0,
            found: 0,
            done: false,
            error: Some("crt.sh: таймаут".into()),
            round: Some(1),
            unchecked: None,
            wildcard_ips: None,
            wildcard_hidden: None,
            target: None,
        };
        let v = serde_json::to_value(p).unwrap();
        assert_eq!(v["sessionId"], "s");
        assert_eq!(v["phase"], "retry");
        assert_eq!(v["round"], 1);
        assert_eq!(v["error"], "crt.sh: таймаут");
        assert!(v.get("unchecked").is_none());
        let h = serde_json::to_value(SubdomainHost {
            session_id: "s".into(),
            subdomain: "a.b".into(),
            ips: vec![],
            source: SubdomainSource::Crtsh,
            status: HostStatus::NoAddress,
        })
        .unwrap();
        assert_eq!(h["status"], "noAddress");
    }

    /// Стабильность перебора на настоящем DNS: три прогона подряд без пауз. Публичные
    /// DNS по TCP должны давать одно и то же и ничего не оставлять непроверенным;
    /// системный DNS зависит от сети — для него только печатаем итог (раньше было
    /// 18 → 1 → 0 найденных). Нужен интернет: .
    #[test]
    #[ignore]
    fn bruteforce_is_stable() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let cancelled = AtomicBool::new(false);
            for dns in [DnsChoice::Cloudflare, DnsChoice::Google, DnsChoice::System] {
                let mut runs = Vec::new();
                for i in 0..3 {
                    let found = Mutex::new(Vec::new());
                    let start = std::time::Instant::now();
                    let unchecked = scan_names(
                        candidates("github.com", &[]),
                        MIN_DNS_TIMEOUT,
                        DNS_CONCURRENCY,
                        dns,
                        &cancelled,
                        &|ev| {
                            if let ScanEvent::Checked {
                                name,
                                result: Lookup::Found(_),
                            } = ev
                            {
                                found.lock().unwrap().push(name.to_string());
                            }
                        },
                    )
                    .await
                    .unwrap();
                    let mut f = found.into_inner().unwrap();
                    f.sort();
                    println!(
                        "{dns:?} run {i}: {} found, {} unchecked in {:?}",
                        f.len(),
                        unchecked.len(),
                        start.elapsed()
                    );
                    if dns != DnsChoice::System {
                        assert!(unchecked.is_empty(), "{dns:?} unchecked: {unchecked:?}");
                    }
                    runs.push(f);
                }
                if dns != DnsChoice::System {
                    assert!(runs.windows(2).all(|w| w[0] == w[1]), "{dns:?}: {runs:?}");
                    assert!(runs[0].contains(&"www.github.com".to_string()));
                }
            }
        });
    }

    /// Wildcard-домен: случайные имена разрешаются, детектор должен это увидеть.
    #[test]
    #[ignore]
    fn wildcard_detected_live() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let w = detect_wildcard("github.io", MIN_DNS_TIMEOUT, DnsChoice::Cloudflare)
                .await
                .unwrap();
            println!("github.io wildcard: {w:?}");
            assert!(w.is_some_and(|ips| !ips.is_empty()));
            let none = detect_wildcard("github.com", MIN_DNS_TIMEOUT, DnsChoice::Cloudflare)
                .await
                .unwrap();
            assert!(none.is_none());
        });
    }
}
