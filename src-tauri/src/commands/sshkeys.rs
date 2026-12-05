//! Менеджер SSH-ключей — порт `services/sshkeys.ts`.
//!
//! Генерация и разбор — через `ssh-key`/`russh::keys`, тот же стек, что и для самих
//! SSH-соединений (в исходнике по той же причине использовался `ssh2.utils`): формат
//! приватного ключа гарантированно совместим, публичный ключ и fingerprint выводятся
//! из него же. Хранение — `ssh-keys.json`, приватный ключ зашифрован (`secrets.rs`).
//! Приватный ключ уходит во фронт только по явному запросу экспорта.

use serde::{Deserialize, Serialize};
use ssh_key::getrandom::SysRng;
use ssh_key::private::{KeypairData, RsaKeypair};
use ssh_key::rand_core::UnwrapErr;
use ssh_key::{Algorithm, HashAlg, LineEnding, PrivateKey};
use tauri::State;

use crate::error::{AppError, AppResult};
use crate::secrets::Secrets;
use crate::store::JsonStore;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SshKeyType {
    Ed25519,
    Rsa,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyMeta {
    pub id: String,
    pub label: String,
    #[serde(rename = "type")]
    pub kind: SshKeyType,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub bits: Option<u32>,
    pub public_key: String,
    pub fingerprint: String,
    pub created_at: u64,
    pub has_passphrase: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StoredKey {
    #[serde(flatten)]
    meta: SshKeyMeta,
    /// Зашифрованный приватный ключ (`secrets::encrypt`).
    private_key_enc: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyGenerateQuery {
    pub label: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub bits: Option<u32>,
    pub passphrase: Option<String>,
    pub comment: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyImportQuery {
    pub label: String,
    pub private_key: String,
    pub passphrase: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct IdArg {
    pub id: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshKeyExportResult {
    pub private_key: String,
    pub has_passphrase: bool,
}

pub struct SshKeysState {
    store: JsonStore<Vec<StoredKey>>,
}

impl SshKeysState {
    pub fn new(path: std::path::PathBuf) -> Self {
        Self {
            store: JsonStore::new(path),
        }
    }
}

fn new_id() -> String {
    let mut b = [0u8; 16];
    let _ = getrandom::fill(&mut b);
    // UUID v4, как crypto.randomUUID().
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    format!(
        "{}-{}-{}-{}-{}",
        &h[0..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..32]
    )
}

fn invalid(msg: impl Into<String>) -> AppError {
    AppError::new("E_INVALID_INPUT", msg)
}

fn key_error(e: impl std::fmt::Display) -> AppError {
    AppError::new("E_SSH_KEY", format!("{e}"))
}

/// Сгенерированный ключ: (метаданные без id/даты, приватный ключ в OpenSSH-формате).
struct Generated {
    public_key: String,
    fingerprint: String,
    private_openssh: String,
}

fn generate(
    kind: SshKeyType,
    bits: u32,
    comment: &str,
    passphrase: Option<&str>,
) -> AppResult<Generated> {
    let mut rng = UnwrapErr(SysRng);
    let mut key = match kind {
        SshKeyType::Ed25519 => {
            PrivateKey::random(&mut rng, Algorithm::Ed25519).map_err(key_error)?
        }
        SshKeyType::Rsa => {
            let kp = RsaKeypair::random(&mut rng, bits as usize).map_err(key_error)?;
            PrivateKey::new(KeypairData::from(kp), comment).map_err(key_error)?
        }
    };
    key.set_comment(comment);
    let public_key = key.public_key().to_openssh().map_err(key_error)?;
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    // С паролем — как в исходнике: aes256-ctr + bcrypt-pbkdf (16 раундов).
    let private_openssh = match passphrase {
        Some(p) => key
            .encrypt(&mut SysRng, p)
            .map_err(key_error)?
            .to_openssh(LineEnding::LF),
        None => key.to_openssh(LineEnding::LF),
    }
    .map_err(key_error)?
    .to_string();
    Ok(Generated {
        public_key,
        fingerprint,
        private_openssh,
    })
}

/// Разбор импортируемого ключа: OpenSSH, PKCS#1/PKCS#8 PEM, PuTTY PPK.
fn parse_import(raw: &str, passphrase: Option<&str>) -> AppResult<(SshKeyType, String, String)> {
    let key = russh::keys::decode_secret_key(raw, passphrase).map_err(|e| {
        AppError::new(
            "E_SSH_KEY",
            format!("Не удалось прочитать приватный ключ (формат или пароль): {e}"),
        )
    })?;
    // Как в исходнике: всё, что содержит "rsa", — RSA, остальное помечается ed25519.
    let kind = if key.algorithm().as_str().contains("rsa") {
        SshKeyType::Rsa
    } else {
        SshKeyType::Ed25519
    };
    let public_key = key.public_key().to_openssh().map_err(key_error)?;
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    Ok((kind, public_key, fingerprint))
}

fn now_ms() -> u64 {
    super::ping::now_ms()
}

#[tauri::command]
pub fn sshkeys_list(state: State<'_, SshKeysState>) -> Vec<SshKeyMeta> {
    let mut keys: Vec<SshKeyMeta> = state.store.read().into_iter().map(|k| k.meta).collect();
    keys.sort_by_key(|k| std::cmp::Reverse(k.created_at));
    keys
}

#[tauri::command]
pub async fn sshkeys_generate(
    state: State<'_, SshKeysState>,
    secrets: State<'_, Secrets>,
    query: SshKeyGenerateQuery,
) -> AppResult<SshKeyMeta> {
    let label = query.label.trim().to_string();
    if label.is_empty() {
        return Err(invalid("Пустое название ключа"));
    }
    let kind = match query.kind.as_str() {
        "ed25519" => SshKeyType::Ed25519,
        "rsa" => SshKeyType::Rsa,
        _ => return Err(invalid("Неизвестный тип ключа")),
    };
    let bits = query.bits.unwrap_or(4096);
    if kind == SshKeyType::Rsa && ![2048, 3072, 4096].contains(&bits) {
        return Err(invalid("RSA: допустимая длина — 2048, 3072 или 4096 бит"));
    }
    let comment = query
        .comment
        .as_deref()
        .map(str::trim)
        .filter(|c| !c.is_empty())
        .unwrap_or(&label)
        .to_string();
    let passphrase = query.passphrase.filter(|p| !p.is_empty());

    // RSA-генерация — секунды CPU: не держим асинхронный рантайм.
    let pp = passphrase.clone();
    let generated =
        tauri::async_runtime::spawn_blocking(move || generate(kind, bits, &comment, pp.as_deref()))
            .await
            .map_err(|e| AppError::internal(e.to_string()))??;

    let meta = SshKeyMeta {
        id: new_id(),
        label,
        kind,
        bits: (kind == SshKeyType::Rsa).then_some(bits),
        public_key: generated.public_key,
        fingerprint: generated.fingerprint,
        created_at: now_ms(),
        has_passphrase: passphrase.is_some(),
    };
    let private_key_enc = secrets.encrypt(&generated.private_openssh)?;
    let stored = StoredKey {
        meta: meta.clone(),
        private_key_enc,
    };
    state.store.update(|keys| {
        keys.push(stored);
        Ok(())
    })?;
    Ok(meta)
}

#[tauri::command]
pub fn sshkeys_import(
    state: State<'_, SshKeysState>,
    secrets: State<'_, Secrets>,
    query: SshKeyImportQuery,
) -> AppResult<SshKeyMeta> {
    let label = query.label.trim().to_string();
    if label.is_empty() {
        return Err(invalid("Пустое название ключа"));
    }
    let raw = query.private_key.trim().to_string();
    if raw.is_empty() {
        return Err(invalid("Пустой приватный ключ"));
    }
    let passphrase = query.passphrase.filter(|p| !p.is_empty());
    let (kind, public_key, fingerprint) = parse_import(&raw, passphrase.as_deref())?;
    let meta = SshKeyMeta {
        id: new_id(),
        label,
        kind,
        // Размер RSA для импортированного ключа не вычисляется — как в исходнике.
        bits: None,
        public_key,
        fingerprint,
        created_at: now_ms(),
        has_passphrase: passphrase.is_some(),
    };
    // Храним как есть (с исходным шифрованием ключа, если было) — passphrase выше
    // нужна только чтобы вывести публичный ключ и fingerprint.
    let stored = StoredKey {
        meta: meta.clone(),
        private_key_enc: secrets.encrypt(&raw)?,
    };
    state.store.update(|keys| {
        keys.push(stored);
        Ok(())
    })?;
    Ok(meta)
}

#[tauri::command]
pub fn sshkeys_delete(state: State<'_, SshKeysState>, query: IdArg) -> AppResult<()> {
    state.store.update(|keys| {
        keys.retain(|k| k.meta.id != query.id);
        Ok(())
    })
}

#[tauri::command]
pub fn sshkeys_export(
    state: State<'_, SshKeysState>,
    secrets: State<'_, Secrets>,
    query: IdArg,
) -> AppResult<SshKeyExportResult> {
    let key = state
        .store
        .read()
        .into_iter()
        .find(|k| k.meta.id == query.id)
        .ok_or_else(|| AppError::new("E_NOT_FOUND", "Ключ не найден"))?;
    Ok(SshKeyExportResult {
        private_key: secrets.decrypt(&key.private_key_enc)?,
        has_passphrase: key.meta.has_passphrase,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ed25519_generation_and_roundtrip_import() {
        let g = generate(SshKeyType::Ed25519, 0, "me@netpulse", None).unwrap();
        assert!(
            g.public_key.starts_with("ssh-ed25519 AAAA") && g.public_key.ends_with(" me@netpulse")
        );
        assert!(g.fingerprint.starts_with("SHA256:") && !g.fingerprint.ends_with('='));
        assert!(g
            .private_openssh
            .starts_with("-----BEGIN OPENSSH PRIVATE KEY-----"));
        let (kind, public, fp) = parse_import(&g.private_openssh, None).unwrap();
        assert_eq!(
            (kind, public, fp),
            (SshKeyType::Ed25519, g.public_key, g.fingerprint)
        );
    }

    #[test]
    fn encrypted_key_needs_passphrase() {
        let g = generate(SshKeyType::Ed25519, 0, "c", Some("secret")).unwrap();
        assert!(parse_import(&g.private_openssh, None).is_err());
        assert!(parse_import(&g.private_openssh, Some("wrong")).is_err());
        let (_, public, _) = parse_import(&g.private_openssh, Some("secret")).unwrap();
        assert_eq!(public, g.public_key);
    }

    #[test]
    fn rsa_generation() {
        let g = generate(SshKeyType::Rsa, 2048, "rsa-test", None).unwrap();
        assert!(g.public_key.starts_with("ssh-rsa AAAA"));
        let (kind, ..) = parse_import(&g.private_openssh, None).unwrap();
        assert_eq!(kind, SshKeyType::Rsa);
    }

    #[test]
    fn garbage_is_rejected() {
        assert_eq!(
            parse_import("not a key", None).unwrap_err().code,
            "E_SSH_KEY"
        );
    }

    #[test]
    fn uuid_shape() {
        let id = new_id();
        assert_eq!(id.len(), 36);
        assert_eq!(&id[14..15], "4");
    }
}
