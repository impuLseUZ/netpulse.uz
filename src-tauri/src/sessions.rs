//! Реестры активных долгих операций по `sessionId` (генерирует фронт).
//!
//! `CancelRegistry` — флаги отмены для операций, которые живут внутри вызова
//! команды (сканеры, поиск поддоменов): аналог `activeScans` из исходника.
//! `TaskRegistry` — фоновые задачи без естественного конца (непрерывный ping,
//! мониторинг трассы): остановка = отмена задачи.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use tauri::async_runtime::JoinHandle;

#[derive(Default)]
pub struct CancelRegistry {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}

impl CancelRegistry {
    /// Регистрирует сессию и возвращает её флаг отмены.
    pub fn begin(&self, session_id: &str) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = self.active.lock() {
            m.insert(session_id.to_string(), flag.clone());
        }
        flag
    }

    /// Снимает сессию, только если флаг всё ещё её (повторный start с тем же id не трогаем).
    pub fn end(&self, session_id: &str, flag: &Arc<AtomicBool>) {
        if let Ok(mut m) = self.active.lock() {
            if m.get(session_id).is_some_and(|f| Arc::ptr_eq(f, flag)) {
                m.remove(session_id);
            }
        }
    }

    pub fn cancel(&self, session_id: &str) {
        if let Ok(m) = self.active.lock() {
            if let Some(f) = m.get(session_id) {
                f.store(true, Ordering::Relaxed);
            }
        }
    }
}

/// Фоновая задача + флаг (флаг нужен, чтобы задача корректно вышла между await).
pub struct Task {
    pub cancelled: Arc<AtomicBool>,
    pub handle: Option<JoinHandle<()>>,
}

#[derive(Default)]
pub struct TaskRegistry {
    tasks: Mutex<HashMap<String, Task>>,
}

impl TaskRegistry {
    /// Новая запись сессии (предыдущая с тем же id останавливается).
    pub fn begin(&self, session_id: &str) -> Arc<AtomicBool> {
        self.stop(session_id);
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut m) = self.tasks.lock() {
            m.insert(
                session_id.to_string(),
                Task {
                    cancelled: flag.clone(),
                    handle: None,
                },
            );
        }
        flag
    }

    /// Привязывает фоновую задачу; если сессию уже остановили — сразу отменяет её.
    pub fn attach(&self, session_id: &str, flag: &Arc<AtomicBool>, handle: JoinHandle<()>) {
        if let Ok(mut m) = self.tasks.lock() {
            if let Some(t) = m
                .get_mut(session_id)
                .filter(|t| Arc::ptr_eq(&t.cancelled, flag))
            {
                t.handle = Some(handle);
                return;
            }
        }
        handle.abort();
    }

    pub fn stop(&self, session_id: &str) {
        let task = self
            .tasks
            .lock()
            .ok()
            .and_then(|mut m| m.remove(session_id));
        if let Some(t) = task {
            t.cancelled.store(true, Ordering::Relaxed);
            if let Some(h) = t.handle {
                h.abort();
            }
        }
    }

    /// Убирает запись, если задача завершилась сама (без stop).
    pub fn finish(&self, session_id: &str, flag: &Arc<AtomicBool>) {
        if let Ok(mut m) = self.tasks.lock() {
            if m.get(session_id)
                .is_some_and(|t| Arc::ptr_eq(&t.cancelled, flag))
            {
                m.remove(session_id);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_registry_respects_reused_ids() {
        let r = CancelRegistry::default();
        let a = r.begin("s");
        let b = r.begin("s");
        r.end("s", &a); // старый флаг не снимает новую сессию
        r.cancel("s");
        assert!(b.load(Ordering::Relaxed));
        assert!(!a.load(Ordering::Relaxed));
    }

    #[test]
    fn task_registry_stop_sets_flag() {
        let r = TaskRegistry::default();
        let f = r.begin("t");
        r.stop("t");
        assert!(f.load(Ordering::Relaxed));
        // повторный stop — no-op
        r.stop("t");
    }
}
