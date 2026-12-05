//! Настройки приложения — порт `services/settings.ts` (electron-store).
//!
//! Хранятся в `<appDataDir>/settings.json`. Как и в исходной версии, сохранённое
//! значение всегда сливается с дефолтами (`#[serde(default)]`), чтобы новые поля
//! после обновления получали значения по умолчанию. Миграции из Electron-версии
//! нет (раздел 7 ТЗ): новое приложение стартует с чистых настроек.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::State;

use crate::error::{AppError, AppResult};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    Dark,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Locale {
    Ru,
    En,
    Uz,
}

/// Зеркало `AppSettings` из `src/shared/types.ts`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppSettings {
    pub theme: ThemeMode,
    pub locale: Locale,
    /// Лимит одновременных сокетов/пингов.
    pub concurrency_limit: u32,
    /// Таймаут одиночной пробы по умолчанию, мс.
    pub default_timeout_ms: u32,
    pub update_check_on_start: bool,
    pub update_auto_download: bool,
}

/// Значения 1:1 с `DEFAULT_SETTINGS` во фронте.
impl Default for AppSettings {
    fn default() -> Self {
        Self {
            theme: ThemeMode::System,
            locale: Locale::Ru,
            concurrency_limit: 64,
            default_timeout_ms: 1000,
            update_check_on_start: true,
            update_auto_download: false,
        }
    }
}

/// `Partial<AppSettings>` из фронта: отсутствующие поля не меняются.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SettingsPatch {
    pub theme: Option<ThemeMode>,
    pub locale: Option<Locale>,
    pub concurrency_limit: Option<u32>,
    pub default_timeout_ms: Option<u32>,
    pub update_check_on_start: Option<bool>,
    pub update_auto_download: Option<bool>,
}

impl AppSettings {
    fn apply(&mut self, p: SettingsPatch) {
        if let Some(v) = p.theme {
            self.theme = v
        }
        if let Some(v) = p.locale {
            self.locale = v
        }
        if let Some(v) = p.concurrency_limit {
            self.concurrency_limit = v
        }
        if let Some(v) = p.default_timeout_ms {
            self.default_timeout_ms = v
        }
        if let Some(v) = p.update_check_on_start {
            self.update_check_on_start = v
        }
        if let Some(v) = p.update_auto_download {
            self.update_auto_download = v
        }
    }
}

pub struct SettingsState {
    path: PathBuf,
    current: Mutex<AppSettings>,
}

impl SettingsState {
    /// Состояние для файла настроек по пути (`<appDataDir>/settings.json`; в тестах — внутри `target/`).
    pub fn at_path(path: PathBuf) -> Self {
        Self {
            current: Mutex::new(read_or_default(&path)),
            path,
        }
    }

    /// Текущие настройки (для других модулей бэкенда: таймауты, concurrency).
    pub fn get(&self) -> AppSettings {
        self.current.lock().map(|s| s.clone()).unwrap_or_default()
    }
}

/// Нет файла или он битый — дефолты, без падения (принцип best-effort).
/// Битый файл не перезаписываем до первого явного сохранения.
fn read_or_default(path: &Path) -> AppSettings {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_else(|e| {
            eprintln!(
                "[settings] {} повреждён ({e}), используются значения по умолчанию",
                path.display()
            );
            AppSettings::default()
        }),
        Err(_) => AppSettings::default(),
    }
}

/// Атомарная запись: временный файл + rename, чтобы сбой не оставил полфайла.
fn write_atomic(path: &Path, value: &AppSettings) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}

#[tauri::command]
pub fn app_get_settings(state: State<'_, SettingsState>) -> AppSettings {
    state.get()
}

#[tauri::command]
pub fn app_set_settings(
    state: State<'_, SettingsState>,
    patch: SettingsPatch,
) -> AppResult<AppSettings> {
    let mut guard = state
        .current
        .lock()
        .map_err(|_| AppError::internal("settings lock poisoned"))?;
    let mut next = guard.clone();
    next.apply(patch);
    write_atomic(&state.path, &next)?;
    *guard = next.clone();
    Ok(next)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: AppSettings = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert_eq!(s.theme, ThemeMode::Dark);
        assert_eq!(s.concurrency_limit, 64);
        assert_eq!(s.locale, Locale::Ru);
    }

    #[test]
    fn serializes_in_frontend_shape() {
        let v = serde_json::to_value(AppSettings::default()).unwrap();
        assert_eq!(
            v,
            serde_json::json!({
                "theme": "system", "locale": "ru", "concurrencyLimit": 64,
                "defaultTimeoutMs": 1000, "updateCheckOnStart": true, "updateAutoDownload": false
            })
        );
    }

    #[test]
    fn patch_changes_only_given_fields() {
        let mut s = AppSettings::default();
        let p: SettingsPatch =
            serde_json::from_str(r#"{"locale":"uz","concurrencyLimit":8}"#).unwrap();
        s.apply(p);
        assert_eq!(s.locale, Locale::Uz);
        assert_eq!(s.concurrency_limit, 8);
        assert_eq!(s.theme, ThemeMode::System);
    }

    #[test]
    fn corrupt_file_gives_defaults_and_roundtrip_works() {
        // Только внутри проекта: src-tauri/target/test-tmp (target в .gitignore).
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("target")
            .join("test-tmp")
            .join(format!("settings-{}", std::process::id()));
        let path = dir.join("settings.json");
        fs::create_dir_all(&dir).unwrap();
        fs::write(&path, b"{not json").unwrap();
        assert_eq!(read_or_default(&path), AppSettings::default());

        let s = AppSettings {
            theme: ThemeMode::Light,
            ..Default::default()
        };
        write_atomic(&path, &s).unwrap();
        assert_eq!(read_or_default(&path), s);
        fs::remove_dir_all(&dir).unwrap();
    }
}
