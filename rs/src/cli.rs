//! Консольные команды: тот же индекс и поиск, что в окне, без окна. Логика здесь, чтобы её можно было проверить тестами;
//! `src/bin/cli.rs` только подставляет настоящие файлы и вывод.

use crate::config::{format_time, human_size};
use crate::db::Db;
use crate::search::{self, Filters, HL_END, HL_START};
use crate::settings::{norm_folder, Settings};
use crate::{duplicates, indexer};
use serde_json::json;
use std::io::Write;
use std::sync::atomic::AtomicBool;

pub const HELP: &str = "FilePilot в консоли (fp.exe). Тот же индекс, что и в окне программы.

  fp search ЗАПРОС [--ext pdf,docx] [--in ПАПКА] [--limit N] [--json]
        поиск по содержимому; в ЗАПРОС работают ext: in: name: older: newer: bigger: smaller:
  fp index [ПАПКА...]       индексация; без папок берутся папки из настроек
  fp folders [add|remove ПАПКА]
        список папок индекса, добавить или убрать папку
  fp stats                  сколько файлов в индексе и размер базы
  fp dups [--min-kb N] [--any-ext] [--csv ФАЙЛ]
        повторяющиеся файлы (ничего не удаляет, удаление только в окне, в корзину)
  fp optimize               сжать индекс
  fp help                   эта справка
";

/// Результат разбора: слова без флагов и значения флагов.
struct Args {
    words: Vec<String>,
    flags: Vec<(String, Option<String>)>,
}

const WITH_VALUE: [&str; 6] = ["--ext", "--in", "--limit", "--min-kb", "--csv", "--name"];

fn parse(args: &[String]) -> Result<Args, String> {
    let mut words = Vec::new();
    let mut flags = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        if a.starts_with("--") {
            if WITH_VALUE.contains(&a.as_str()) {
                let v = it.next().ok_or_else(|| format!("после {a} нужно значение"))?;
                flags.push((a.clone(), Some(v.clone())));
            } else if a == "--json" || a == "--any-ext" {
                flags.push((a.clone(), None));
            } else {
                return Err(format!("неизвестный флаг {a}"));
            }
        } else {
            words.push(a.clone());
        }
    }
    Ok(Args { words, flags })
}

impl Args {
    fn value(&self, name: &str) -> Option<&str> {
        self.flags.iter().find(|(n, _)| n == name).and_then(|(_, v)| v.as_deref())
    }
    fn has(&self, name: &str) -> bool {
        self.flags.iter().any(|(n, _)| n == name)
    }
    fn number(&self, name: &str) -> Result<Option<u64>, String> {
        match self.value(name) {
            None => Ok(None),
            Some(v) => v.trim().parse::<u64>().map(Some).map_err(|_| format!("{name}: нужно целое число, а не «{v}»")),
        }
    }
}

