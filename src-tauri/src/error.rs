//! Единый тип ошибки бэкенда.
//!
//! Сериализуется в ту же форму, что `IpcError` во фронте (`src/shared/types.ts`):
//! `{ code, message, details? }`. Мост `src/bridge/netpulse.ts` ловит отклонённый
//! `invoke()` и заворачивает это значение в `{ ok: false, error }` — так страницы
//! получают прежний контракт `IpcResult<T>` без изменений.

use serde::Serialize;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppError {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
}

pub type AppResult<T> = Result<T, AppError>;

impl AppError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            details: None,
        }
    }

    /// Аналог `E_INTERNAL` из `ipc/handle.ts` исходной версии.
    pub fn internal(message: impl Into<String>) -> Self {
        Self::new("E_INTERNAL", message)
    }
}

impl std::fmt::Display for AppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}: {}", self.code, self.message)
    }
}

impl std::error::Error for AppError {}

impl From<std::io::Error> for AppError {
    fn from(e: std::io::Error) -> Self {
        Self::new("E_IO", e.to_string())
    }
}

impl From<serde_json::Error> for AppError {
    fn from(e: serde_json::Error) -> Self {
        Self::new("E_JSON", e.to_string())
    }
}

impl From<tauri::Error> for AppError {
    fn from(e: tauri::Error) -> Self {
        Self::internal(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serializes_like_ipc_error() {
        let json = serde_json::to_value(AppError::new("E_X", "boom")).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "code": "E_X", "message": "boom" })
        );
    }
}
