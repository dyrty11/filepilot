//! Связь с системой: открыть файл, показать в Проводнике, выбрать папку и файл.

use std::path::Path;

pub fn open(path: &str) {
    let _ = opener::open(path);
}

#[cfg(windows)]
pub fn reveal(path: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("explorer").raw_arg(format!("/select,\"{}\"", path.replace('/', "\\"))).spawn();
}

#[cfg(not(windows))]
pub fn reveal(path: &str) {
    if let Some(parent) = Path::new(path).parent() {
        let _ = opener::open(parent);
    }
}

#[cfg(windows)]
pub fn pick_folder() -> Option<String> {
    rfd::FileDialog::new().pick_folder().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
pub fn pick_folder() -> Option<String> {
    None
}

/// Куда сохранить таблицу CSV. Без системного окна (не Windows) кладём в домашнюю папку.
#[cfg(windows)]
pub fn save_csv(default_name: &str) -> Option<String> {
    rfd::FileDialog::new().set_file_name(default_name).add_filter("CSV", &["csv"]).save_file().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(not(windows))]
pub fn save_csv(default_name: &str) -> Option<String> {
    let home = std::env::var_os("HOME").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    Some(home.join(default_name).to_string_lossy().into_owned())
}