fn plain(snippet: &str) -> String {
    snippet.replace([HL_START, HL_END], "").split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Выполняет команду. Возвращает код выхода: 0 — успех, 1 — ошибка в параметрах или работе, 2 — ничего не найдено.
/// `settings_changed` ставится, если настройки нужно сохранить.
pub fn run(args: &[String], db: &mut Db, settings: &mut Settings, settings_changed: &mut bool, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    let Some((cmd, rest)) = args.split_first() else {
        let _ = write!(out, "{HELP}");
        return 0;
    };
    let a = match parse(rest) {
        Ok(a) => a,
        Err(e) => {
            let _ = writeln!(err, "Ошибка: {e}");
            return 1;
        }
    };
    if db.needs_rebuild && matches!(cmd.as_str(), "search" | "dups" | "optimize") {
        let _ = writeln!(err, "Индекс сделан старой версией, перестраиваю поиск (один раз, файлы заново не читаются)…");
        if let Err(e) = db.rebuild_fts(&mut |_, _| {}) {
            let _ = writeln!(err, "Ошибка: {e}");
            return 1;
        }
    }
    let result = match cmd.as_str() {
        "help" | "-h" | "--help" | "справка" => {
            let _ = write!(out, "{HELP}");
            Ok(0)
        }
        "stats" => stats(db, settings, out),
        "folders" => folders(&a, settings, settings_changed, out),
        "index" => index(&a, db, settings, out, err),
        "search" => find(&a, db, out),
        "dups" => dups(&a, db, out, err),
        "optimize" => optimize(db, out),
        other => Err(format!("неизвестная команда «{other}». Список команд: fp help")),
    };
    match result {
        Ok(code) => code,
        Err(e) => {
            let _ = writeln!(err, "Ошибка: {e}");
            1
        }
    }
}

fn stats(db: &Db, s: &Settings, out: &mut dyn Write) -> Result<i32, String> {
    let st = db.stats();
    let _ = writeln!(out, "Файлов в индексе: {}", st.files);
    let _ = writeln!(out, "Их общий размер: {}", human_size(st.bytes));
    let _ = writeln!(out, "Размер индекса: {}", human_size(st.db_bytes));
    let _ = writeln!(out, "Папок в настройках: {}", s.folders.len());
    Ok(0)
}

fn folders(a: &Args, s: &mut Settings, changed: &mut bool, out: &mut dyn Write) -> Result<i32, String> {
    match a.words.first().map(String::as_str) {
        None | Some("list") => {
            if s.folders.is_empty() {
                let _ = writeln!(out, "Папок нет. Добавь: fp folders add ПАПКА");
            }
            for f in &s.folders {
                let _ = writeln!(out, "{f}");
            }
        }
        Some("add") => {
            let f = a.words.get(1).ok_or("укажи папку: fp folders add ПАПКА")?;
            if !std::path::Path::new(f).is_dir() {
                return Err(format!("«{f}» не папка или её нет"));
            }
            let f = norm_folder(f);
            if s.add_folder(&f) {
                *changed = true;
                let _ = writeln!(out, "Добавлена: {f}");
            } else {
                let _ = writeln!(out, "Уже есть: {f}");
            }
        }
        Some("remove") => {
            let f = a.words.get(1).ok_or("укажи папку: fp folders remove ПАПКА")?;
            let f = norm_folder(f);
            if s.remove_folder(&f) {
                *changed = true;
                let _ = writeln!(out, "Убрана: {f} (уже проиндексированные файлы останутся в индексе до очистки)");
            } else {
                let _ = writeln!(out, "Такой папки в списке нет: {f}");
            }
        }
        Some(x) => return Err(format!("folders: неизвестное действие «{x}», есть add и remove")),
    }
    Ok(0)
}

fn index(a: &Args, db: &mut Db, s: &Settings, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let list: Vec<String> = if a.words.is_empty() { s.folders.clone() } else { a.words.iter().map(|w| norm_folder(w)).collect() };
    if list.is_empty() {
        return Err("нет папок: укажи их после index или добавь через fp folders add".into());
    }
    for f in &list {
        if !std::path::Path::new(f).is_dir() {
            return Err(format!("«{f}» не папка или её нет"));
        }
    }
    let cancel = AtomicBool::new(false);
    let mut last = 0u64;
    let st = indexer::index_folders(db, &list, &s.exclude, &cancel, &mut |seen, _, _| {
        if seen >= last + 2000 {
            last = seen;
            let _ = write!(err, "\rПросмотрено файлов: {seen}");
            let _ = err.flush();
        }
    })
    .map_err(|e| e.to_string())?;
    if last > 0 {
        let _ = writeln!(err);
    }
    let _ = writeln!(
        out,
        "Готово. Всего {}, новых {}, обновлено {}, без изменений {}, убрано {}, с ошибками {}",
        st.total, st.added, st.updated, st.skipped, st.removed, st.errors
    );
    Ok(0)
}

fn find(a: &Args, db: &Db, out: &mut dyn Write) -> Result<i32, String> {
    let query = a.words.join(" ");
    let mut f = Filters::default();
    if let Some(e) = a.value("--ext") {
        f.exts = search::parse_exts(e);
    }
    if let Some(d) = a.value("--in") {
        f.folder = Some(d.to_string());
    }
    if let Some(n) = a.value("--name") {
        f.name = Some(n.to_string());
    }
    let limit = a.number("--limit")?.unwrap_or(20).clamp(1, 1000) as usize;
    if query.trim().is_empty() && !f.active() {
        return Err("пустой запрос. Пример: fp search договор --ext pdf".into());
    }
    let hits = search::search(db, &query, &f, limit);
    if a.has("--json") {
        let rows: Vec<_> =
            hits.iter().map(|h| json!({"path": h.path, "name": h.name, "size": h.size, "mtime": h.mtime, "snippet": plain(&h.snippet)})).collect();
        let _ = writeln!(out, "{}", serde_json::to_string_pretty(&rows).unwrap_or_default());
    } else {
        for h in &hits {
            let _ = writeln!(out, "{}  ({}, {})", h.path, human_size(h.size), format_time(h.mtime));
            let sn = plain(&h.snippet);
            if !sn.is_empty() {
                let _ = writeln!(out, "    {sn}");
            }
        }
        if hits.is_empty() {
            let _ = writeln!(out, "Ничего не найдено");
        }
    }
    Ok(if hits.is_empty() { 2 } else { 0 })
}

fn dups(a: &Args, db: &Db, out: &mut dyn Write, err: &mut dyn Write) -> Result<i32, String> {
    let min = a.number("--min-kb")?.unwrap_or(1) * 1024;
    let cancel = AtomicBool::new(false);
    let groups = duplicates::find_duplicates(db, min, !a.has("--any-ext"), &cancel, &mut |_, _| {}).map_err(|e| e.to_string())?;
    if let Some(p) = a.value("--csv") {
        let n = duplicates::export_csv(&groups, std::path::Path::new(p)).map_err(|e| format!("не записать {p}: {e}"))?;
        let _ = writeln!(err, "В файл {p} записано строк: {n}");
    }
    let mut waste = 0;
    for (i, g) in groups.iter().enumerate() {
        waste += g.waste();
        let _ = writeln!(out, "Группа {}: {} копий по {}, лишнего {}", i + 1, g.files.len(), human_size(g.size), human_size(g.waste()));
        for f in &g.files {
            let _ = writeln!(out, "    {f}");
        }
    }
    if groups.is_empty() {
        let _ = writeln!(out, "Дубликатов нет");
    } else {
        let _ = writeln!(out, "Всего групп {}, можно освободить {}", groups.len(), human_size(waste));
    }
    Ok(0)
}

fn optimize(db: &mut Db, out: &mut dyn Write) -> Result<i32, String> {
    let (before, after) = db.optimize().map_err(|e| e.to_string())?;
    let _ = writeln!(out, "Индекс был {}, стал {}", human_size(before), human_size(after));
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn go(args: &[&str], db: &mut Db, s: &mut Settings) -> (i32, String, String, bool) {
        let a: Vec<String> = args.iter().map(|x| x.to_string()).collect();
        let (mut o, mut e) = (Vec::new(), Vec::new());
        let mut ch = false;
        let code = run(&a, db, s, &mut ch, &mut o, &mut e);
        (code, String::from_utf8(o).unwrap(), String::from_utf8(e).unwrap(), ch)
    }

    #[test]
    fn index_search_and_dups() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.txt"), "договор аренды помещения").unwrap();
        std::fs::write(dir.path().join("b.txt"), "договор аренды помещения").unwrap();
        std::fs::write(dir.path().join("c.md"), "список покупок").unwrap();
        let d = dir.path().to_string_lossy().to_string();
        let mut db = Db::memory().unwrap();
        let mut s = Settings::default();

        let (c, o, _, _) = go(&["index", &d], &mut db, &mut s);
        assert_eq!(c, 0, "{o}");
        assert!(o.contains("новых 3"), "{o}");

        let (c, o, _, _) = go(&["search", "аренды"], &mut db, &mut s);
        assert_eq!(c, 0);
        assert!(o.contains("a.txt") && o.contains("b.txt") && !o.contains("c.md"), "{o}");
        assert!(!o.contains(HL_START));

        let (c, o, _, _) = go(&["search", "покупок", "--json"], &mut db, &mut s);
        assert_eq!(c, 0);
        let v: serde_json::Value = serde_json::from_str(&o).unwrap();
        assert_eq!(v.as_array().unwrap().len(), 1);
        assert_eq!(v[0]["name"], "c.md");

        let (c, _, _, _) = go(&["search", "нет-такого-слова"], &mut db, &mut s);
        assert_eq!(c, 2);

        let (c, o, _, _) = go(&["search", "аренды", "--ext", "md"], &mut db, &mut s);
        assert_eq!(c, 2, "{o}");

        let (c, o, _, _) = go(&["dups", "--min-kb", "0"], &mut db, &mut s);
        assert_eq!(c, 0);
        assert!(o.contains("Группа 1: 2 копий"), "{o}");

        let (c, o, _, _) = go(&["stats"], &mut db, &mut s);
        assert_eq!(c, 0);
        assert!(o.contains("Файлов в индексе: 3"), "{o}");
    }

    #[test]
    fn folders_and_errors() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path().to_string_lossy().to_string();
        let mut db = Db::memory().unwrap();
        let mut s = Settings::default();

        let (c, _, _, ch) = go(&["folders", "add", &d], &mut db, &mut s);
        assert!(c == 0 && ch && s.folders.len() == 1);
        let (c, o, _, ch) = go(&["folders", "add", &d], &mut db, &mut s);
        assert!(c == 0 && !ch && o.contains("Уже есть"));
        let (_, o, _, _) = go(&["folders"], &mut db, &mut s);
        assert!(o.contains(&norm_folder(&d)), "{o}");
        let (c, _, _, ch) = go(&["folders", "remove", &d], &mut db, &mut s);
        assert!(c == 0 && ch && s.folders.is_empty());

        let (c, _, e, _) = go(&["folders", "add", "/нет/такой/папки"], &mut db, &mut s);
        assert_eq!(c, 1);
        assert!(e.contains("не папка"));
        assert_eq!(go(&["index"], &mut db, &mut s).0, 1);
        assert_eq!(go(&["search"], &mut db, &mut s).0, 1);
        assert_eq!(go(&["search", "x", "--limit", "много"], &mut db, &mut s).0, 1);
        assert_eq!(go(&["search", "x", "--ext"], &mut db, &mut s).0, 1);
        assert_eq!(go(&["что-то"], &mut db, &mut s).0, 1);
        assert_eq!(go(&["help"], &mut db, &mut s).0, 0);
        assert_eq!(go(&[], &mut db, &mut s).0, 0);
    }
}
