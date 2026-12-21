//! Windows: показать и спрятать окно, глобальная горячая клавиша Ctrl+Alt+F. На других системах функции ничего не делают.

use std::sync::atomic::AtomicBool;

/// Горячая клавиша нажата: вкладка «Поиск» ставит курсор в строку запроса.
pub static FOCUS_SEARCH: AtomicBool = AtomicBool::new(false);

#[cfg(windows)]
mod imp {
    use super::FOCUS_SEARCH;
    use std::sync::atomic::Ordering;
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_ALT, MOD_CONTROL, MOD_NOREPEAT};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetMessageW, PostThreadMessageW, SetForegroundWindow, ShowWindow, MSG, SW_HIDE, SW_RESTORE, SW_SHOW, WM_HOTKEY, WM_QUIT,
    };

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    fn main_window() -> HWND {
        unsafe { FindWindowW(std::ptr::null(), wide("FilePilot").as_ptr()) }
    }

    pub fn show_main_window() {
        let hwnd = main_window();
        if !hwnd.is_null() {
            unsafe {
                ShowWindow(hwnd, SW_SHOW);
                ShowWindow(hwnd, SW_RESTORE);
                SetForegroundWindow(hwnd);
            }
        }
    }

    pub fn hide_main_window() {
        let hwnd = main_window();
        if !hwnd.is_null() {
            unsafe { ShowWindow(hwnd, SW_HIDE) };
        }
    }

    pub struct Hotkey {
        thread: u32,
    }

    impl Hotkey {
        /// Регистрирует Ctrl+Alt+F. None, если клавишу уже занял кто-то другой.
        pub fn register(on_hit: impl Fn() + Send + 'static) -> Option<Hotkey> {
            let (tx, rx) = std::sync::mpsc::channel::<Option<u32>>();
            std::thread::spawn(move || unsafe {
                let ok = RegisterHotKey(std::ptr::null_mut(), 1, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 0x46) != 0;
                let _ = tx.send(ok.then(|| GetCurrentThreadId()));
                if !ok {
                    return;
                }
                let mut msg: MSG = std::mem::zeroed();
                while GetMessageW(&mut msg, std::ptr::null_mut(), 0, 0) > 0 {
                    if msg.message == WM_HOTKEY {
                        FOCUS_SEARCH.store(true, Ordering::Relaxed);
                        on_hit();
                    }
                }
                UnregisterHotKey(std::ptr::null_mut(), 1);
            });
            rx.recv().ok().flatten().map(|thread| Hotkey { thread })
        }
    }

    impl Drop for Hotkey {
        fn drop(&mut self) {
            unsafe { PostThreadMessageW(self.thread, WM_QUIT, 0, 0) };
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub fn show_main_window() {}
    pub fn hide_main_window() {}
    pub struct Hotkey;
    impl Hotkey {
        pub fn register(_on_hit: impl Fn() + Send + 'static) -> Option<Hotkey> {
            None
        }
    }
}

pub use imp::{hide_main_window, show_main_window, Hotkey};
