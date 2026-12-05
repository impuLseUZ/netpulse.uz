//! SFTP-менеджер — порт `services/sftp.ts` + `ipc/sftp.ts`.
//!
//! SFTP — отдельный канал на том же SSH-соединении, что и терминал (`ssh.rs`), так
//! что терминал и файловый менеджер работают одновременно в одном подключении.
//! Прогресс передач — событие `sftp:progress`; отмена — по `transferId`, недокачанный
//! файл удаляется («частичная копия хуже отсутствия файла», как в исходнике).
//!
//! Локальная панель: листинг ФС пользователя. Список дисков Windows — через
//! `GetLogicalDrives` (в исходнике был `execSync('wmic …')` — строковая команда
//! через shell, к тому же wmic удалён из новых Windows 11).

use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use russh_sftp::client::SftpSession;
use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, Runtime, State};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use super::ssh::SshState;
use crate::error::{AppError, AppResult};

pub const PROGRESS_EVENT: &str = "sftp:progress";
const CHUNK: usize = 64 * 1024;
/// Прогресс «active» не чаще 10 раз в секунду (в исходнике — на каждый чанк).
const PROGRESS_EVERY: Duration = Duration::from_millis(100);

#[derive(Default)]
pub struct TransfersState {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
    seq: AtomicU64,
}

// ─── Типы контракта ────────────────────────────────────────────────────────

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub modified_at: u64,
    pub mode: u32,
    pub permissions: String,
}

