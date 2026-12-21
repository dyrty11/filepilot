//! Поиск дубликатов: размер → хеш первого мегабайта → полный хеш. Удаление только в корзину, в группе остаётся хотя бы одна копия.

use crate::db::Db;
use crate::hash::hash_many;
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub hash: String,
    pub size: u64,
    pub files: Vec<String>,
}

impl Group {
    /// Сколько места освободит удаление всех копий, кроме одной.
    pub fn waste(&self) -> u64 {
        self.size * (self.files.len() as u64 - 1)
    }
}

/// Группы одинаковых файлов, отсортированные по возможной экономии места. По умолчанию файлы с разными расширениями копиями не считаются.
pub fn find_duplicates(db: &Db, min_size: u64, same_ext: bool, cancel: &AtomicBool, on_progress: &mut dyn FnMut(usize, usize)) -> rusqlite::Result<Vec<Group>> {
    let mut by_size: BTreeMap<(u64, String), Vec<String>> = BTreeMap::new();
    {
        let mut st =
            db.conn.prepare("SELECT size, ext, path FROM files WHERE size IN (SELECT size FROM files WHERE size >= ?1 GROUP BY size HAVING COUNT(*) > 1)")?;
        let rows = st.query_map([min_size.max(1) as i64], |r| {
            Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Option<String>>(1)?.unwrap_or_default(), r.get::<_, String>(2)?))
        })?;
        for r in rows {
            let (size, ext, path) = r?;
            by_size.entry((size, if same_ext { ext } else { String::new() })).or_default().push(path);
        }
    }
    by_size.retain(|_, v| v.len() > 1);
    let keys: Vec<(u64, String)> = by_size.keys().cloned().collect();
    let mut result: Vec<Group> = Vec::new();
    let (mut i, mut done) = (0, 0);
    while i < keys.len() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // пачка примерно на 2000 файлов: хватает для загрузки всех ядер, а отмена и прогресс остаются живыми
        let (mut chunk, mut n) = (Vec::new(), 0);
        while i < keys.len() && (chunk.is_empty() || n < 2000) {
            n += by_size[&keys[i]].len();
            chunk.push(keys[i].clone());
            i += 1;
        }
        let flat: Vec<(&(u64, String), &String)> = chunk.iter().flat_map(|k| by_size[k].iter().map(move |p| (k, p))).collect();
        let paths: Vec<String> = flat.iter().map(|(_, p)| (*p).clone()).collect();
        let partial = hash_many(&paths, false);
        let mut groups: HashMap<(&(u64, String), String), Vec<&String>> = HashMap::new();
        for ((k, p), h) in flat.iter().zip(partial) {
            if let Some(h) = h {
                groups.entry((*k, h)).or_default().push(*p);
            }
        }
        let cand: Vec<(&(u64, String), &String)> = groups.iter().filter(|(_, v)| v.len() > 1).flat_map(|((k, _), v)| v.iter().map(move |p| (*k, *p))).collect();
        let cpaths: Vec<String> = cand.iter().map(|(_, p)| (*p).clone()).collect();
        let full = hash_many(&cpaths, true);
        let mut fin: HashMap<(&(u64, String), String), Vec<String>> = HashMap::new();
        for ((k, p), h) in cand.iter().zip(full) {
            if let Some(h) = h {
                fin.entry((*k, h)).or_default().push((*p).clone());
            }
        }
        for ((k, h), mut files) in fin {
            if files.len() > 1 {
                files.sort();
                result.push(Group { hash: h, size: k.0, files });
            }
        }
        done += chunk.len();
        on_progress(done, keys.len());
    }
    result.sort_by(|a, b| b.waste().cmp(&a.waste()).then_with(|| a.files.cmp(&b.files)));
    Ok(result)
}

