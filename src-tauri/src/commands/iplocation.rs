//! IP-локация — новое для Tauri-версии.
//!
//! Геоданные — офлайн-базы DB-IP Lite в формате MMDB (CC BY 4.0, выходят раз в месяц):
//! «Страны» (~4 МБ), «Города» (~57 МБ в архиве, ~120 МБ на диске) и «Провайдеры»
//! (ASN, ~5 МБ). Базы скачиваются только по явному действию пользователя в
//! `<каталог данных>/geoip/`; при поиске адреса никуда не отправляются.
//!
//! Онлайн — только по запросу: RDAP (владелец сети из официальных реестров RIR,
//! сервер выбирается по bootstrap-файлам IANA) и PTR через системный DNS.

use std::collections::HashMap;
use std::io::Write;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use futures_util::{stream, StreamExt};
use maxminddb::{Mmap, Reader};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Runtime, State};
use tokio::sync::Notify;

use crate::error::{AppError, AppResult};

const DBIP_BASE: &str = "https://download.db-ip.com/free";
const IANA_BOOTSTRAP: &str = "https://data.iana.org/rdap";
/// Если bootstrap IANA недоступен: ARIN отвечает за свои сети и перенаправляет на другие RIR.
const RDAP_FALLBACK: &str = "https://rdap.arin.net/registry/";
/// Тишина в потоке загрузки дольше этого — обрыв.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);
const RDAP_TIMEOUT: Duration = Duration::from_secs(12);
const PTR_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_TARGETS: usize = 256;
const MAX_IPS_PER_HOST: usize = 8;

// ── Наборы данных ───────────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Dataset {
    Country,
    City,
    Asn,
}

impl Dataset {
    pub const ALL: [Dataset; 3] = [Dataset::Country, Dataset::City, Dataset::Asn];

    fn slug(self) -> &'static str {
        match self {
            Dataset::Country => "country",
            Dataset::City => "city",
            Dataset::Asn => "asn",
        }
    }

    fn file_name(self) -> String {
        format!("dbip-{}-lite.mmdb", self.slug())
    }
}

// ── Состояние ───────────────────────────────────────────────────────────────

type Db = Arc<Reader<Mmap>>;

pub struct IpLocationState {
    dir: PathBuf,
    base_url: String,
    bootstrap_url: String,
    readers: RwLock<HashMap<Dataset, Db>>,
    download: Mutex<Option<(Dataset, Arc<Notify>)>>,
    bootstrap: tokio::sync::Mutex<Option<Arc<Bootstrap>>>,
}

impl IpLocationState {
    pub fn new(dir: PathBuf) -> Self {
        Self::with_urls(dir, DBIP_BASE, IANA_BOOTSTRAP)
    }

    pub fn with_urls(dir: PathBuf, base_url: &str, bootstrap_url: &str) -> Self {
        Self {
            dir,
            base_url: base_url.trim_end_matches('/').to_string(),
            bootstrap_url: bootstrap_url.trim_end_matches('/').to_string(),
            readers: RwLock::new(HashMap::new()),
            download: Mutex::new(None),
            bootstrap: tokio::sync::Mutex::new(None),
        }
    }

    fn path(&self, d: Dataset) -> PathBuf {
        self.dir.join(d.file_name())
    }

    /// Открытая база (лениво, при первом обращении); `None` — не скачана или повреждена.
    fn reader(&self, d: Dataset) -> Option<Db> {
        if let Some(r) = self.readers.read().ok()?.get(&d) {
            return Some(r.clone());
        }
        let path = self.path(d);
        if !path.is_file() {
            return None;
        }
        let db = Arc::new(open_db(&path).ok()?);
        self.readers.write().ok()?.insert(d, db.clone());
        Some(db)
    }

    /// Снять отображение файла (перед заменой или удалением — на Windows иначе файл занят).
    fn drop_reader(&self, d: Dataset) {
        if let Ok(mut m) = self.readers.write() {
            m.remove(&d);
        }
    }

    fn status_of(&self, d: Dataset) -> DatasetStatus {
        let size = std::fs::metadata(self.path(d)).map(|m| m.len()).ok();
        let build_epoch = size
            .and_then(|_| self.reader(d))
            .map(|r| r.metadata().build_epoch);
        DatasetStatus {
            id: d,
            installed: build_epoch.is_some(),
            size_bytes: size.unwrap_or(0),
            build_epoch,
        }
    }

    pub fn status(&self) -> IpLocationStatus {
        IpLocationStatus {
            datasets: Dataset::ALL.iter().map(|d| self.status_of(*d)).collect(),
            downloading: self
                .download
                .lock()
                .ok()
                .and_then(|g| g.as_ref().map(|(d, _)| *d)),
        }
    }
}

fn open_db(path: &Path) -> Result<Reader<Mmap>, maxminddb::MaxMindDbError> {
    // SAFETY: файл принадлежит приложению и лежит в его каталоге данных. Он меняется
    // только через rename готового файла, а перед этим отображение снимается
    // (`drop_reader`); на Unix rename и так не трогает уже отображённый inode.
    unsafe { Reader::open_mmap(path) }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetStatus {
    pub id: Dataset,
    pub installed: bool,
    pub size_bytes: u64,
    /// Время сборки базы (секунды Unix) из её метаданных.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub build_epoch: Option<u64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IpLocationStatus {
    pub datasets: Vec<DatasetStatus>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub downloading: Option<Dataset>,
}

// ── Классификация адреса ────────────────────────────────────────────────────

/// Назначение адреса: у частных и служебных диапазонов геоданных нет.
pub fn ip_scope(ip: IpAddr) -> &'static str {
    match ip {
        IpAddr::V4(a) => {
            let o = a.octets();
            if a.is_unspecified() {
                "unspecified"
            } else if a.is_loopback() {
                "loopback"
            } else if a.is_private() {
                "private"
            } else if a.is_link_local() {
                "link-local"
            } else if o[0] == 100 && (o[1] & 0xC0) == 64 {
                "cgnat"
            } else if a.is_multicast() {
                "multicast"
            } else if a.is_broadcast() {
                "broadcast"
            } else if matches!(
                (o[0], o[1], o[2]),
                (192, 0, 2) | (198, 51, 100) | (203, 0, 113)
            ) {
                "documentation"
            } else if o[0] == 198 && (o[1] & 0xFE) == 18 {
                "benchmark"
            } else if o[0] == 0 || o[0] >= 240 || (o[0] == 192 && o[1] == 0 && o[2] == 0) {
                "reserved"
            } else {
                "public"
            }
        }
        IpAddr::V6(a) => {
            if let Some(v4) = a.to_ipv4_mapped() {
                return ip_scope(IpAddr::V4(v4));
            }
            let s = a.segments();
            if a.is_unspecified() {
                "unspecified"
            } else if a.is_loopback() {
                "loopback"
            } else if (s[0] & 0xfe00) == 0xfc00 {
                "private"
            } else if (s[0] & 0xffc0) == 0xfe80 {
                "link-local"
            } else if (s[0] & 0xff00) == 0xff00 {
                "multicast"
            } else if s[0] == 0x2001 && s[1] == 0x0db8 {
                "documentation"
            } else if (s[0] & 0xe000) == 0x2000 {
                "public"
            } else {
                "reserved"
            }
        }
    }
}

