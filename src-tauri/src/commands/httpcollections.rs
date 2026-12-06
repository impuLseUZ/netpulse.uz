//! Коллекции и окружения HTTP-инспектора — новое для Tauri-версии.
//!
//! Один документ `http-collections.json`: коллекции сохранённых запросов и окружения
//! с переменными (`{{baseUrl}}`, `{{token}}`). Черновик запроса для бэкенда —
//! непрозрачный JSON (его формирует фронт), но секретные поля в нём шифруются:
//! `auth.token`, `auth.password` и значения заголовков с «секретными» именами
//! (Authorization, Cookie, *token*, *secret*, *key*…). Значения секретных переменных
//! окружений — тоже. Шифрование — `Secrets` (AES-256-GCM, ключ в системном хранилище).
//! Во фронт документ уходит расшифрованным: он нужен для отправки запросов.

use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::sync::OnceLock;
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::secrets::Secrets;
use crate::store::JsonStore;

const MAX_REQUESTS: usize = 1000;
const MAX_NAME: usize = 120;
/// Маркер зашифрованного значения внутри черновика.
const ENC_KEY: &str = "$enc";

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SavedRequest {
    pub id: String,
    pub name: String,
    /// Черновик фронта (`RequestDraft`), секретные поля — `{ "$enc": "v1:…" }` на диске.
    pub draft: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub requests: Vec<SavedRequest>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct EnvVar {
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub secret: bool,
    #[serde(default = "yes")]
    pub enabled: bool,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Environment {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub variables: Vec<EnvVar>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CollectionsDoc {
    #[serde(default)]
    pub collections: Vec<Collection>,
    #[serde(default)]
    pub environments: Vec<Environment>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active_environment: Option<String>,
}

fn secret_header() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"(?i)^(authorization|proxy-authorization|cookie|x-api-key|api-key|x-auth-token)$|token|secret|passw|session|apikey")
            .expect("static regex")
    })
}

/// Применить `f` к каждому секретному полю черновика (значение строки на месте).
fn for_each_secret(
    draft: &mut Value,
    f: &mut dyn FnMut(&mut Value) -> AppResult<()>,
) -> AppResult<()> {
    if let Some(auth) = draft.get_mut("auth") {
        for k in ["token", "password"] {
            if let Some(v) = auth.get_mut(k) {
                f(v)?;
            }
        }
    }
    if let Some(headers) = draft.get_mut("headers").and_then(Value::as_array_mut) {
        for h in headers {
            let secret = h
                .get("key")
                .and_then(Value::as_str)
                .is_some_and(|k| secret_header().is_match(k.trim()));
            if secret {
                if let Some(v) = h.get_mut("value") {
                    f(v)?;
                }
            }
        }
    }
    Ok(())
}

fn encrypt_value(secrets: &Secrets, v: &mut Value) -> AppResult<()> {
    if let Some(s) = v.as_str().filter(|s| !s.is_empty()) {
        *v = serde_json::json!({ ENC_KEY: secrets.encrypt(s)? });
    }
    Ok(())
}

fn decrypt_value(secrets: &Secrets, v: &mut Value) -> AppResult<()> {
    if let Some(enc) = v.get(ENC_KEY).and_then(Value::as_str) {
        *v = Value::String(secrets.decrypt(enc)?);
    }
    Ok(())
}

/// Документ для диска: секреты зашифрованы.
pub fn seal(mut doc: CollectionsDoc, secrets: &Secrets) -> AppResult<CollectionsDoc> {
    for c in &mut doc.collections {
        for r in &mut c.requests {
            for_each_secret(&mut r.draft, &mut |v| encrypt_value(secrets, v))?;
        }
    }
    for e in &mut doc.environments {
        for v in e
            .variables
            .iter_mut()
            .filter(|v| v.secret && !v.value.is_empty())
        {
            v.value = format!("{ENC_KEY}:{}", secrets.encrypt(&v.value)?);
        }
    }
    Ok(doc)
}

/// Документ для фронта: секреты расшифрованы. Нерасшифровываемое (другой ключ) — пусто.
pub fn open(mut doc: CollectionsDoc, secrets: &Secrets) -> CollectionsDoc {
    for c in &mut doc.collections {
        for r in &mut c.requests {
            let _ = for_each_secret(&mut r.draft, &mut |v| {
                if decrypt_value(secrets, v).is_err() {
                    *v = Value::String(String::new());
                }
                Ok(())
            });
        }
    }
    for e in &mut doc.environments {
        for v in &mut e.variables {
            if let Some(enc) = v.value.strip_prefix(&format!("{ENC_KEY}:")) {
                v.value = secrets.decrypt(enc).unwrap_or_default();
            }
        }
    }
    doc
}

