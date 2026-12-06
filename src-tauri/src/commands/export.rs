//! Экспорт результатов в файл — новое для Tauri-версии.
//!
//! В Electron-версии файлы «скачивались» через blob-ссылку; в webview Tauri это
//! ненадёжно (WKWebView на macOS загрузки не поддерживает). Здесь — системный диалог
//! «Сохранить как»: путь выбирает пользователь, бэкенд пишет туда только то, что ему
//! передали. CSV — с BOM, чтобы Excel правильно открыл кириллицу.

use std::path::Path;

use serde::Deserialize;
use tauri::{AppHandle, Runtime};

use crate::error::{AppError, AppResult};

const MAX_EXPORT: usize = 64 * 1024 * 1024;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportQuery {
    /// Предлагаемое имя файла (без пути).
    pub file_name: String,
    pub content: String,
}

/// Имя файла без путей и запрещённых в Windows символов.
pub fn sanitize_file_name(name: &str) -> String {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let clean: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    let clean = clean.trim().trim_matches('.').to_string();
    if clean.is_empty() {
        "netpulse-export.txt".into()
    } else {
        clean.chars().take(150).collect()
    }
}

fn extension(name: &str) -> Option<String> {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
}

/// Записать содержимое: CSV — с UTF-8 BOM.
pub fn write_export(path: &Path, content: &str) -> AppResult<()> {
    let mut bytes = Vec::with_capacity(content.len() + 3);
    if extension(&path.to_string_lossy()).as_deref() == Some("csv") {
        bytes.extend_from_slice(b"\xEF\xBB\xBF");
    }
    bytes.extend_from_slice(content.as_bytes());
    std::fs::write(path, bytes)
        .map_err(|e| AppError::new("E_IO", format!("Не удалось сохранить файл: {e}")))
}

/// Показать «Сохранить как» и записать файл. `None` — пользователь отменил.
#[tauri::command]
pub async fn app_save_file<R: Runtime>(
    app: AppHandle<R>,
    query: ExportQuery,
) -> AppResult<Option<String>> {
    use tauri_plugin_dialog::DialogExt;
    if query.content.len() > MAX_EXPORT {
        return Err(AppError::new(
            "E_TOO_LARGE",
            "Слишком большой файл для экспорта",
        ));
    }
    let name = sanitize_file_name(&query.file_name);
    let mut dialog = app.dialog().file().set_file_name(&name);
    if let Some(ext) = extension(&name) {
        let label = match ext.as_str() {
            "csv" => "CSV",
            "json" => "JSON",
            "txt" => "Text",
            other => other,
        }
        .to_string();
        dialog = dialog.add_filter(label, &[ext.as_str()]);
    }
    let (tx, rx) = tokio::sync::oneshot::channel();
    dialog.save_file(move |p| {
        let _ = tx.send(p);
    });
    let Some(file) = rx.await.ok().flatten() else {
        return Ok(None);
    };
    let path = file
        .into_path()
        .map_err(|e| AppError::new("E_IO", format!("Недопустимый путь: {e}")))?;
    write_export(&path, &query.content)?;
    Ok(Some(path.to_string_lossy().into_owned()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_are_sanitized() {
        assert_eq!(sanitize_file_name("netpulse-scan.csv"), "netpulse-scan.csv");
        assert_eq!(sanitize_file_name("..\\..\\evil.csv"), "evil.csv");
        assert_eq!(sanitize_file_name("/etc/passwd"), "passwd");
        assert_eq!(sanitize_file_name("a:b*c?.json"), "a_b_c_.json");
        assert_eq!(sanitize_file_name("  ..  "), "netpulse-export.txt");
    }

    #[test]
    fn csv_gets_bom_json_does_not() {
        let dir = crate::ipc_tests::test_dir("export");
        std::fs::create_dir_all(&dir).unwrap();
        write_export(&dir.join("a.csv"), "IP,Имя\n").unwrap();
        write_export(&dir.join("a.json"), "{}").unwrap();
        assert_eq!(
            &std::fs::read(dir.join("a.csv")).unwrap()[..3],
            b"\xEF\xBB\xBF"
        );
        assert_eq!(std::fs::read(dir.join("a.json")).unwrap(), b"{}");
    }
}
