//! Шифрование секретов (SSH-пароли, приватные ключи) — замена Electron `safeStorage`.
//!
//! Схема та же, что у safeStorage/Chromium OSCrypt: в системном хранилище
//! (Windows Credential Manager / macOS Keychain / Secret Service на Linux, crate
//! `keyring`) лежит один случайный 256-битный мастер-ключ, а сами секреты
//! шифруются им (AES-256-GCM) и хранятся в JSON-файлах приложения.
//!
//! Почему не класть секреты прямо в keyring: Credential Manager ограничивает запись
//! 2560 байтами, а приватный RSA-4096 в формате OpenSSH весит ~3,4 КБ.
//!
//! Отличие от исходника: при недоступном safeStorage Electron-версия сохраняла
//! секреты ОТКРЫТЫМ ТЕКСТОМ. Здесь в этом случае возвращается ошибка — открытый
//! текст на диск не пишется никогда (критерий приёмки из ТЗ).
//!
//! Секреты не логируются: в ошибках только тип проблемы, без содержимого.

use std::sync::Mutex;

use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;

use crate::error::{AppError, AppResult};

const SERVICE: &str = "com.netpulse.desktop";
const ACCOUNT: &str = "secrets-master-key";
const PREFIX: &str = "v1:";
const NONCE_LEN: usize = 12;

enum KeySource {
    /// Мастер-ключ в системном хранилище (боевой режим).
    Keyring,
    /// Фиксированный ключ — только тесты: они не должны трогать хранилище ОС.
    #[cfg(test)]
    Fixed([u8; 32]),
}

pub struct Secrets {
    source: KeySource,
    cache: Mutex<Option<[u8; 32]>>,
}

fn store_error(e: impl std::fmt::Display) -> AppError {
    AppError::new(
        "E_SECRET_STORE",
        format!("Системное хранилище секретов недоступно: {e}"),
    )
}

impl Secrets {
    pub fn keyring() -> Self {
        Self {
            source: KeySource::Keyring,
            cache: Mutex::new(None),
        }
    }

    #[cfg(test)]
    pub fn fixed(key: [u8; 32]) -> Self {
        Self {
            source: KeySource::Fixed(key),
            cache: Mutex::new(None),
        }
    }

    fn master_key(&self) -> AppResult<[u8; 32]> {
        if let Some(k) = self.cache.lock().ok().and_then(|c| *c) {
            return Ok(k);
        }
        let key = match &self.source {
            #[cfg(test)]
            KeySource::Fixed(k) => *k,
            KeySource::Keyring => load_or_create_keyring_key()?,
        };
        if let Ok(mut c) = self.cache.lock() {
            *c = Some(key);
        }
        Ok(key)
    }

    /// Открытый текст → `v1:` + base64(nonce ‖ ciphertext+tag).
    pub fn encrypt(&self, plain: &str) -> AppResult<String> {
        let key = self.master_key()?;
        let cipher =
            Aes256Gcm::new_from_slice(&key).map_err(|_| AppError::internal("bad key length"))?;
        let mut nonce = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce).map_err(|e| AppError::internal(format!("RNG: {e}")))?;
        let ct = cipher
            .encrypt(Nonce::from_slice(&nonce), plain.as_bytes())
            .map_err(|_| AppError::internal("encryption failed"))?;
        let mut blob = nonce.to_vec();
        blob.extend_from_slice(&ct);
        Ok(format!("{PREFIX}{}", B64.encode(blob)))
    }

    pub fn decrypt(&self, stored: &str) -> AppResult<String> {
        let bad = || {
            AppError::new(
                "E_SECRET_DECRYPT",
                "Не удалось расшифровать сохранённый секрет",
            )
        };
        let b64 = stored.strip_prefix(PREFIX).ok_or_else(bad)?;
        let blob = B64.decode(b64).map_err(|_| bad())?;
        if blob.len() <= NONCE_LEN {
            return Err(bad());
        }
        let (nonce, ct) = blob.split_at(NONCE_LEN);
        let key = self.master_key()?;
        let cipher = Aes256Gcm::new_from_slice(&key).map_err(|_| bad())?;
        let plain = cipher
            .decrypt(Nonce::from_slice(nonce), ct)
            .map_err(|_| bad())?;
        String::from_utf8(plain).map_err(|_| bad())
    }
}

fn load_or_create_keyring_key() -> AppResult<[u8; 32]> {
    let entry = keyring::Entry::new(SERVICE, ACCOUNT).map_err(store_error)?;
    match entry.get_secret() {
        Ok(bytes) => bytes.try_into().map_err(|_| {
            AppError::new(
                "E_SECRET_STORE",
                "Мастер-ключ в системном хранилище повреждён",
            )
        }),
        Err(keyring::Error::NoEntry) => {
            let mut key = [0u8; 32];
            getrandom::fill(&mut key).map_err(|e| AppError::internal(format!("RNG: {e}")))?;
            entry.set_secret(&key).map_err(store_error)?;
            Ok(key)
        }
        Err(e) => Err(store_error(e)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_and_no_plaintext() {
        let s = Secrets::fixed([7; 32]);
        let enc = s.encrypt("p@ssw0rd-секрет").unwrap();
        assert!(enc.starts_with("v1:"));
        assert!(!enc.contains("p@ssw0rd"));
        assert_eq!(s.decrypt(&enc).unwrap(), "p@ssw0rd-секрет");
        // Каждый раз новый nonce.
        assert_ne!(enc, s.encrypt("p@ssw0rd-секрет").unwrap());
    }

    #[test]
    fn wrong_key_or_tampering_fails() {
        let enc = Secrets::fixed([1; 32]).encrypt("x").unwrap();
        assert_eq!(
            Secrets::fixed([2; 32]).decrypt(&enc).unwrap_err().code,
            "E_SECRET_DECRYPT"
        );
        let mut bytes = enc.into_bytes();
        let last = bytes.len() - 2;
        bytes[last] = if bytes[last] == b'A' { b'B' } else { b'A' };
        let tampered = String::from_utf8(bytes).unwrap();
        assert!(Secrets::fixed([1; 32]).decrypt(&tampered).is_err());
        assert!(Secrets::fixed([1; 32]).decrypt("plaintext").is_err());
    }

    #[test]
    fn large_private_key_fits() {
        let big = "k".repeat(16 * 1024);
        let s = Secrets::fixed([9; 32]);
        assert_eq!(s.decrypt(&s.encrypt(&big).unwrap()).unwrap(), big);
    }
}
