//! fp.exe: консольные команды FilePilot (поиск, индексация, дубликаты) без окна.

use filepilot::{cli, config, db::Db, settings::Settings};
use std::io::Write;

#[cfg(windows)]
fn utf8_console() {
    extern "system" {
        fn SetConsoleOutputCP(id: u32) -> i32;
    }
    // SAFETY: простой вызов Windows API без указателей.
    unsafe {
        SetConsoleOutputCP(65001);
    }
}
#[cfg(not(windows))]
fn utf8_console() {}

fn main() {
    utf8_console();
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || matches!(args[0].as_str(), "help" | "-h" | "--help") {
        print!("{}", cli::HELP);
        return;
    }
    config::ensure_dirs();
    let mut db = match Db::open_default() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("Ошибка: не открыть индекс: {e}");
            std::process::exit(1);
        }
    };
    let mut settings = Settings::load();
    let mut changed = false;
    let (stdout, stderr) = (std::io::stdout(), std::io::stderr());
    let code = cli::run(&args, &mut db, &mut settings, &mut changed, &mut stdout.lock(), &mut stderr.lock());
    if changed {
        if let Err(e) = settings.save() {
            eprintln!("Ошибка: не сохранить настройки: {e}");
            std::process::exit(1);
        }
    }
    let _ = std::io::stdout().flush();
    std::process::exit(code);
}
