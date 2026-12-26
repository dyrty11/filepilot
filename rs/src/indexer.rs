//! Индексация папок: параллельный обход, пакетная запись, отмена, удаление исчезнувших файлов.

use crate::config::{self, now};
use crate::db::{ext_of, Db, UPSERT};
use crate::extract::{self, Limits};
use crate::fts::Doc;
use crate::scan::{ScanConfig, Scanner};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct IndexStats {
    pub total: u64,
    pub added: u64,
    pub updated: u64,
    pub skipped: u64,
    pub removed: u64,
    pub errors: u64,
    pub cancelled: bool,
}

/// Прогресс: (просмотрено, ожидается (0 — неизвестно), текущий путь)
pub type Progress<'a> = &'a mut dyn FnMut(u64, u64, &str);

fn is_path_pattern(p: &str) -> bool {
    p.contains(['/', '\\', ':'])
}

pub fn scan_config(exclude: &[String]) -> ScanConfig {
    let pats: Vec<&String> = exclude.iter().filter(|e| !e.is_empty()).collect();
    ScanConfig {
        exclude_paths: pats.iter().filter(|e| is_path_pattern(e)).map(|e| e.to_string()).collect(),
        exclude_names: pats.iter().filter(|e| !is_path_pattern(e)).map(|e| e.to_string()).collect(),
        ignored_dirs: config::IGNORED_DIRS.iter().map(|s| s.to_string()).collect(),
        noisy_dirs: config::NOISY_DIRS.iter().map(|s| s.to_string()).collect(),
        drive_skip: config::DRIVE_ROOT_SKIP.iter().map(|s| s.to_string()).collect(),
        nocase: cfg!(windows),
    }
}

fn under(path: &str, roots: &[String]) -> bool {
    roots.iter().any(|r| {
        let base = r.trim_end_matches(['\\', '/']);
        path == r || (path.starts_with(base) && path[base.len()..].starts_with(['\\', '/']))
    })
}

/// Приоритет фонового потока ниже обычного: индексация не должна тормозить компьютер.
#[cfg(windows)]
pub fn lower_priority() {
    use windows_sys::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_PRIORITY_BELOW_NORMAL};
    unsafe {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
    }
}
#[cfg(not(windows))]
pub fn lower_priority() {}

