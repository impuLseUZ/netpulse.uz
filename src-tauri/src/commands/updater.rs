//! Проверка обновлений — порт упрощённого `services/updater.ts`.
//!
//! Прямой запрос к GitHub Releases API (`releases/latest`), сравнение `tag_name`
//! с версией приложения. Новее — состояние `available` со ссылкой на страницу
//! релиза; пользователь скачивает сам. Никакой фоновой загрузки/установки и подписи
//! кода. «Скачать» и «установить» просто открывают страницу релизов в браузере.
//! Состояние уходит во фронт событием `updater:state` (и читается `getState`).

use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime, State};

use crate::error::{AppError, AppResult};
use crate::net::http_client;

pub const STATE_EVENT: &str = "updater:state";
const GITHUB_OWNER: &str = "impuLseUZ";
const GITHUB_REPO: &str = "netpulse.uz";
const TIMEOUT: Duration = Duration::from_secs(15);

pub fn github_api_url() -> String {
    format!("https://api.github.com/repos/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest")
}

pub fn releases_url() -> String {
    format!("https://github.com/{GITHUB_OWNER}/{GITHUB_REPO}/releases/latest")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "kebab-case")]
pub enum UpdateStatus {
    #[default]
    Idle,
    Checking,
    Available,
    NotAvailable,
    Error,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_notes: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub release_date: Option<String>,
    pub download_url: String,
}

/// Зеркало `UpdateState` из `src/shared/types.ts` (`progress` больше не используется).
#[derive(Debug, Clone, PartialEq, Serialize, Default)]
pub struct UpdateState {
    pub status: UpdateStatus,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub info: Option<UpdateInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

type OpenUrl = Box<dyn Fn(&str) -> AppResult<()> + Send + Sync>;

pub struct UpdaterState {
    api_url: String,
    open_url: OpenUrl,
    current: Mutex<UpdateState>,
}

impl UpdaterState {
    /// `api_url` и способ открыть ссылку задаются снаружи: в боевом режиме — GitHub
    /// и системный браузер, в тестах — локальный сервер и запись вызовов.
    pub fn new(api_url: String, open_url: OpenUrl) -> Self {
        Self {
            api_url,
            open_url,
            current: Mutex::new(UpdateState::default()),
        }
    }

    fn get(&self) -> UpdateState {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }

    fn set<R: Runtime>(&self, app: &AppHandle<R>, next: UpdateState) {
        if let Ok(mut s) = self.current.lock() {
            *s = next.clone();
        }
        let _ = app.emit(STATE_EVENT, next);
    }

    fn open_releases(&self) -> AppResult<()> {
        (self.open_url)(&releases_url())
    }
}

/// `isNewer(current, latest)`: true, если `latest` > `current` (числа по точкам, "v" игнорируется).
pub fn is_newer(current: &str, latest: &str) -> bool {
    let parse = |v: &str| -> Vec<i64> {
        v.trim_start_matches('v')
            .split('.')
            .map(|n| leading_int(n).unwrap_or(0))
            .collect()
    };
    let (a, b) = (parse(current), parse(latest));
    for i in 0..a.len().max(b.len()) {
        let diff = b.get(i).copied().unwrap_or(0) - a.get(i).copied().unwrap_or(0);
        if diff != 0 {
            return diff > 0;
        }
    }
    false
}

/// `parseInt(n, 10)`: ведущие цифры; "3-beta" → 3, "x" → None.
fn leading_int(s: &str) -> Option<i64> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    s[..end].parse().ok()
}

/// Ответ `releases/latest` → итоговое состояние.
pub fn state_from_release(json: &serde_json::Value, current_version: &str) -> UpdateState {
    let latest = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim_start_matches('v')
        .to_string();
    if !is_newer(current_version, &latest) {
        return UpdateState {
            status: UpdateStatus::NotAvailable,
            ..Default::default()
        };
    }
    let text = |k: &str| json.get(k).and_then(|v| v.as_str()).map(str::to_string);
    UpdateState {
        status: UpdateStatus::Available,
        info: Some(UpdateInfo {
            version: latest,
            release_notes: text("body"),
            release_name: text("name"),
            release_date: text("published_at"),
            download_url: releases_url(),
        }),
        error: None,
    }
}