fn validate(doc: &CollectionsDoc) -> AppResult<()> {
    let bad = |m: String| Err(AppError::new("E_INVALID_INPUT", m));
    let total: usize = doc.collections.iter().map(|c| c.requests.len()).sum();
    if total > MAX_REQUESTS {
        return bad(format!(
            "Слишком много сохранённых запросов (больше {MAX_REQUESTS})"
        ));
    }
    let name_ok = |n: &str| !n.trim().is_empty() && n.chars().count() <= MAX_NAME;
    for c in &doc.collections {
        if c.id.is_empty() || !name_ok(&c.name) {
            return bad("У коллекции должно быть название".into());
        }
        for r in &c.requests {
            if r.id.is_empty() || !name_ok(&r.name) || !r.draft.is_object() {
                return bad(format!("Некорректный запрос в коллекции «{}»", c.name));
            }
        }
    }
    for e in &doc.environments {
        if e.id.is_empty() || !name_ok(&e.name) {
            return bad("У окружения должно быть название".into());
        }
        for v in &e.variables {
            let k = v.key.trim();
            if !k.is_empty()
                && !k
                    .chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.'))
            {
                return bad(format!("Имя переменной «{k}»: только буквы, цифры, _ - ."));
            }
        }
    }
    if let Some(a) = &doc.active_environment {
        if !doc.environments.iter().any(|e| &e.id == a) {
            return bad("Активное окружение не найдено".into());
        }
    }
    Ok(())
}

pub struct HttpCollectionsState {
    store: JsonStore<CollectionsDoc>,
}

impl HttpCollectionsState {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            store: JsonStore::new(path),
        }
    }
}

#[tauri::command]
pub fn httpcol_load(
    state: State<'_, HttpCollectionsState>,
    secrets: State<'_, Secrets>,
) -> CollectionsDoc {
    open(state.store.read(), &secrets)
}

/// Сохранить документ целиком (данных немного, а так нет рассинхронизации частей).
#[tauri::command]
pub fn httpcol_save(
    state: State<'_, HttpCollectionsState>,
    secrets: State<'_, Secrets>,
    query: CollectionsDoc,
) -> AppResult<CollectionsDoc> {
    validate(&query)?;
    let sealed = seal(query.clone(), &secrets)?;
    state.store.update(|d| {
        *d = sealed;
        Ok(())
    })?;
    Ok(query)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc() -> CollectionsDoc {
        CollectionsDoc {
            collections: vec![Collection {
                id: "c1".into(),
                name: "API".into(),
                requests: vec![SavedRequest {
                    id: "r1".into(),
                    name: "Me".into(),
                    draft: json!({
                        "method": "GET", "url": "{{baseUrl}}/me",
                        "headers": [
                            { "id": "h1", "key": "Authorization", "value": "Bearer abc", "enabled": true },
                            { "id": "h2", "key": "X-Trace", "value": "1", "enabled": true },
                            { "id": "h3", "key": "X-Api-Token", "value": "t0k", "enabled": true }
                        ],
                        "auth": { "mode": "basic", "token": "", "username": "admin", "password": "p@ss" }
                    }),
                }],
            }],
            environments: vec![Environment {
                id: "e1".into(),
                name: "Prod".into(),
                variables: vec![
                    EnvVar {
                        key: "baseUrl".into(),
                        value: "https://api.example.com".into(),
                        secret: false,
                        enabled: true,
                    },
                    EnvVar {
                        key: "token".into(),
                        value: "s3cr3t".into(),
                        secret: true,
                        enabled: true,
                    },
                ],
            }],
            active_environment: Some("e1".into()),
        }
    }

    #[test]
    fn secrets_are_sealed_on_disk_and_opened_back() {
        let secrets = Secrets::fixed([7; 32]);
        let sealed = seal(doc(), &secrets).unwrap();
        let text = serde_json::to_string(&sealed).unwrap();
        for leaked in ["Bearer abc", "p@ss", "t0k", "s3cr3t"] {
            assert!(
                !text.contains(leaked),
                "{leaked} must not be stored in plain text"
            );
        }
        assert!(
            text.contains("https://api.example.com"),
            "non-secret values stay readable"
        );
        assert!(text.contains("\"X-Trace\"") && text.contains("\"value\":\"1\""));
        assert_eq!(open(sealed, &secrets), doc());
    }

    #[test]
    fn foreign_key_yields_empty_secrets_not_errors() {
        let sealed = seal(doc(), &Secrets::fixed([7; 32])).unwrap();
        let opened = open(sealed, &Secrets::fixed([8; 32]));
        assert_eq!(opened.environments[0].variables[1].value, "");
        assert_eq!(
            opened.collections[0].requests[0].draft["auth"]["password"],
            ""
        );
        assert_eq!(
            opened.collections[0].requests[0].draft["headers"][1]["value"],
            "1"
        );
    }

    #[test]
    fn validation_rules() {
        assert!(validate(&doc()).is_ok());
        let mut d = doc();
        d.collections[0].name = " ".into();
        assert!(validate(&d).is_err());
        let mut d = doc();
        d.environments[0].variables[0].key = "base url".into();
        assert!(validate(&d).is_err());
        let mut d = doc();
        d.active_environment = Some("nope".into());
        assert!(validate(&d).is_err());
        let mut d = doc();
        d.collections[0].requests[0].draft = json!("str");
        assert!(validate(&d).is_err());
    }
}
