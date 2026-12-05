//! Простое JSON-хранилище в каталоге данных приложения (замена electron-store).
//! Запись атомарная: временный файл + rename. Чтение-изменение-запись под мьютексом.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde::de::DeserializeOwned;
use serde::Serialize;

use crate::error::AppResult;

pub struct JsonStore<T> {
    path: PathBuf,
    lock: Mutex<()>,
    _marker: std::marker::PhantomData<fn() -> T>,
}

impl<T: Serialize + DeserializeOwned + Default> JsonStore<T> {
    pub fn new(path: PathBuf) -> Self {
        Self {
            path,
            lock: Mutex::new(()),
            _marker: std::marker::PhantomData,
        }
    }

    /// Нет файла или он битый — значение по умолчанию (как defaults у electron-store).
    fn read_unlocked(&self) -> T {
        fs::read(&self.path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub fn read(&self) -> T {
        let _g = self.lock.lock();
        self.read_unlocked()
    }

    /// Атомарно изменить содержимое; возвращает результат замыкания.
    pub fn update<R>(&self, f: impl FnOnce(&mut T) -> AppResult<R>) -> AppResult<R> {
        let _g = self.lock.lock();
        let mut value = self.read_unlocked();
        let out = f(&mut value)?;
        write_atomic(&self.path, &value)?;
        Ok(out)
    }
}

fn write_atomic<T: Serialize>(path: &Path, value: &T) -> AppResult<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(value)?)?;
    fs::rename(&tmp, path)?;
    Ok(())
}