/// Хост из того, что вставил пользователь: `https://site/path`, `host:443`, `[::1]:80`.
pub fn normalize_target(raw: &str) -> Option<String> {
    let mut s = raw.trim();
    if let Some((_, rest)) = s.split_once("://") {
        s = rest;
    }
    s = s.split(['/', '?', '#']).next().unwrap_or("");
    if let Some((_, host)) = s.rsplit_once('@') {
        s = host;
    }
    if s.parse::<IpAddr>().is_ok() {
        return Some(s.to_string());
    }
    if let Some(rest) = s.strip_prefix('[') {
        return rest
            .split(']')
            .next()
            .map(str::to_string)
            .filter(|h| !h.is_empty());
    }
    // host:port — ровно одно двоеточие.
    if s.matches(':').count() == 1 {
        s = s.split(':').next().unwrap_or("");
    }
    let s = s.trim_end_matches('.');
    if s.is_empty() {
        return None;
    }
    idna::domain_to_ascii(s).ok().filter(|h| !h.is_empty())
}

// ── Поиск по базам ──────────────────────────────────────────────────────────

#[derive(Debug, Default, Deserialize)]
struct DbNames {
    en: Option<String>,
    ru: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct DbNamed {
    #[serde(default)]
    names: DbNames,
    iso_code: Option<String>,
    code: Option<String>,
    is_in_european_union: Option<bool>,
}

#[derive(Debug, Default, Deserialize)]
struct DbLocation {
    latitude: Option<f64>,
    longitude: Option<f64>,
}

#[derive(Debug, Default, Deserialize)]
struct DbRecord {
    #[serde(default)]
    city: DbNamed,
    #[serde(default)]
    continent: DbNamed,
    #[serde(default)]
    country: DbNamed,
    #[serde(default)]
    location: DbLocation,
    #[serde(default)]
    subdivisions: Vec<DbNamed>,
}

#[derive(Debug, Deserialize)]
struct DbAsn {
    autonomous_system_number: Option<u32>,
    autonomous_system_organization: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct LocalName {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ru: Option<String>,
}

impl LocalName {
    fn from(n: DbNames) -> Option<Self> {
        (n.en.is_some() || n.ru.is_some()).then_some(Self { en: n.en, ru: n.ru })
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GeoInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<LocalName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub continent_code: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<LocalName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub city: Option<LocalName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub latitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub longitude: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub in_eu: Option<bool>,
    /// Подсеть, к которой относится запись базы.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// "city" — из базы городов, "country" — только страна.
    pub precision: &'static str,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AsnInfo {
    pub number: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct IpInfo {
    pub ip: String,
    pub version: u8,
    pub scope: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ptr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub geo: Option<GeoInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub asn: Option<AsnInfo>,
}

fn geo_lookup(state: &IpLocationState, ip: IpAddr) -> Option<GeoInfo> {
    let (db, precision) = match state.reader(Dataset::City) {
        Some(db) => (db, "city"),
        None => (state.reader(Dataset::Country)?, "country"),
    };
    let found = db.lookup(ip).ok()?;
    let rec: DbRecord = found.decode().ok()??;
    let network = found.network().ok().map(|n| n.to_string());
    let region = rec
        .subdivisions
        .into_iter()
        .next()
        .and_then(|s| LocalName::from(s.names));
    Some(GeoInfo {
        country_code: rec.country.iso_code,
        country: LocalName::from(rec.country.names),
        continent_code: rec.continent.code,
        region,
        city: LocalName::from(rec.city.names),
        latitude: rec.location.latitude,
        longitude: rec.location.longitude,
        in_eu: rec.country.is_in_european_union,
        network,
        precision,
    })
}

fn asn_lookup(state: &IpLocationState, ip: IpAddr) -> Option<AsnInfo> {
    let db = state.reader(Dataset::Asn)?;
    let found = db.lookup(ip).ok()?;
    let rec: DbAsn = found.decode().ok()??;
    Some(AsnInfo {
        number: rec.autonomous_system_number?,
        organization: rec.autonomous_system_organization,
        network: found.network().ok().map(|n| n.to_string()),
    })
}

/// Офлайн-часть: назначение адреса, гео и ASN (PTR добавляет вызывающий).
pub fn describe_ip(state: &IpLocationState, ip: IpAddr) -> IpInfo {
    let scope = ip_scope(ip);
    let public = scope == "public";
    IpInfo {
        ip: ip.to_string(),
        version: if ip.is_ipv4() { 4 } else { 6 },
        scope,
        ptr: None,
        geo: public.then(|| geo_lookup(state, ip)).flatten(),
        asn: public.then(|| asn_lookup(state, ip)).flatten(),
    }
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupQuery {
    pub targets: Vec<String>,
    /// Обратная DNS-запись (PTR) для каждого адреса; по умолчанию — да.
    #[serde(default = "yes")]
    pub ptr: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LookupItem {
    pub input: String,
    /// Имя хоста, если вводили домен (адреса — из DNS).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub host: Option<String>,
    pub ips: Vec<IpInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

async fn lookup_one(
    state: &IpLocationState,
    resolver: Option<&hickory_resolver::TokioResolver>,
    input: String,
    ptr: bool,
) -> LookupItem {
    let Some(target) = normalize_target(&input) else {
        return LookupItem {
            input,
            host: None,
            ips: vec![],
            error: Some("Некорректный адрес или домен".into()),
        };
    };
    let (host, ips) = match target.parse::<IpAddr>() {
        Ok(ip) => (None, vec![ip]),
        Err(_) => {
            let Some(r) = resolver else {
                return LookupItem {
                    input,
                    host: Some(target),
                    ips: vec![],
                    error: Some("DNS недоступен".into()),
                };
            };
            match r.lookup_ip(target.as_str()).await {
                Ok(found) => {
                    let mut ips: Vec<IpAddr> = Vec::new();
                    for ip in found.iter() {
                        if !ips.contains(&ip) && ips.len() < MAX_IPS_PER_HOST {
                            ips.push(ip);
                        }
                    }
                    (Some(target), ips)
                }
                Err(e) => {
                    return LookupItem {
                        input,
                        host: Some(target),
                        ips: vec![],
                        error: Some(format!("Не удалось разрешить имя: {e}")),
                    }
                }
            }
        }
    };
    let mut out = Vec::with_capacity(ips.len());
    for ip in ips {
        let mut info = describe_ip(state, ip);
        if ptr {
            if let Some(r) = resolver {
                if let Ok(Ok(names)) = tokio::time::timeout(PTR_TIMEOUT, r.reverse_lookup(ip)).await
                {
                    info.ptr = names.iter().next().map(|n| crate::net::dns_name(&n.0));
                }
            }
        }
        out.push(info);
    }
    let error = out.is_empty().then(|| "Адресов не найдено".to_string());
    LookupItem {
        input,
        host,
        ips: out,
        error,
    }
}

pub async fn lookup(state: &IpLocationState, q: LookupQuery) -> AppResult<Vec<LookupItem>> {
    let targets: Vec<String> = q
        .targets
        .into_iter()
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .take(MAX_TARGETS)
        .collect();
    if targets.is_empty() {
        return Err(AppError::new(
            "E_INVALID_INPUT",
            "Введите IP-адрес или домен",
        ));
    }
    let resolver = crate::net::system_resolver(Duration::from_secs(3), 2).ok();
    let ptr = q.ptr;
    let items = stream::iter(targets)
        .map(|t| lookup_one(state, resolver.as_ref(), t, ptr))
        .buffered(16)
        .collect()
        .await;
    Ok(items)
}

// ── Загрузка баз ────────────────────────────────────────────────────────────

/// (год, месяц) по времени Unix — алгоритм civil_from_days (Howard Hinnant).
pub fn year_month(unix_secs: u64) -> (i64, u32) {
    let z = (unix_secs / 86_400) as i64 + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let y = yoe + era * 400 + i64::from(m <= 2);
    (y, m)
}

/// Выпуски, которые пробуем: текущий месяц (в первые дни может ещё не выйти) и прошлый.
pub fn candidate_releases(unix_secs: u64) -> [String; 2] {
    let (y, m) = year_month(unix_secs);
    let (py, pm) = if m == 1 { (y - 1, 12) } else { (y, m - 1) };
    [format!("{y:04}-{m:02}"), format!("{py:04}-{pm:02}")]
}

/// Удаляет недокачанный файл, если загрузка не дошла до конца.
struct PartGuard(Option<PathBuf>);

impl Drop for PartGuard {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cancelled() -> AppError {
    AppError::new("E_CANCELLED", "Загрузка отменена")
}

/// Скачать набор, распаковать на лету, проверить и атомарно заменить старый файл.
pub async fn download_dataset(
    state: &IpLocationState,
    d: Dataset,
    cancel: Arc<Notify>,
    progress: impl Fn(u64, Option<u64>),
) -> AppResult<()> {
    let client = crate::net::http_client();
    let mut response = None;
    for release in candidate_releases(now_secs()) {
        let url = format!(
            "{}/dbip-{}-lite-{release}.mmdb.gz",
            state.base_url,
            d.slug()
        );
        let send = tokio::time::timeout(CONNECT_TIMEOUT, client.get(&url).send());
        let r = tokio::select! {
            _ = cancel.notified() => return Err(cancelled()),
            r = send => r,
        }
        .map_err(|_| AppError::new("E_TIMEOUT", "Сервер DB-IP не отвечает"))?
        .map_err(|e| AppError::new("E_NETWORK", format!("Не удалось подключиться к DB-IP: {e}")))?;
        if r.status() == reqwest::StatusCode::NOT_FOUND {
            continue;
        }
        if !r.status().is_success() {
            return Err(AppError::new(
                "E_HTTP",
                format!("DB-IP ответил {}", r.status()),
            ));
        }
        response = Some(r);
        break;
    }
    let response = response
        .ok_or_else(|| AppError::new("E_NOT_FOUND", "Свежий выпуск базы DB-IP не найден"))?;

    std::fs::create_dir_all(&state.dir)?;
    let final_path = state.path(d);
    let part = state.dir.join(format!("{}.part", d.file_name()));
    let mut guard = PartGuard(Some(part.clone()));
    let total = response.content_length();
    let file = std::fs::File::create(&part)?;
    let mut gz = flate2::write::GzDecoder::new(std::io::BufWriter::new(file));
    let mut body = response.bytes_stream();
    let mut received = 0u64;
    let mut last_emit = Instant::now();
    progress(0, total);
    loop {
        let next = tokio::select! {
            _ = cancel.notified() => return Err(cancelled()),
            n = tokio::time::timeout(READ_TIMEOUT, body.next()) => n,
        };
        let chunk = match next {
            Err(_) => {
                return Err(AppError::new(
                    "E_TIMEOUT",
                    "Загрузка прервалась: нет данных 30 с",
                ))
            }
            Ok(None) => break,
            Ok(Some(Err(e))) => {
                return Err(AppError::new(
                    "E_NETWORK",
                    format!("Загрузка прервалась: {e}"),
                ))
            }
            Ok(Some(Ok(c))) => c,
        };
        gz.write_all(&chunk)
            .map_err(|e| AppError::new("E_ARCHIVE", format!("Архив повреждён: {e}")))?;
        received += chunk.len() as u64;
        if last_emit.elapsed() >= Duration::from_millis(150) {
            progress(received, total);
            last_emit = Instant::now();
        }
    }
    gz.finish()
        .map_err(|e| AppError::new("E_ARCHIVE", format!("Архив повреждён: {e}")))?
        .flush()?;
    progress(received, total);

    // Проверка: файл открывается как MMDB и в нём ищутся адреса.
    {
        let db = open_db(&part)
            .map_err(|e| AppError::new("E_ARCHIVE", format!("Файл базы повреждён: {e}")))?;
        if db.metadata().node_count == 0 {
            return Err(AppError::new("E_ARCHIVE", "Файл базы пуст"));
        }
    }

    state.drop_reader(d);
    let mut last = None;
    for _ in 0..10 {
        match std::fs::rename(&part, &final_path) {
            Ok(()) => {
                last = None;
                break;
            }
            Err(e) => {
                // Параллельный поиск ещё держит отображение — подождать и повторить.
                last = Some(e);
                state.drop_reader(d);
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
    if let Some(e) = last {
        return Err(e.into());
    }
    guard.0 = None;
    Ok(())
}

// ── RDAP ────────────────────────────────────────────────────────────────────

#[derive(Debug, Default)]
pub struct Bootstrap {
    v4: Vec<(u32, u8, String)>,
    v6: Vec<(u128, u8, String)>,
}

fn parse_cidr(s: &str) -> Option<(IpAddr, u8)> {
    let (ip, len) = s.split_once('/')?;
    Some((ip.parse().ok()?, len.parse().ok()?))
}

/// Разбор bootstrap-файла IANA (RFC 9224): `services: [[[cidr…], [url…]], …]`.
pub fn parse_bootstrap(json: &Value, into: &mut Bootstrap) {
    let Some(services) = json.get("services").and_then(Value::as_array) else {
        return;
    };
    for svc in services {
        let (Some(cidrs), Some(urls)) = (
            svc.get(0).and_then(Value::as_array),
            svc.get(1).and_then(Value::as_array),
        ) else {
            continue;
        };
        let urls: Vec<&str> = urls.iter().filter_map(Value::as_str).collect();
        let Some(url) = urls
            .iter()
            .find(|u| u.starts_with("https://"))
            .or(urls.first())
        else {
            continue;
        };
        let url = if url.ends_with('/') {
            url.to_string()
        } else {
            format!("{url}/")
        };
        for c in cidrs.iter().filter_map(Value::as_str) {
            match parse_cidr(c) {
                Some((IpAddr::V4(a), len)) if len <= 32 => {
                    into.v4.push((u32::from(a), len, url.clone()))
                }
                Some((IpAddr::V6(a), len)) if len <= 128 => {
                    into.v6.push((u128::from(a), len, url.clone()))
                }
                _ => {}
            }
        }
    }
}

impl Bootstrap {
    /// Базовый URL RDAP-сервера для адреса — по самому длинному совпавшему префиксу.
    pub fn server_for(&self, ip: IpAddr) -> Option<&str> {
        match ip {
            IpAddr::V4(a) => {
                let x = u32::from(a);
                self.v4
                    .iter()
                    .filter(|(net, len, _)| *len == 0 || (x ^ net) >> (32 - u32::from(*len)) == 0)
                    .max_by_key(|(_, len, _)| *len)
                    .map(|(_, _, u)| u.as_str())
            }
            IpAddr::V6(a) => {
                let x = u128::from(a);
                self.v6
                    .iter()
                    .filter(|(net, len, _)| *len == 0 || (x ^ net) >> (128 - u32::from(*len)) == 0)
                    .max_by_key(|(_, len, _)| *len)
                    .map(|(_, _, u)| u.as_str())
            }
        }
    }
}

async fn fetch_json(url: &str) -> AppResult<Value> {
    let r = crate::net::http_client()
        .get(url)
        .header("Accept", "application/rdap+json, application/json")
        .timeout(RDAP_TIMEOUT)
        .send()
        .await
        .map_err(|e| {
            if e.is_timeout() {
                AppError::new("E_TIMEOUT", "Сервер RDAP не ответил вовремя")
            } else {
                AppError::new("E_NETWORK", format!("Не удалось связаться с RDAP: {e}"))
            }
        })?;
    match r.status().as_u16() {
        200..=299 => {}
        404 => {
            return Err(AppError::new(
                "E_NOT_FOUND",
                "В реестре нет данных об этом адресе",
            ))
        }
        429 => {
            return Err(AppError::new(
                "E_RATE_LIMIT",
                "Реестр ограничил частоту запросов — повторите позже",
            ))
        }
        s => return Err(AppError::new("E_HTTP", format!("RDAP ответил {s}"))),
    }
    let bytes = r
        .bytes()
        .await
        .map_err(|e| AppError::new("E_NETWORK", e.to_string()))?;
    Ok(serde_json::from_slice(&bytes)?)
}

#[derive(Debug, Default, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct RdapInfo {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registry: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub handle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub country: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub range: Option<String>,
    pub cidrs: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub organization: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub address: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub abuse_email: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub registered: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub updated: Option<String>,
    pub remarks: Vec<String>,
    pub source: String,
}

fn str_of(v: &Value, key: &str) -> Option<String> {
    v.get(key)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

/// Поле vCard (jCard, RFC 7095): `["fn", {}, "text", "Google LLC"]`.
fn vcard_field<'a>(entity: &'a Value, name: &str) -> Option<&'a Value> {
    entity
        .get("vcardArray")?
        .get(1)?
        .as_array()?
        .iter()
        .find(|f| f.get(0).and_then(Value::as_str) == Some(name))
}

fn vcard_text(entity: &Value, name: &str) -> Option<String> {
    vcard_field(entity, name)?
        .get(3)?
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
}

fn vcard_address(entity: &Value) -> Option<String> {
    let f = vcard_field(entity, "adr")?;
    if let Some(label) = f
        .get(1)
        .and_then(|p| p.get("label"))
        .and_then(Value::as_str)
    {
        return Some(label.split_whitespace().collect::<Vec<_>>().join(" "));
    }
    let parts: Vec<String> = f
        .get(3)?
        .as_array()?
        .iter()
        .filter_map(|p| p.as_str())
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(str::to_string)
        .collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// Все сущности (включая вложенные — APNIC и RIPE кладут abuse внутрь registrant).
fn walk_entities<'a>(v: &'a Value, out: &mut Vec<&'a Value>) {
    if let Some(list) = v.get("entities").and_then(Value::as_array) {
        for e in list {
            out.push(e);
            walk_entities(e, out);
        }
    }
}

fn has_role(e: &Value, role: &str) -> bool {
    e.get("roles")
        .and_then(Value::as_array)
        .is_some_and(|r| r.iter().any(|x| x.as_str() == Some(role)))
}

fn registry_name(source: &str) -> Option<String> {
    let host = source
        .split("://")
        .nth(1)?
        .split('/')
        .next()?
        .to_ascii_lowercase();
    let known = [
        ("arin", "ARIN"),
        ("ripe", "RIPE NCC"),
        ("apnic", "APNIC"),
        ("lacnic", "LACNIC"),
        ("afrinic", "AFRINIC"),
    ];
    known
        .iter()
        .find(|(k, _)| host.contains(k))
        .map(|(_, n)| n.to_string())
        .or(Some(host))
}

pub fn parse_rdap(json: &Value, source: &str) -> RdapInfo {
    let mut entities = Vec::new();
    walk_entities(json, &mut entities);
    let registrant = entities
        .iter()
        .find(|e| has_role(e, "registrant"))
        .or_else(|| entities.iter().find(|e| has_role(e, "administrative")))
        .copied();
    let abuse = entities
        .iter()
        .find(|e| has_role(e, "abuse"))
        .and_then(|e| vcard_text(e, "email"));
    let event = |action: &str| {
        json.get("events")?
            .as_array()?
            .iter()
            .find(|e| e.get("eventAction").and_then(Value::as_str) == Some(action))
            .and_then(|e| str_of(e, "eventDate"))
    };
    let cidrs = json
        .get("cidr0_cidrs")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|c| {
                    let prefix = str_of(c, "v4prefix").or_else(|| str_of(c, "v6prefix"))?;
                    let len = c.get("length")?.as_u64()?;
                    Some(format!("{prefix}/{len}"))
                })
                .collect()
        })
        .unwrap_or_default();
    let range = match (str_of(json, "startAddress"), str_of(json, "endAddress")) {
        (Some(a), Some(b)) => Some(format!("{a} – {b}")),
        _ => None,
    };
    let remarks = json
        .get("remarks")
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(|r| r.get("description").and_then(Value::as_array))
                .flatten()
                .filter_map(Value::as_str)
                .map(str::trim)
                // Пустые строки и разделители вида «-------» в RDAP-примечаниях.
                .filter(|s| !s.chars().all(|c| matches!(c, '-' | '=' | '*' | '_' | ' ')))
                .take(6)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    RdapInfo {
        registry: registry_name(source),
        handle: str_of(json, "handle"),
        name: str_of(json, "name"),
        kind: str_of(json, "type"),
        country: str_of(json, "country"),
        range,
        cidrs,
        organization: registrant.and_then(|e| vcard_text(e, "fn")),
        address: registrant.and_then(vcard_address),
        abuse_email: abuse,
        registered: event("registration"),
        updated: event("last changed"),
        remarks,
        source: source.to_string(),
    }
}

async fn bootstrap(state: &IpLocationState) -> Option<Arc<Bootstrap>> {
    let mut guard = state.bootstrap.lock().await;
    if let Some(b) = guard.as_ref() {
        return Some(b.clone());
    }
    let mut b = Bootstrap::default();
    for family in ["ipv4", "ipv6"] {
        if let Ok(json) = fetch_json(&format!("{}/{family}.json", state.bootstrap_url)).await {
            parse_bootstrap(&json, &mut b);
        }
    }
    if b.v4.is_empty() && b.v6.is_empty() {
        return None; // не кешируем неудачу — в следующий раз попробуем снова
    }
    let b = Arc::new(b);
    *guard = Some(b.clone());
    Some(b)
}

pub async fn rdap(state: &IpLocationState, ip: IpAddr) -> AppResult<RdapInfo> {
    if ip_scope(ip) != "public" {
        return Err(AppError::new(
            "E_NOT_PUBLIC",
            "Это не публичный адрес — в реестрах его нет",
        ));
    }
    let base = match bootstrap(state).await {
        Some(b) => b.server_for(ip).unwrap_or(RDAP_FALLBACK).to_string(),
        None => RDAP_FALLBACK.to_string(),
    };
    let url = format!("{base}ip/{ip}");
    let json = fetch_json(&url).await?;
    Ok(parse_rdap(&json, &url))
}

// ── Команды ─────────────────────────────────────────────────────────────────

#[derive(Debug, Deserialize)]
pub struct DatasetQuery {
    pub dataset: Dataset,
}

#[derive(Debug, Deserialize)]
pub struct IpQuery {
    pub ip: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DownloadProgress {
    pub dataset: Dataset,
    pub received: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub total: Option<u64>,
}

#[tauri::command]
pub fn iplocation_status(state: State<'_, IpLocationState>) -> IpLocationStatus {
    state.status()
}

#[tauri::command]
pub async fn iplocation_lookup(
    state: State<'_, IpLocationState>,
    query: LookupQuery,
) -> AppResult<Vec<LookupItem>> {
    lookup(&state, query).await
}

#[tauri::command]
pub async fn iplocation_download<R: Runtime>(
    app: AppHandle<R>,
    state: State<'_, IpLocationState>,
    query: DatasetQuery,
) -> AppResult<DatasetStatus> {
    let d = query.dataset;
    let cancel = {
        let mut g = state
            .download
            .lock()
            .map_err(|_| AppError::internal("lock"))?;
        if g.is_some() {
            return Err(AppError::new("E_BUSY", "Уже идёт загрузка другой базы"));
        }
        let n = Arc::new(Notify::new());
        *g = Some((d, n.clone()));
        n
    };
    let result = download_dataset(&state, d, cancel, |received, total| {
        let _ = app.emit(
            "iplocation:progress",
            DownloadProgress {
                dataset: d,
                received,
                total,
            },
        );
    })
    .await;
    if let Ok(mut g) = state.download.lock() {
        *g = None;
    }
    result?;
    Ok(state.status_of(d))
}

#[tauri::command]
pub fn iplocation_cancel_download(state: State<'_, IpLocationState>) -> bool {
    match state
        .download
        .lock()
        .ok()
        .and_then(|g| g.as_ref().map(|(_, n)| n.clone()))
    {
        Some(n) => {
            n.notify_one();
            true
        }
        None => false,
    }
}

#[tauri::command]
pub fn iplocation_delete(
    state: State<'_, IpLocationState>,
    query: DatasetQuery,
) -> AppResult<DatasetStatus> {
    let d = query.dataset;
    if state
        .download
        .lock()
        .ok()
        .is_some_and(|g| g.as_ref().is_some_and(|(x, _)| *x == d))
    {
        return Err(AppError::new("E_BUSY", "База сейчас скачивается"));
    }
    state.drop_reader(d);
    match std::fs::remove_file(state.path(d)) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e.into()),
    }
    Ok(state.status_of(d))
}

#[tauri::command]
pub async fn iplocation_rdap(
    state: State<'_, IpLocationState>,
    query: IpQuery,
) -> AppResult<RdapInfo> {
    let ip: IpAddr = query
        .ip
        .trim()
        .parse()
        .map_err(|_| AppError::new("E_INVALID_IP", "Некорректный IP-адрес"))?;
    rdap(&state, ip).await
}

#[derive(Debug, Deserialize)]
pub struct MapQuery {
    pub lat: f64,
    pub lon: f64,
}

/// Ссылка на OpenStreetMap строится здесь, а не во фронте: наружу открывается
/// только этот адрес, произвольный URL передать нельзя.
pub fn osm_url(lat: f64, lon: f64) -> Option<String> {
    if !(-90.0..=90.0).contains(&lat) || !(-180.0..=180.0).contains(&lon) {
        return None;
    }
    Some(format!(
        "https://www.openstreetmap.org/?mlat={lat:.5}&mlon={lon:.5}#map=10/{lat:.5}/{lon:.5}"
    ))
}

/// Открыть точку на OpenStreetMap в системном браузере.
#[tauri::command]
pub fn iplocation_open_map<R: Runtime>(app: AppHandle<R>, query: MapQuery) -> AppResult<()> {
    use tauri_plugin_opener::OpenerExt;
    let url = osm_url(query.lat, query.lon)
        .ok_or_else(|| AppError::new("E_INVALID_INPUT", "Некорректные координаты"))?;
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(crate::commands::updater::opener_error)
}

// ── Тесты ───────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod test_mmdb {
    //! Минимальный писатель MMDB (спецификация 2.0) для офлайн-тестов: дерево из
    //! одного узла — адреса 0.0.0.0/1 ведут к записи, 128.0.0.0/1 — «нет данных».

    fn ctrl(t: u8, size: usize, out: &mut Vec<u8>) {
        // Размер < 29 — прямо в управляющем байте; 29..284 — маркер 29 и ещё один байт.
        assert!(size < 285);
        let (low, extra) = if size < 29 {
            (size as u8, None)
        } else {
            (29, Some((size - 29) as u8))
        };
        if t <= 7 {
            out.push((t << 5) | low);
        } else {
            out.push(low);
            out.push(t - 7);
        }
        out.extend(extra);
    }

    pub fn s(v: &str) -> Vec<u8> {
        let mut o = Vec::new();
        ctrl(2, v.len(), &mut o);
        o.extend_from_slice(v.as_bytes());
        o
    }

    fn uint(t: u8, v: u64) -> Vec<u8> {
        let bytes: Vec<u8> = v
            .to_be_bytes()
            .into_iter()
            .skip_while(|b| *b == 0)
            .collect();
        let mut o = Vec::new();
        ctrl(t, bytes.len(), &mut o);
        o.extend(bytes);
        o
    }

    pub fn u16v(v: u16) -> Vec<u8> {
        uint(5, v.into())
    }

    pub fn u32v(v: u32) -> Vec<u8> {
        uint(6, v.into())
    }

    pub fn u64v(v: u64) -> Vec<u8> {
        uint(9, v)
    }

    pub fn f64v(v: f64) -> Vec<u8> {
        let mut o = Vec::new();
        ctrl(3, 8, &mut o);
        o.extend_from_slice(&v.to_be_bytes());
        o
    }

    pub fn boolean(v: bool) -> Vec<u8> {
        let mut o = Vec::new();
        ctrl(14, v as usize, &mut o);
        o
    }

    pub fn map(pairs: &[(&str, Vec<u8>)]) -> Vec<u8> {
        let mut o = Vec::new();
        ctrl(7, pairs.len(), &mut o);
        for (k, v) in pairs {
            o.extend(s(k));
            o.extend_from_slice(v);
        }
        o
    }

    pub fn arr(items: &[Vec<u8>]) -> Vec<u8> {
        let mut o = Vec::new();
        ctrl(11, items.len(), &mut o);
        for i in items {
            o.extend_from_slice(i);
        }
        o
    }

    /// База, в которой у адресов 0.0.0.0–127.255.255.255 одна запись `record`.
    pub fn build(record: Vec<u8>, db_type: &str) -> Vec<u8> {
        let node_count: u32 = 1;
        let mut out = Vec::new();
        let left = node_count + 16; // указатель на смещение 0 в разделе данных
        let right = node_count; // «нет данных»
        out.extend_from_slice(&left.to_be_bytes()[1..]);
        out.extend_from_slice(&right.to_be_bytes()[1..]);
        out.extend_from_slice(&[0u8; 16]);
        out.extend(record);
        out.extend_from_slice(b"\xab\xcd\xefMaxMind.com");
        out.extend(map(&[
            ("binary_format_major_version", u16v(2)),
            ("binary_format_minor_version", u16v(0)),
            ("build_epoch", u64v(1_764_547_200)),
            ("database_type", s(db_type)),
            ("description", map(&[("en", s("test"))])),
            ("ip_version", u16v(4)),
            ("languages", arr(&[s("en"), s("ru")])),
            ("node_count", u32v(node_count)),
            ("record_size", u16v(24)),
        ]));
        out
    }

    pub fn city_record() -> Vec<u8> {
        map(&[
            (
                "city",
                map(&[("names", map(&[("en", s("Tashkent")), ("ru", s("Ташкент"))]))]),
            ),
            ("continent", map(&[("code", s("AS"))])),
            (
                "country",
                map(&[
                    ("iso_code", s("UZ")),
                    ("is_in_european_union", boolean(false)),
                    (
                        "names",
                        map(&[("en", s("Uzbekistan")), ("ru", s("Узбекистан"))]),
                    ),
                ]),
            ),
            (
                "location",
                map(&[("latitude", f64v(41.2995)), ("longitude", f64v(69.2401))]),
            ),
            (
                "subdivisions",
                arr(&[map(&[(
                    "names",
                    map(&[("en", s("Toshkent")), ("ru", s("Ташкент"))]),
                )])]),
            ),
        ])
    }

    pub fn asn_record() -> Vec<u8> {
        map(&[
            ("autonomous_system_number", u32v(8193)),
            ("autonomous_system_organization", s("Uzbektelekom")),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::test_mmdb::*;
    use super::*;
    use crate::ipc_tests::test_dir;

    #[test]
    fn scopes() {
        let sc = |s: &str| ip_scope(s.parse().unwrap());
        assert_eq!(sc("8.8.8.8"), "public");
        assert_eq!(sc("192.168.1.10"), "private");
        assert_eq!(sc("10.0.0.1"), "private");
        assert_eq!(sc("127.0.0.1"), "loopback");
        assert_eq!(sc("169.254.1.1"), "link-local");
        assert_eq!(sc("100.64.0.1"), "cgnat");
        assert_eq!(sc("100.128.0.1"), "public");
        assert_eq!(sc("224.0.0.251"), "multicast");
        assert_eq!(sc("203.0.113.5"), "documentation");
        assert_eq!(sc("198.18.0.1"), "benchmark");
        assert_eq!(sc("240.0.0.1"), "reserved");
        assert_eq!(sc("2a00:1450:4001::1"), "public");
        assert_eq!(sc("fd00::1"), "private");
        assert_eq!(sc("fe80::1"), "link-local");
        assert_eq!(sc("::1"), "loopback");
        assert_eq!(sc("2001:db8::1"), "documentation");
        assert_eq!(sc("::ffff:192.168.0.1"), "private");
    }

    #[test]
    fn targets() {
        let n = |s: &str| normalize_target(s);
        assert_eq!(n(" 8.8.8.8 ").as_deref(), Some("8.8.8.8"));
        assert_eq!(
            n("https://user@Example.com:8443/a?b").as_deref(),
            Some("example.com")
        );
        assert_eq!(n("example.com:443").as_deref(), Some("example.com"));
        assert_eq!(n("[2001:db8::1]:80").as_deref(), Some("2001:db8::1"));
        assert_eq!(n("2001:db8::1").as_deref(), Some("2001:db8::1"));
        assert_eq!(n("пример.рф").as_deref(), Some("xn--e1afmkfd.xn--p1ai"));
        assert_eq!(n("  "), None);
    }

    #[test]
    fn months() {
        // 2026-12-06 и 2026-01-15
        assert_eq!(year_month(1_796_515_200), (2026, 12));
        assert_eq!(
            candidate_releases(1_796_515_200),
            ["2026-12".to_string(), "2026-11".to_string()]
        );
        assert_eq!(
            candidate_releases(1_768_435_200),
            ["2026-01".to_string(), "2025-12".to_string()]
        );
        assert_eq!(year_month(0), (1970, 1));
        assert_eq!(year_month(951_782_400), (2000, 2)); // 29.02.2000
    }

    #[test]
    fn osm_links() {
        assert_eq!(
            osm_url(41.2995, 69.2401).as_deref(),
            Some("https://www.openstreetmap.org/?mlat=41.29950&mlon=69.24010#map=10/41.29950/69.24010")
        );
        assert_eq!(osm_url(91.0, 0.0), None);
        assert_eq!(osm_url(0.0, f64::NAN), None);
    }

    #[test]
    fn bootstrap_longest_prefix() {
        let json: Value = serde_json::from_str(
            r#"{"services":[
                [["41.0.0.0/8"],["http://rdap.afrinic.net/rdap/","https://rdap.afrinic.net/rdap/"]],
                [["8.0.0.0/8"],["https://rdap.arin.net/registry"]],
                [["8.8.0.0/16"],["https://rdap.example/"]],
                [["2a00::/12"],["https://rdap.db.ripe.net/"]]
            ]}"#,
        )
        .unwrap();
        let mut b = Bootstrap::default();
        parse_bootstrap(&json, &mut b);
        let srv = |s: &str| b.server_for(s.parse().unwrap()).map(str::to_string);
        assert_eq!(srv("8.8.8.8").as_deref(), Some("https://rdap.example/"));
        assert_eq!(
            srv("8.1.1.1").as_deref(),
            Some("https://rdap.arin.net/registry/")
        );
        assert_eq!(
            srv("41.1.1.1").as_deref(),
            Some("https://rdap.afrinic.net/rdap/")
        );
        assert_eq!(
            srv("2a00:1450::1").as_deref(),
            Some("https://rdap.db.ripe.net/")
        );
        assert_eq!(srv("1.1.1.1"), None);
    }

    #[test]
    fn rdap_parsing() {
        let json: Value = serde_json::from_str(
            r#"{
              "handle": "1.1.1.0 - 1.1.1.255", "name": "APNIC-LABS", "type": "ASSIGNED PORTABLE",
              "country": "AU", "startAddress": "1.1.1.0", "endAddress": "1.1.1.255",
              "cidr0_cidrs": [{"v4prefix": "1.1.1.0", "length": 24}],
              "events": [{"eventAction": "registration", "eventDate": "2011-08-10T23:12:35Z"},
                         {"eventAction": "last changed", "eventDate": "2023-04-26T22:57:58Z"}],
              "remarks": [{"description": ["APNIC and Cloudflare DNS Resolver project", ""]}],
              "entities": [{
                "roles": ["registrant"],
                "vcardArray": ["vcard", [["version", {}, "text", "4.0"], ["fn", {}, "text", "APNIC Research and Development"],
                  ["adr", {"label": "6 Cordelia St\nSouth Brisbane"}, "text", ["", "", "", "", "", "", ""]]]],
                "entities": [{"roles": ["abuse"], "vcardArray": ["vcard", [["email", {}, "text", "helpdesk@apnic.net"]]]}]
              }]
            }"#,
        )
        .unwrap();
        let r = parse_rdap(&json, "https://rdap.apnic.net/ip/1.1.1.1");
        assert_eq!(r.registry.as_deref(), Some("APNIC"));
        assert_eq!(r.name.as_deref(), Some("APNIC-LABS"));
        assert_eq!(r.country.as_deref(), Some("AU"));
        assert_eq!(r.cidrs, vec!["1.1.1.0/24".to_string()]);
        assert_eq!(r.range.as_deref(), Some("1.1.1.0 – 1.1.1.255"));
        assert_eq!(
            r.organization.as_deref(),
            Some("APNIC Research and Development")
        );
        assert_eq!(r.address.as_deref(), Some("6 Cordelia St South Brisbane"));
        assert_eq!(r.abuse_email.as_deref(), Some("helpdesk@apnic.net"));
        assert_eq!(r.registered.as_deref(), Some("2011-08-10T23:12:35Z"));
        assert_eq!(r.updated.as_deref(), Some("2023-04-26T22:57:58Z"));
        assert_eq!(
            r.remarks,
            vec!["APNIC and Cloudflare DNS Resolver project".to_string()]
        );
    }

    #[test]
    fn offline_lookup_from_mmdb() {
        let dir = test_dir("geoip-lookup");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join(Dataset::City.file_name()),
            build(city_record(), "DBIP-City-Lite"),
        )
        .unwrap();
        std::fs::write(
            dir.join(Dataset::Asn.file_name()),
            build(asn_record(), "DBIP-ASN-Lite"),
        )
        .unwrap();
        let state = IpLocationState::new(dir.clone());

        let info = describe_ip(&state, "84.54.70.1".parse().unwrap());
        assert_eq!(info.scope, "public");
        let geo = info.geo.expect("geo");
        assert_eq!(geo.country_code.as_deref(), Some("UZ"));
        assert_eq!(geo.country.unwrap().ru.as_deref(), Some("Узбекистан"));
        assert_eq!(geo.city.unwrap().en.as_deref(), Some("Tashkent"));
        assert_eq!(geo.region.unwrap().en.as_deref(), Some("Toshkent"));
        assert_eq!(geo.continent_code.as_deref(), Some("AS"));
        assert_eq!(geo.in_eu, Some(false));
        assert!((geo.latitude.unwrap() - 41.2995).abs() < 1e-9);
        assert_eq!(geo.network.as_deref(), Some("0.0.0.0/1"));
        assert_eq!(geo.precision, "city");
        let asn = info.asn.expect("asn");
        assert_eq!(asn.number, 8193);
        assert_eq!(asn.organization.as_deref(), Some("Uzbektelekom"));

        // Вторая половина адресного пространства — записи нет.
        assert!(describe_ip(&state, "200.1.1.1".parse().unwrap())
            .geo
            .is_none());
        // Частный адрес в базу не ходит.
        let private = describe_ip(&state, "192.168.0.1".parse().unwrap());
        assert_eq!(private.scope, "private");
        assert!(private.geo.is_none() && private.asn.is_none());

        let st = state.status();
        let city = st.datasets.iter().find(|d| d.id == Dataset::City).unwrap();
        assert!(city.installed);
        assert_eq!(city.build_epoch, Some(1_764_547_200));
        assert!(
            !st.datasets
                .iter()
                .find(|d| d.id == Dataset::Country)
                .unwrap()
                .installed
        );
    }

    #[test]
    fn country_db_is_fallback_when_no_city_db() {
        let dir = test_dir("geoip-country");
        std::fs::create_dir_all(&dir).unwrap();
        let rec = map(&[("country", map(&[("iso_code", s("DE"))]))]);
        std::fs::write(
            dir.join(Dataset::Country.file_name()),
            build(rec, "DBIP-Country-Lite"),
        )
        .unwrap();
        let state = IpLocationState::new(dir);
        let geo = describe_ip(&state, "5.1.1.1".parse().unwrap()).geo.unwrap();
        assert_eq!(geo.country_code.as_deref(), Some("DE"));
        assert_eq!(geo.precision, "country");
        assert!(geo.city.is_none());
    }

    /// HTTP-сервер: текущий выпуск — 404, прошлый — gzip с базой.
    async fn dbip_server(gz: Vec<u8>, current: String) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let gz = gz.clone();
                let current = current.clone();
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 4096];
                    let n = sock.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                    if path.contains(&current) || !path.ends_with(".mmdb.gz") {
                        let _ = sock
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                            .await;
                    } else {
                        let head = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nContent-Type: application/gzip\r\nConnection: close\r\n\r\n",
                            gz.len()
                        );
                        let _ = sock.write_all(head.as_bytes()).await;
                        let _ = sock.write_all(&gz).await;
                    }
                });
            }
        });
        format!("http://127.0.0.1:{port}/free")
    }

    #[tokio::test]
    async fn download_falls_back_to_previous_release_and_installs() {
        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        enc.write_all(&build(asn_record(), "DBIP-ASN-Lite"))
            .unwrap();
        let gz = enc.finish().unwrap();
        let current = candidate_releases(now_secs())[0].clone();
        let base = dbip_server(gz, current).await;

        let dir = test_dir("geoip-download");
        let state = IpLocationState::with_urls(dir.join("geoip"), &base, "http://127.0.0.1:9");
        let calls = std::sync::atomic::AtomicU32::new(0);
        download_dataset(&state, Dataset::Asn, Arc::new(Notify::new()), |_, _| {
            calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        })
        .await
        .unwrap();
        assert!(calls.load(std::sync::atomic::Ordering::Relaxed) >= 2);
        assert!(dir.join("geoip").join(Dataset::Asn.file_name()).is_file());
        assert!(!dir
            .join("geoip")
            .join(format!("{}.part", Dataset::Asn.file_name()))
            .exists());
        let asn = describe_ip(&state, "1.2.3.4".parse().unwrap()).asn.unwrap();
        assert_eq!(asn.number, 8193);

        // Повторная загрузка заменяет открытую базу.
        download_dataset(&state, Dataset::Asn, Arc::new(Notify::new()), |_, _| {})
            .await
            .unwrap();
        assert!(state.status_of(Dataset::Asn).installed);
    }

    #[tokio::test]
    async fn broken_archive_is_rejected_and_part_removed() {
        let current = candidate_releases(now_secs())[0].clone();
        let base = dbip_server(b"definitely not gzip".to_vec(), current).await;
        let dir = test_dir("geoip-broken");
        let state = IpLocationState::with_urls(dir.clone(), &base, "http://127.0.0.1:9");
        let err = download_dataset(&state, Dataset::City, Arc::new(Notify::new()), |_, _| {})
            .await
            .unwrap_err();
        assert_eq!(err.code, "E_ARCHIVE");
        assert!(
            std::fs::read_dir(&dir).unwrap().next().is_none(),
            "no leftovers"
        );
    }

    #[tokio::test]
    async fn cancel_before_response() {
        let dir = test_dir("geoip-cancel");
        // Порт, который принимает соединение и молчит.
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            let mut keep = Vec::new();
            while let Ok((s, _)) = listener.accept().await {
                keep.push(s);
            }
        });
        let state = IpLocationState::with_urls(
            dir,
            &format!("http://127.0.0.1:{port}"),
            "http://127.0.0.1:9",
        );
        let cancel = Arc::new(Notify::new());
        let c2 = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            c2.notify_one();
        });
        let err = download_dataset(&state, Dataset::Country, cancel, |_, _| {})
            .await
            .unwrap_err();
        assert_eq!(err.code, "E_CANCELLED");
    }

    #[tokio::test]
    async fn rdap_rejects_private_addresses() {
        let state = IpLocationState::with_urls(
            test_dir("geoip-rdap"),
            "http://127.0.0.1:9",
            "http://127.0.0.1:9",
        );
        let err = rdap(&state, "10.1.2.3".parse().unwrap()).await.unwrap_err();
        assert_eq!(err.code, "E_NOT_PUBLIC");
    }

    #[tokio::test]
    async fn lookup_reports_bad_input_and_private_scope() {
        let state = IpLocationState::new(test_dir("geoip-input"));
        let items = lookup(
            &state,
            LookupQuery {
                targets: vec![
                    "192.168.1.1".into(),
                    "::1".into(),
                    "   ".into(),
                    "http://".into(),
                ],
                ptr: false,
            },
        )
        .await
        .unwrap();
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].ips[0].scope, "private");
        assert_eq!(items[1].ips[0].version, 6);
        assert!(items[2].error.is_some());
        let empty = lookup(
            &state,
            LookupQuery {
                targets: vec![" ".into()],
                ptr: false,
            },
        )
        .await;
        assert_eq!(empty.unwrap_err().code, "E_INVALID_INPUT");
    }
}