/// Отправляет выбранные файлы в корзину, но в каждой группе оставляет хотя бы один. Возвращает (удалённые, [(путь, ошибка)]).
pub fn trash_selected(db: &mut Db, groups: &[Vec<String>], selected: &std::collections::HashSet<String>) -> (Vec<String>, Vec<(String, String)>) {
    let mut done = Vec::new();
    let mut errors = Vec::new();
    for files in groups {
        let mut chosen: Vec<&String> = files.iter().filter(|f| selected.contains(*f)).collect();
        if chosen.len() >= files.len() {
            chosen.pop(); // страховка: последняя копия остаётся
        }
        for f in chosen {
            match trash::delete(f) {
                Ok(()) => done.push(f.clone()),
                Err(e) => errors.push((f.clone(), e.to_string())),
            }
        }
    }
    let _ = db.forget(&done);
    (done, errors)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keep {
    First,
    Oldest,
    Newest,
    Shortest,
}

/// Какую копию оставить. При равенстве или недоступном файле выбирается первая по алфавиту.
pub fn choose_keep(files: &[String], rule: Keep) -> Option<String> {
    let mut ordered: Vec<&String> = files.iter().collect();
    ordered.sort();
    let mtime = |p: &String| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let pick = match rule {
        Keep::First => ordered.first().copied(),
        Keep::Oldest => ordered.iter().copied().min_by_key(|p| mtime(p).map_or((1, None), |t| (0, Some(t)))),
        Keep::Newest => ordered.iter().copied().rev().max_by_key(|p| mtime(p)),
        Keep::Shortest => ordered.iter().copied().min_by_key(|p| p.chars().count()),
    };
    pick.cloned()
}

pub fn export_csv(groups: &[Group], dest: &std::path::Path) -> std::io::Result<usize> {
    let mut out = String::from("\u{feff}Группа;Копий;Размер, байт;Путь\r\n");
    let mut n = 0;
    for (i, g) in groups.iter().enumerate() {
        for p in &g.files {
            out.push_str(&format!("{};{};{};{}\r\n", i + 1, g.files.len(), g.size, crate::search::csv_cell(p)));
            n += 1;
        }
    }
    std::fs::write(dest, out)?;
    Ok(n)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::index_folders;
    use std::collections::HashSet;
    use std::fs;

    fn setup() -> (tempfile::TempDir, Db) {
        let d = tempfile::tempdir().unwrap();
        let p = d.path();
        fs::create_dir_all(p.join("a")).unwrap();
        fs::create_dir_all(p.join("b")).unwrap();
        fs::write(p.join("a/one.txt"), "одинаковое содержимое").unwrap();
        fs::write(p.join("b/one copy.txt"), "одинаковое содержимое").unwrap();
        fs::write(p.join("b/one.dat"), "одинаковое содержимое").unwrap();
        fs::write(p.join("a/other.txt"), "другое содержимое!!!!").unwrap(); // тот же размер, другой хеш
        fs::write(p.join("a/small.txt"), "x").unwrap();
        let mut db = Db::memory().unwrap();
        let cancel = AtomicBool::new(false);
        index_folders(&mut db, &[p.to_string_lossy().into_owned()], &[], &cancel, &mut |_, _, _| {}).unwrap();
        (d, db)
    }

    #[test]
    fn finds_by_content_and_extension() {
        let (d, db) = setup();
        let cancel = AtomicBool::new(false);
        let g = find_duplicates(&db, 1, true, &cancel, &mut |_, _| {}).unwrap();
        assert_eq!(g.len(), 1, "{g:?}");
        assert_eq!(g[0].files.len(), 2);
        assert!(g[0].files.iter().all(|f| f.ends_with(".txt")));
        assert_eq!(g[0].waste(), g[0].size);
        let g = find_duplicates(&db, 1, false, &cancel, &mut |_, _| {}).unwrap();
        assert_eq!(g[0].files.len(), 3);
        assert!(find_duplicates(&db, 10_000, true, &cancel, &mut |_, _| {}).unwrap().is_empty());
        drop(d);
    }

    #[test]
    fn last_copy_is_never_trashed() {
        let (d, mut db) = setup();
        let cancel = AtomicBool::new(false);
        let g = find_duplicates(&db, 1, true, &cancel, &mut |_, _| {}).unwrap();
        let all: HashSet<String> = g[0].files.iter().cloned().collect();
        // отправляем «всё»: одна копия обязана остаться; на CI без корзины ошибка допустима, но файл жив
        let (done, errors) = trash_selected(&mut db, &[g[0].files.clone()], &all);
        assert_eq!(done.len() + errors.len(), 1);
        let alive = g[0].files.iter().filter(|f| std::path::Path::new(f).exists()).count();
        assert!(alive >= 1);
        drop(d);
    }

    #[test]
    fn keep_rules() {
        let (d, _db) = setup();
        let a = d.path().join("a/one.txt").to_string_lossy().into_owned();
        let b = d.path().join("b/one copy.txt").to_string_lossy().into_owned();
        let files = vec![b.clone(), a.clone()];
        assert_eq!(choose_keep(&files, Keep::First).unwrap(), a);
        assert_eq!(choose_keep(&files, Keep::Shortest).unwrap(), a);
        assert!(choose_keep(&[], Keep::First).is_none());
    }
}