#[derive(Debug, Serialize)]
pub struct SftpListResult {
    pub path: String,
    pub entries: Vec<SftpEntry>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalEntry {
    pub name: String,
    pub path: String,
    pub is_directory: bool,
    pub size: u64,
    pub modified_at: f64,
    pub kind: String,
}

#[derive(Debug, Serialize)]
pub struct LocalListResult {
    pub path: String,
    pub entries: Vec<LocalEntry>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub drives: Option<Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Upload,
    Download,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum TransferStatus {
    Active,
    Done,
    Error,
    Cancelled,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SftpProgressEvent {
    pub session_id: String,
    pub transfer_id: String,
    pub direction: Direction,
    pub filename: String,
    pub transferred: u64,
    pub total: u64,
    pub bytes_per_second: f64,
    pub eta: f64,
    pub status: TransferStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionArg {
    pub session_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemotePathQuery {
    pub session_id: String,
    pub remote_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RenameQuery {
    pub session_id: String,
    pub old_path: String,
    pub new_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeleteQuery {
    pub session_id: String,
    pub remote_path: String,
    pub is_directory: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FileQuery {
    pub session_id: String,
    pub remote_path: String,
    pub local_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TransferQuery {
    pub session_id: String,
    pub local_path: String,
    pub remote_path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CancelQuery {
    pub transfer_id: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalListQuery {
    pub local_path: String,
    pub show_hidden: Option<bool>,
    pub get_home: Option<bool>,
}

// ─── Утилиты ───────────────────────────────────────────────────────────────

/// Unix mode → "-rwxr-xr-x".
pub fn format_permissions(mode: u32) -> String {
    let t = if mode & 0o170000 == 0o040000 {
        'd'
    } else {
        '-'
    };
    let bits = [
        0o400, 0o200, 0o100, 0o040, 0o020, 0o010, 0o004, 0o002, 0o001,
    ];
    let chars = ['r', 'w', 'x', 'r', 'w', 'x', 'r', 'w', 'x'];
    std::iter::once(t)
        .chain(
            bits.iter()
                .zip(chars)
                .map(|(b, c)| if mode & b != 0 { c } else { '-' }),
        )
        .collect()
}

/// Каталоги сверху, затем по имени без учёта регистра (localeCompare, sensitivity: base).
fn dirs_first(a_dir: bool, a: &str, b_dir: bool, b: &str) -> std::cmp::Ordering {
    b_dir
        .cmp(&a_dir)
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
}

/// Скользящее среднее скорости по окну 2 с.
struct SpeedTracker {
    samples: VecDeque<(Instant, u64)>,
}

impl SpeedTracker {
    fn new() -> Self {
        Self {
            samples: VecDeque::new(),
        }
    }
    fn add(&mut self, bytes: u64) {
        let now = Instant::now();
        self.samples.push_back((now, bytes));
        while self
            .samples
            .front()
            .is_some_and(|(t, _)| now.duration_since(*t) > Duration::from_secs(2))
        {
            self.samples.pop_front();
        }
    }
    fn bps(&self) -> f64 {
        if self.samples.len() < 2 {
            return 0.0;
        }
        let total: u64 = self.samples.iter().map(|(_, b)| b).sum();
        let span = self
            .samples
            .back()
            .unwrap()
            .0
            .duration_since(self.samples.front().unwrap().0);
        if span.is_zero() {
            0.0
        } else {
            total as f64 / span.as_secs_f64()
        }
    }
    fn eta(&self, remaining: u64) -> f64 {
        let s = self.bps();
        if s > 0.0 {
            remaining as f64 / s
        } else {
            -1.0
        }
    }
}

fn sftp_err(e: impl std::fmt::Display) -> AppError {
    AppError::new("E_SFTP", e.to_string())
}

async fn sftp_of(state: &SshState, session_id: &str) -> AppResult<Arc<SftpSession>> {
    let entry = state
        .session(session_id)
        .ok_or_else(|| AppError::new("E_SFTP", "SFTP не открыт"))?;
    let guard = entry.sftp.lock().await;
    guard
        .clone()
        .ok_or_else(|| AppError::new("E_SFTP", "SFTP не открыт"))
}

fn base_name(p: &str) -> String {
    p.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or("")
        .to_string()
}

fn now_ms() -> u64 {
    super::ping::now_ms()
}

// ─── Передачи ──────────────────────────────────────────────────────────────

struct Transfer<'a, R: Runtime> {
    app: &'a AppHandle<R>,
    session_id: String,
    id: String,
    direction: Direction,
    filename: String,
    total: u64,
}

impl<R: Runtime> Transfer<'_, R> {
    fn emit(
        &self,
        transferred: u64,
        bps: f64,
        eta: f64,
        status: TransferStatus,
        error: Option<String>,
    ) {
        let _ = self.app.emit(
            PROGRESS_EVENT,
            SftpProgressEvent {
                session_id: self.session_id.clone(),
                transfer_id: self.id.clone(),
                direction: self.direction,
                filename: self.filename.clone(),
                transferred,
                total: self.total,
                bytes_per_second: bps,
                eta,
                status,
                error,
            },
        );
    }
}

/// Копирование потока с прогрессом и проверкой отмены. `Ok(false)` — отменено.
async fn pump<R: Runtime, Rd, Wr>(
    t: &Transfer<'_, R>,
    mut src: Rd,
    mut dst: Wr,
    cancel: &AtomicBool,
) -> std::io::Result<bool>
where
    Rd: tokio::io::AsyncRead + Unpin,
    Wr: tokio::io::AsyncWrite + Unpin,
{
    let mut buf = vec![0u8; CHUNK];
    let mut transferred = 0u64;
    let mut tracker = SpeedTracker::new();
    let mut last_emit = Instant::now() - PROGRESS_EVERY;
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let n = src.read(&mut buf).await?;
        if n == 0 {
            break;
        }
        dst.write_all(&buf[..n]).await?;
        transferred += n as u64;
        tracker.add(n as u64);
        if last_emit.elapsed() >= PROGRESS_EVERY {
            last_emit = Instant::now();
            t.emit(
                transferred,
                tracker.bps(),
                tracker.eta(t.total.saturating_sub(transferred)),
                TransferStatus::Active,
                None,
            );
        }
    }
    dst.flush().await?;
    dst.shutdown().await?;
    Ok(!cancel.load(Ordering::Relaxed))
}

impl TransfersState {
    fn begin(&self, prefix: &str) -> (String, Arc<AtomicBool>) {
        let n = self.seq.fetch_add(1, Ordering::Relaxed);
        let id = format!("{prefix}-{}-{n}", now_ms());
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = self.active.lock() {
            m.insert(id.clone(), flag.clone());
        }
        (id, flag)
    }
    fn end(&self, id: &str) {
        if let Ok(mut m) = self.active.lock() {
            m.remove(id);
        }
    }
}

async fn download<R: Runtime>(
    app: &AppHandle<R>,
    session_id: &str,
    remote: &str,
    local: &Path,
) -> AppResult<()> {
    let state = app.state::<SshState>();
    let transfers = app.state::<TransfersState>();
    let sftp = sftp_of(&state, session_id).await?;
    let total = sftp
        .metadata(remote)
        .await
        .map_err(sftp_err)?
        .size
        .unwrap_or(0);
    let (id, cancel) = transfers.begin("dl");
    let t = Transfer {
        app,
        session_id: session_id.to_string(),
        id: id.clone(),
        direction: Direction::Download,
        filename: base_name(remote),
        total,
    };

    let result = async {
        let src = sftp
            .open(remote)
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        let dst = tokio::fs::File::create(local).await?;
        pump(&t, src, dst, &cancel).await
    }
    .await;
    transfers.end(&id);

    match result {
        Ok(true) => {
            t.emit(total, 0.0, 0.0, TransferStatus::Done, None);
            Ok(())
        }
        Ok(false) => {
            let _ = tokio::fs::remove_file(local).await;
            t.emit(0, 0.0, -1.0, TransferStatus::Cancelled, None);
            Ok(())
        }
        Err(e) => {
            t.emit(0, 0.0, -1.0, TransferStatus::Error, Some(e.to_string()));
            Err(sftp_err(e))
        }
    }
}

async fn upload<R: Runtime>(
    app: &AppHandle<R>,
    session_id: &str,
    local: &Path,
    remote: &str,
) -> AppResult<()> {
    let state = app.state::<SshState>();
    let transfers = app.state::<TransfersState>();
    let sftp = sftp_of(&state, session_id).await?;
    let total = tokio::fs::metadata(local).await?.len();
    let (id, cancel) = transfers.begin("ul");
    let t = Transfer {
        app,
        session_id: session_id.to_string(),
        id: id.clone(),
        direction: Direction::Upload,
        filename: base_name(&local.to_string_lossy()),
        total,
    };

    let result = async {
        let src = tokio::fs::File::open(local).await?;
        let dst = sftp
            .create(remote)
            .await
            .map_err(|e| std::io::Error::other(e.to_string()))?;
        pump(&t, src, dst, &cancel).await
    }
    .await;
    transfers.end(&id);

    match result {
        Ok(true) => {
            t.emit(total, 0.0, 0.0, TransferStatus::Done, None);
            Ok(())
        }
        Ok(false) => {
            let _ = sftp.remove_file(remote).await;
            t.emit(0, 0.0, -1.0, TransferStatus::Cancelled, None);
            Ok(())
        }
        Err(e) => {
            t.emit(0, 0.0, -1.0, TransferStatus::Error, Some(e.to_string()));
            Err(sftp_err(e))
        }
    }
}

// ─── Локальная ФС ──────────────────────────────────────────────────────────

fn kind_of(name: &str, is_dir: bool) -> &'static str {
    if is_dir {
        return "folder";
    }
    let ext = name.rsplit('.').next().unwrap_or("").to_lowercase();
    match ext.as_str() {
        "zip" => "zip",
        "tar" | "gz" | "7z" | "rar" => "archive",
        "jpg" | "jpeg" | "png" | "gif" | "svg" | "webp" => "image",
        "mp4" | "mkv" | "avi" | "mov" => "video",
        "mp3" | "wav" | "flac" => "audio",
        "pdf" => "pdf",
        "doc" | "docx" => "doc",
        "xls" | "xlsx" => "spreadsheet",
        "js" | "ts" | "tsx" | "jsx" | "py" => "code",
        "sh" | "bat" | "ps1" => "script",
        "txt" | "md" | "log" => "text",
        "exe" | "msi" => "exe",
        "lnk" => "link",
        "sys" => "sys",
        _ => "file",
    }
}

#[cfg(windows)]
fn windows_drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::GetLogicalDrives;
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8)
        .filter(|i| mask & (1 << i) != 0)
        .map(|i| format!("{}:\\", (b'A' + i) as char))
        .collect()
}

fn list_local(dir: &Path, show_hidden: bool) -> AppResult<Vec<LocalEntry>> {
    let mut entries = Vec::new();
    for item in std::fs::read_dir(dir)? {
        let Ok(item) = item else { continue };
        let name = item.file_name().to_string_lossy().into_owned();
        if !show_hidden && name.starts_with('.') {
            continue;
        }
        let full = dir.join(&name);
        // Тип — по самой записи (без перехода по ссылке), размер/время — по цели, как fs.statSync.
        let is_dir = item.file_type().map(|t| t.is_dir()).unwrap_or(false);
        let Ok(meta) = std::fs::metadata(&full) else {
            continue;
        }; // нет прав — пропускаем
        let modified_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0);
        entries.push(LocalEntry {
            kind: kind_of(&name, is_dir).to_string(),
            name,
            path: full.to_string_lossy().into_owned(),
            is_directory: is_dir,
            size: meta.len(),
            modified_at,
        });
    }
    entries.sort_by(|a, b| dirs_first(a.is_directory, &a.name, b.is_directory, &b.name));
    Ok(entries)
}

// ─── Команды ───────────────────────────────────────────────────────────────

#[tauri::command]
pub async fn sftp_open(state: State<'_, SshState>, query: SessionArg) -> AppResult<()> {
    let entry = state.session(&query.session_id).ok_or_else(|| {
        AppError::new(
            "E_SFTP",
            "SSH-клиент не найден. Сначала подключитесь по SSH.",
        )
    })?;
    let mut slot = entry.sftp.lock().await;
    if slot.is_some() {
        return Ok(());
    }
    let handle = entry.handle.lock().await.clone().ok_or_else(|| {
        AppError::new(
            "E_SFTP",
            "SSH-клиент не найден. Сначала подключитесь по SSH.",
        )
    })?;
    let channel = handle.channel_open_session().await.map_err(sftp_err)?;
    channel
        .request_subsystem(true, "sftp")
        .await
        .map_err(sftp_err)?;
    let sftp = SftpSession::new(channel.into_stream())
        .await
        .map_err(sftp_err)?;
    *slot = Some(Arc::new(sftp));
    Ok(())
}

#[tauri::command]
pub async fn sftp_close(state: State<'_, SshState>, query: SessionArg) -> AppResult<()> {
    if let Some(entry) = state.session(&query.session_id) {
        if let Some(sftp) = entry.sftp.lock().await.take() {
            let _ = sftp.close().await;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn sftp_list(
    state: State<'_, SshState>,
    query: RemotePathQuery,
) -> AppResult<SftpListResult> {
    let sftp = sftp_of(&state, &query.session_id).await?;
    let dir = sftp
        .read_dir(query.remote_path.clone())
        .await
        .map_err(sftp_err)?;
    // remotePath.replace(/\/$/, '') + '/' + filename
    let base = query
        .remote_path
        .strip_suffix('/')
        .unwrap_or(&query.remote_path)
        .to_string();
    let mut entries: Vec<SftpEntry> = dir
        .map(|e| {
            let m = e.metadata();
            let mode = m.permissions.unwrap_or(0);
            let name = e.file_name();
            SftpEntry {
                path: format!("{base}/{name}"),
                name,
                is_directory: mode & 0o170000 == 0o040000,
                size: m.size.unwrap_or(0),
                modified_at: u64::from(m.mtime.unwrap_or(0)) * 1000,
                mode,
                permissions: format_permissions(mode),
            }
        })
        .collect();
    entries.sort_by(|a, b| dirs_first(a.is_directory, &a.name, b.is_directory, &b.name));
    Ok(SftpListResult {
        path: query.remote_path,
        entries,
    })
}

#[tauri::command]
pub async fn sftp_mkdir(state: State<'_, SshState>, query: RemotePathQuery) -> AppResult<()> {
    sftp_of(&state, &query.session_id)
        .await?
        .create_dir(query.remote_path)
        .await
        .map_err(sftp_err)
}

#[tauri::command]
pub async fn sftp_rename(state: State<'_, SshState>, query: RenameQuery) -> AppResult<()> {
    sftp_of(&state, &query.session_id)
        .await?
        .rename(query.old_path, query.new_path)
        .await
        .map_err(sftp_err)
}

/// Каталог удаляется `rmdir` (только пустой) — как в исходнике.
#[tauri::command]
pub async fn sftp_delete(state: State<'_, SshState>, query: DeleteQuery) -> AppResult<()> {
    let sftp = sftp_of(&state, &query.session_id).await?;
    if query.is_directory {
        sftp.remove_dir(query.remote_path).await.map_err(sftp_err)
    } else {
        sftp.remove_file(query.remote_path).await.map_err(sftp_err)
    }
}

#[tauri::command]
pub async fn sftp_download<R: Runtime>(app: AppHandle<R>, query: FileQuery) -> AppResult<()> {
    download(
        &app,
        &query.session_id,
        &query.remote_path,
        Path::new(&query.local_path),
    )
    .await
}

#[tauri::command]
pub async fn sftp_upload<R: Runtime>(app: AppHandle<R>, query: FileQuery) -> AppResult<()> {
    upload(
        &app,
        &query.session_id,
        Path::new(&query.local_path),
        &query.remote_path,
    )
    .await
}

/// local → remote: файл кладётся в каталог `remotePath` под своим именем.
#[tauri::command]
pub async fn sftp_transfer_to_remote<R: Runtime>(
    app: AppHandle<R>,
    query: TransferQuery,
) -> AppResult<()> {
    let local = PathBuf::from(&query.local_path);
    if !local.exists() {
        return Err(AppError::new(
            "E_NOT_FOUND",
            format!("Файл не найден: {}", query.local_path),
        ));
    }
    let dest = format!(
        "{}/{}",
        query
            .remote_path
            .strip_suffix('/')
            .unwrap_or(&query.remote_path),
        base_name(&query.local_path)
    );
    upload(&app, &query.session_id, &local, &dest).await
}

/// remote → local: файл кладётся в каталог `localPath` под своим именем.
#[tauri::command]
pub async fn sftp_transfer_to_local<R: Runtime>(
    app: AppHandle<R>,
    query: TransferQuery,
) -> AppResult<()> {
    let dest = Path::new(&query.local_path).join(base_name(&query.remote_path));
    download(&app, &query.session_id, &query.remote_path, &dest).await
}

#[tauri::command]
pub fn sftp_cancel_transfer(transfers: State<'_, TransfersState>, query: CancelQuery) -> bool {
    match transfers
        .active
        .lock()
        .ok()
        .and_then(|m| m.get(&query.transfer_id).cloned())
    {
        Some(flag) => {
            flag.store(true, Ordering::Relaxed);
            true
        }
        None => false,
    }
}

#[tauri::command]
pub fn sftp_local_list<R: Runtime>(
    app: AppHandle<R>,
    query: LocalListQuery,
) -> AppResult<LocalListResult> {
    let mut dir = query.local_path.clone();
    if query.get_home == Some(true) {
        dir = app.path().home_dir()?.to_string_lossy().into_owned();
    }
    #[cfg(windows)]
    {
        // Пустой путь или "/" — список дисков.
        if dir.is_empty() || dir == "/" {
            return Ok(LocalListResult {
                path: "/".into(),
                entries: vec![],
                drives: Some(windows_drives()),
            });
        }
        // "C:" → "C:\"
        if dir.len() == 2 && dir.as_bytes()[1] == b':' && dir.as_bytes()[0].is_ascii_uppercase() {
            dir.push('\\');
        }
    }
    let entries = list_local(Path::new(&dir), query.show_hidden.unwrap_or(false))?;
    Ok(LocalListResult {
        path: dir,
        entries,
        drives: None,
    })
}

// ─── Локальные файловые операции (левая панель) ────────────────────────────
// В Electron-версии кнопки «Новая папка / Переименовать / Удалить» в локальной
// панели были, но ничего не делали. Удаление — в корзину ОС, не безвозвратно.

#[derive(Debug, Deserialize)]
pub struct LocalPathQuery {
    pub path: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalRenameQuery {
    pub old_path: String,
    pub new_path: String,
}

fn local_entry(path: &Path) -> AppResult<LocalEntry> {
    let meta = std::fs::metadata(path)?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let modified_at = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0);
    Ok(LocalEntry {
        kind: kind_of(&name, meta.is_dir()).to_string(),
        name,
        path: path.to_string_lossy().into_owned(),
        is_directory: meta.is_dir(),
        size: meta.len(),
        modified_at,
    })
}

/// Сведения о локальном пути — для файлов, перетащенных из проводника.
#[tauri::command]
pub fn sftp_local_stat(query: LocalPathQuery) -> AppResult<LocalEntry> {
    local_entry(Path::new(&query.path))
}

/// Создать папку (вместе с недостающими родителями; существующая — не ошибка:
/// так же создаются каталоги при скачивании папки целиком).
#[tauri::command]
pub fn sftp_local_mkdir(query: LocalPathQuery) -> AppResult<()> {
    std::fs::create_dir_all(&query.path)?;
    Ok(())
}

/// Переименовать; существующий файл с новым именем не затирается.
#[tauri::command]
pub fn sftp_local_rename(query: LocalRenameQuery) -> AppResult<()> {
    if Path::new(&query.new_path).exists() {
        return Err(AppError::new(
            "E_EXISTS",
            format!("Уже существует: {}", base_name(&query.new_path)),
        ));
    }
    std::fs::rename(&query.old_path, &query.new_path)?;
    Ok(())
}

/// Удалить в корзину ОС (Recycle Bin / Trash) — можно восстановить.
#[tauri::command]
pub fn sftp_local_delete(query: LocalPathQuery) -> AppResult<()> {
    trash::delete(&query.path)
        .map_err(|e| AppError::new("E_TRASH", format!("Не удалось переместить в корзину: {e}")))
}

/// Абсолютный путь на сервере (`.` → домашняя папка пользователя).
#[tauri::command]
pub async fn sftp_realpath(
    state: State<'_, SshState>,
    query: RemotePathQuery,
) -> AppResult<String> {
    sftp_of(&state, &query.session_id)
        .await?
        .canonicalize(query.remote_path)
        .await
        .map_err(sftp_err)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn permissions_string() {
        assert_eq!(format_permissions(0o100644), "-rw-r--r--");
        assert_eq!(format_permissions(0o040755), "drwxr-xr-x");
        assert_eq!(format_permissions(0), "----------");
    }

    #[test]
    fn names_and_kinds() {
        assert_eq!(base_name("/var/log/syslog"), "syslog");
        assert_eq!(base_name("C:\\Users\\me\\a.txt"), "a.txt");
        assert_eq!(kind_of("archive.tar.gz", false), "archive");
        assert_eq!(kind_of("x", true), "folder");
        assert_eq!(kind_of("Makefile", false), "file");
    }

    #[test]
    fn sorting_dirs_first_case_insensitive() {
        let mut v = vec![
            (false, "b.txt"),
            (true, "Zeta"),
            (false, "A.txt"),
            (true, "alpha"),
        ];
        v.sort_by(|a, b| dirs_first(a.0, a.1, b.0, b.1));
        assert_eq!(
            v,
            vec![
                (true, "alpha"),
                (true, "Zeta"),
                (false, "A.txt"),
                (false, "b.txt")
            ]
        );
    }

    #[test]
    fn local_listing_inside_project() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let entries = list_local(&dir, false).unwrap();
        assert!(entries
            .iter()
            .any(|e| e.name == "main.rs" && !e.is_directory && e.kind == "file"));
        assert!(entries
            .iter()
            .any(|e| e.name == "commands" && e.is_directory));
        // каталоги сверху
        let first_file = entries.iter().position(|e| !e.is_directory).unwrap();
        assert!(entries[..first_file].iter().all(|e| e.is_directory));
    }

    #[test]
    fn local_mkdir_rename_stat() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("local-ops-{}", std::process::id()));
        let nested = dir.join("a").join("b");
        let q = |p: &Path| LocalPathQuery {
            path: p.to_string_lossy().into_owned(),
        };
        sftp_local_mkdir(q(&nested)).unwrap();
        sftp_local_mkdir(q(&nested)).unwrap(); // существующая — не ошибка
        std::fs::write(dir.join("x.txt"), b"hello").unwrap();
        std::fs::write(dir.join("y.txt"), b"other").unwrap();
        let st = sftp_local_stat(q(&dir.join("x.txt"))).unwrap();
        assert_eq!(
            (st.name.as_str(), st.size, st.is_directory, st.kind.as_str()),
            ("x.txt", 5, false, "text")
        );
        assert!(sftp_local_stat(q(&dir.join("a"))).unwrap().is_directory);
        let r = |a: &str, b: &str| LocalRenameQuery {
            old_path: dir.join(a).to_string_lossy().into_owned(),
            new_path: dir.join(b).to_string_lossy().into_owned(),
        };
        // Не затирает существующий файл.
        assert_eq!(
            sftp_local_rename(r("x.txt", "y.txt")).unwrap_err().code,
            "E_EXISTS"
        );
        sftp_local_rename(r("x.txt", "z.txt")).unwrap();
        assert_eq!(std::fs::read(dir.join("z.txt")).unwrap(), b"hello");
        assert!(sftp_local_stat(q(&dir.join("nope"))).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn speed_tracker() {
        let mut t = SpeedTracker::new();
        assert_eq!(t.bps(), 0.0);
        assert_eq!(t.eta(100), -1.0);
        t.add(1000);
        std::thread::sleep(Duration::from_millis(50));
        t.add(1000);
        assert!(t.bps() > 0.0 && t.eta(1000) > 0.0);
    }
}