async fn fetch_state(api_url: &str, current_version: &str) -> UpdateState {
    let err = |e: String| UpdateState {
        status: UpdateStatus::Error,
        error: Some(e),
        ..Default::default()
    };
    let res = http_client()
        .get(api_url)
        .header("Accept", "application/vnd.github+json")
        .timeout(TIMEOUT)
        .send()
        .await;
    let res = match res {
        Ok(r) => r,
        Err(e) => return err(e.to_string()),
    };
    if !res.status().is_success() {
        return err(format!("GitHub API: {}", res.status().as_u16()));
    }
    match res
        .bytes()
        .await
        .map(|b| serde_json::from_slice::<serde_json::Value>(&b))
    {
        Ok(Ok(json)) => state_from_release(&json, current_version),
        Ok(Err(e)) => err(e.to_string()),
        Err(e) => err(e.to_string()),
    }
}

pub async fn check<R: Runtime>(app: &AppHandle<R>) {
    let state = app.state::<UpdaterState>();
    state.set(
        app,
        UpdateState {
            status: UpdateStatus::Checking,
            ..state.get()
        },
    );
    let version = app.package_info().version.to_string();
    let next = fetch_state(&state.api_url, &version).await;
    state.set(app, next);
}

/// При старте: только в release-сборке (как `app.isPackaged`) и если включено в настройках.
pub fn maybe_check_on_start<R: Runtime>(app: &AppHandle<R>, enabled: bool) {
    if enabled && !cfg!(debug_assertions) {
        let app = app.clone();
        tauri::async_runtime::spawn(async move { check(&app).await });
    }
}

#[tauri::command]
pub fn updater_get_state(state: State<'_, UpdaterState>) -> UpdateState {
    state.get()
}

#[tauri::command]
pub async fn updater_check<R: Runtime>(app: AppHandle<R>) -> AppResult<()> {
    check(&app).await;
    Ok(())
}

/// download / quitAndInstall — открывают страницу релизов (пользователь скачивает сам).
#[tauri::command]
pub fn updater_open_releases(state: State<'_, UpdaterState>) -> AppResult<()> {
    state.open_releases()
}

pub fn opener_error(e: impl std::fmt::Display) -> AppError {
    AppError::new("E_OPEN_URL", format!("Не удалось открыть браузер: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_comparison_like_original() {
        assert!(is_newer("1.0.3", "1.0.4"));
        assert!(is_newer("1.0.3", "v1.1"));
        assert!(is_newer("1.9.9", "2.0.0"));
        assert!(!is_newer("1.0.3", "1.0.3"));
        assert!(!is_newer("1.0.3", "v1.0.3"));
        assert!(!is_newer("1.0.10", "1.0.9"));
        assert!(!is_newer("1.0.3", ""));
        assert!(is_newer("1.0.3", "1.0.4-beta"));
    }

    #[test]
    fn release_json_to_state() {
        let json = serde_json::json!({ "tag_name": "v2.0.0", "name": "NetPulse 2", "body": "notes", "published_at": "2026-12-01T00:00:00Z" });
        let s = state_from_release(&json, "1.0.3");
        assert_eq!(s.status, UpdateStatus::Available);
        let info = s.info.unwrap();
        assert_eq!(
            (
                info.version.as_str(),
                info.release_name.as_deref(),
                info.release_notes.as_deref()
            ),
            ("2.0.0", Some("NetPulse 2"), Some("notes"))
        );
        assert_eq!(
            info.download_url,
            "https://github.com/impuLseUZ/netpulse.uz/releases/latest"
        );
        assert_eq!(
            state_from_release(&json, "2.0.0").status,
            UpdateStatus::NotAvailable
        );
    }

    #[test]
    fn state_serializes_like_frontend_type() {
        let v = serde_json::to_value(UpdateState {
            status: UpdateStatus::NotAvailable,
            ..Default::default()
        })
        .unwrap();
        assert_eq!(v, serde_json::json!({ "status": "not-available" }));
    }
}