/// Индексирует папки. При отмене ставит `cancelled` и ничего не удаляет из индекса.
pub fn index_folders(db: &mut Db, folders: &[String], exclude: &[String], cancel: &AtomicBool, on_progress: Progress) -> rusqlite::Result<IndexStats> {
    // индекс прежней версии или разошедшийся с таблицей: поиск строится заново из уже сохранённого текста
    if !db.fts_consistent() {
        db.rebuild_fts(&mut |done, total| on_progress(done, total, "обновляю формат индекса (один раз)"))?;
    }
    let roots: Vec<String> = folders.iter().filter(|f| std::path::Path::new(f).is_dir()).cloned().collect();
    let mut known: HashMap<String, (i64, f64)> = HashMap::new();
    {
        let mut st = db.conn.prepare("SELECT path, size, mtime FROM files")?;
        let rows = st.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0), r.get::<_, Option<f64>>(2)?.unwrap_or(0.0))))?;
        for r in rows {
            let (p, s, m) = r?;
            known.insert(p, (s, m));
        }
    }
    let estimate = known.keys().filter(|p| under(p, &roots)).count() as u64;
    let mut stats = IndexStats::default();
    let mut seen: HashSet<String> = HashSet::new();
    let started = now();
    let lim = Limits::default();
    let mut last_emit = Instant::now();

    'roots: for root in &roots {
        let scanner = Scanner::new(root, scan_config(exclude));
        while let Some(items) = scanner.next_batch(2000, 100) {
            if cancel.load(Ordering::Relaxed) {
                stats.cancelled = true;
                scanner.cancel();
                break 'roots;
            }
            let mut todo = Vec::new();
            for it in &items {
                stats.total += 1;
                seen.insert(it.0.clone());
                match known.get(&it.0) {
                    Some(&(size, mtime)) if size == it.2 as i64 && (mtime - it.3).abs() <= 1.0 => stats.skipped += 1,
                    old => todo.push((it, old.is_none())),
                }
            }
            if !items.is_empty() && last_emit.elapsed().as_millis() >= 100 {
                last_emit = Instant::now();
                on_progress(stats.total, if estimate == 0 { 0 } else { estimate.max(stats.total) }, &items[items.len() - 1].0);
            }
            if todo.is_empty() {
                continue;
            }
            // заглушки облака не читаем: это запустило бы скачивание
            let readable: Vec<usize> = (0..todo.len()).filter(|&i| !todo[i].0 .5 && todo[i].0 .2 <= config::MAX_CONTENT_FILE_BYTES).collect();
            let paths: Vec<String> = readable.iter().map(|&i| todo[i].0 .0.clone()).collect();
            let texts = extract::extract_many(&paths, &lim);
            let content: HashMap<usize, Option<String>> = readable.into_iter().zip(texts).collect();
            let mut docs: Vec<Doc> = Vec::with_capacity(todo.len());
            let tx = db.conn.transaction()?;
            {
                let mut st = tx.prepare_cached(UPSERT)?;
                for (i, (it, is_new)) in todo.iter().enumerate() {
                    let c = content.get(&i).cloned().flatten();
                    let ext = ext_of(&it.1);
                    let id: i64 = st.query_row(rusqlite::params![it.0, it.1, ext, it.2 as i64, it.3, it.4, c, started], |r| r.get(0))?;
                    docs.push(Doc { id, path: it.0.clone(), name: it.1.clone(), ext, size: it.2, mtime: it.3, content: c });
                    if *is_new {
                        stats.added += 1;
                    } else {
                        stats.updated += 1;
                    }
                }
            }
            tx.commit()?;
            db.ft.put(&docs).map_err(crate::db::fts_err)?;
        }
    }
    on_progress(stats.total, stats.total, "");
    if !stats.cancelled {
        let gone: Vec<String> = known.keys().filter(|p| !seen.contains(*p) && under(p, &roots)).cloned().collect();
        db.forget(&gone)?;
        stats.removed = gone.len() as u64;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::search::{search, Filters};
    use std::fs;

    fn tree() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        fs::create_dir_all(p.join("docs/sub")).unwrap();
        fs::create_dir_all(p.join("node_modules/x")).unwrap();
        fs::create_dir_all(p.join(".hidden")).unwrap();
        fs::write(p.join("docs/договор.txt"), "Договор аренды офиса").unwrap();
        fs::write(p.join("docs/sub/notes.md"), "hello world").unwrap();
        fs::write(p.join("node_modules/x/lib.js"), "ignored text").unwrap();
        fs::write(p.join(".hidden/a.txt"), "ignored text").unwrap();
        fs::write(p.join("docs/skip.tmp"), "temp").unwrap();
        d
    }

    fn run(db: &mut Db, root: &str, ex: &[String]) -> IndexStats {
        let cancel = AtomicBool::new(false);
        index_folders(db, &[root.to_string()], ex, &cancel, &mut |_, _, _| {}).unwrap()
    }

    #[test]
    fn indexes_skips_and_removes() {
        let d = tree();
        let root = d.path().to_string_lossy().into_owned();
        let mut db = Db::memory().unwrap();
        let s = run(&mut db, &root, &["*.tmp".to_string()]);
        assert_eq!((s.added, s.total), (2, 2), "{s:?}");
        assert_eq!(search(&db, "аренд", &Filters::default(), 10).len(), 1);
        assert_eq!(search(&db, "ignored", &Filters::default(), 10).len(), 0);

        let s = run(&mut db, &root, &["*.tmp".to_string()]);
        assert_eq!((s.added, s.updated, s.skipped), (0, 0, 2));

        fs::write(d.path().join("docs/new.txt"), "свежий файл").unwrap();
        fs::remove_file(d.path().join("docs/sub/notes.md")).unwrap();
        let s = run(&mut db, &root, &["*.tmp".to_string()]);
        assert_eq!((s.added, s.removed), (1, 1), "{s:?}");
        assert_eq!(search(&db, "свеж", &Filters::default(), 10).len(), 1);
        assert_eq!(db.stats().files, 2);
    }

    #[test]
    fn path_exclusion_and_cancel() {
        let d = tree();
        let root = d.path().to_string_lossy().into_owned();
        let sub = d.path().join("docs/sub").to_string_lossy().into_owned();
        let mut db = Db::memory().unwrap();
        let s = run(&mut db, &root, &[sub, "*.tmp".into()]);
        assert_eq!(s.added, 1);

        let mut db2 = Db::memory().unwrap();
        let cancel = AtomicBool::new(true);
        let s = index_folders(&mut db2, &[root], &[], &cancel, &mut |_, _, _| {}).unwrap();
        assert!(s.cancelled);
        assert_eq!(s.removed, 0);
    }
}
