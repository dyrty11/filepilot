//! Пути, константы и мелкие помощники. Данные лежат там же, где у прежней версии: индекс и настройки переходят без переноса.

use std::path::PathBuf;

pub const APP_NAME: &str = "FilePilot";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const SITE_URL: &str = "https://dyrty11.github.io/project-filepilot.html";
pub const REPO_URL: &str = "https://github.com/dyrty11/filepilot";

/// Папки, в которые индексатор не заходит.
pub const IGNORED_DIRS: &[&str] = &[
    ".git",
    ".hg",
    ".svn",
    "node_modules",
    "__pycache__",
    ".mypy_cache",
    ".pytest_cache",
    ".venv",
    "venv",
    "env",
    "$RECYCLE.BIN",
    "System Volume Information",
    ".cache",
    ".gradle",
    ".idea",
    ".vscode",
];

/// Системные папки в корне диска: при индексации целого диска их пропускаем.
pub const DRIVE_ROOT_SKIP: &[&str] = &[
    "windows",
    "program files",
    "program files (x86)",
    "programdata",
    "$recycle.bin",
    "system volume information",
    "recovery",
    "$windows.~bt",
    "$windows.~ws",
    "windows.old",
    "perflogs",
    "msocache",
    "config.msi",
    "documents and settings",
    "$sysreset",
    "$winreagent",
    "proc",
    "sys",
    "dev",
    "run",
];

/// Шумные папки на любой глубине (кэши приложений): документов там нет.
pub const NOISY_DIRS: &[&str] = &["appdata"];

pub const TEXT_EXTS: &[&str] = &[
    ".txt",
    ".md",
    ".markdown",
    ".rst",
    ".log",
    ".csv",
    ".tsv",
    ".py",
    ".js",
    ".ts",
    ".tsx",
    ".jsx",
    ".json",
    ".yaml",
    ".yml",
    ".toml",
    ".ini",
    ".cfg",
    ".conf",
    ".html",
    ".htm",
    ".css",
    ".scss",
    ".xml",
    ".sql",
    ".c",
    ".h",
    ".cpp",
    ".hpp",
    ".cc",
    ".cs",
    ".java",
    ".kt",
    ".go",
    ".rs",
    ".rb",
    ".php",
    ".sh",
    ".bat",
    ".ps1",
    ".env",
];

pub const MAX_CONTENT_CHARS: usize = 2_000_000;
pub const MAX_CONTENT_FILE_BYTES: u64 = 50 * 1024 * 1024;
pub const MAX_ZIP_MEMBER_BYTES: u64 = 100 * 1024 * 1024;

/// Портативный режим: рядом с exe лежит файл portable.flag.
pub fn exe_dir() -> PathBuf {
    std::env::current_exe().ok().and_then(|p| p.parent().map(|p| p.to_path_buf())).unwrap_or_else(|| PathBuf::from("."))
}

pub fn is_portable() -> bool {
    exe_dir().join("portable.flag").exists()
}

pub fn data_dir() -> PathBuf {
    if let Some(p) = std::env::var_os("FILEPILOT_DATA_DIR") {
        return PathBuf::from(p);
    }
    if is_portable() {
        return exe_dir().join("FilePilotData");
    }
    if cfg!(windows) {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).or_else(home).unwrap_or_else(|| PathBuf::from("."));
        return base.join(APP_NAME);
    }
    if cfg!(target_os = "macos") {
        return home().unwrap_or_default().join("Library").join("Application Support").join(APP_NAME);
    }
    std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).unwrap_or_else(|| home().unwrap_or_default().join(".local").join("share")).join(APP_NAME)
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from)
}

pub fn db_path() -> PathBuf {
    data_dir().join("index.db")
}
pub fn settings_path() -> PathBuf {
    data_dir().join("settings.json")
}
pub fn rules_path() -> PathBuf {
    data_dir().join("rules.json")
}
pub fn ensure_dirs() {
    let _ = std::fs::create_dir_all(data_dir());
}

pub fn human_size(n: u64) -> String {
    const RU: [&str; 5] = ["Б", "КБ", "МБ", "ГБ", "ТБ"];
    const EN: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let units = if crate::i18n::is_en() { EN } else { RU };
    let mut x = n as f64;
    for (i, u) in units.iter().enumerate() {
        if x < 1024.0 || i == units.len() - 1 {
            return if i == 0 { format!("{} {u}", x as u64) } else { format!("{x:.1} {u}") };
        }
        x /= 1024.0;
    }
    unreachable!()
}

/// Время файла «ГГГГ-ММ-ДД чч:мм» по UTC-секундам (без часовых поясов: нужен только вид).
pub fn format_time(ts: f64) -> String {
    if ts <= 0.0 {
        return String::new();
    }
    let secs = ts as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let (y, m, d) = civil(days);
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}", rem / 3600, rem % 3600 / 60)
}

fn civil(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = z.div_euclid(146097);
    let doe = z.rem_euclid(146097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub fn now() -> f64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(human_size(10), "10 Б");
        assert_eq!(human_size(2048), "2.0 КБ");
        assert_eq!(human_size(5 * 1024 * 1024 * 1024), "5.0 ГБ");
    }

    #[test]
    fn time_format() {
        assert_eq!(format_time(0.0), "");
        assert_eq!(format_time(1_700_000_000.0), "2023-11-14 22:13");
    }
}
