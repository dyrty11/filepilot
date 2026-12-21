//! Фоновые задачи: индексация, поиск дубликатов, карта диска, правила. Окно только читает их состояние.

use eframe::egui;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct St<T> {
    pub running: bool,
    pub done: u64,
    pub total: u64,
    pub note: String,
    pub result: Option<T>,
}

pub struct Job<T> {
    pub st: Arc<Mutex<St<T>>>,
    pub cancel: Arc<AtomicBool>,
}

impl<T> Default for Job<T> {
    fn default() -> Self {
        Job { st: Arc::new(Mutex::new(St { running: false, done: 0, total: 0, note: String::new(), result: None })), cancel: Arc::new(AtomicBool::new(false)) }
    }
}

impl<T: Send + 'static> Job<T> {
    pub fn running(&self) -> bool {
        self.st.lock().map(|s| s.running).unwrap_or(false)
    }

    pub fn progress(&self) -> (u64, u64, String) {
        self.st.lock().map(|s| (s.done, s.total, s.note.clone())).unwrap_or_default()
    }

    pub fn take(&self) -> Option<T> {
        self.st.lock().ok().and_then(|mut s| s.result.take())
    }

    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    /// Запускает работу в отдельном потоке. `f` получает флаг отмены и функцию отчёта о ходе.
    pub fn start<F>(&self, ctx: &egui::Context, f: F)
    where
        F: FnOnce(&AtomicBool, &mut dyn FnMut(u64, u64, &str)) -> T + Send + 'static,
    {
        if self.running() {
            return;
        }
        self.cancel.store(false, Ordering::Relaxed);
        if let Ok(mut s) = self.st.lock() {
            *s = St { running: true, done: 0, total: 0, note: String::new(), result: None };
        }
        let (st, cancel, ctx) = (self.st.clone(), self.cancel.clone(), ctx.clone());
        std::thread::spawn(move || {
            let (st2, ctx2) = (st.clone(), ctx.clone());
            let mut report = move |d: u64, t: u64, n: &str| {
                if let Ok(mut s) = st2.lock() {
                    s.done = d;
                    s.total = t;
                    s.note = n.to_string();
                }
                ctx2.request_repaint();
            };
            let r = f(&cancel, &mut report);
            if let Ok(mut s) = st.lock() {
                s.running = false;
                s.result = Some(r);
            }
            ctx.request_repaint();
        });
    }
}
