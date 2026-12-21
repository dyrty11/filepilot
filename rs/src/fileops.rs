//! Действия с найденными файлами: в корзину, переместить, скопировать, переименовать.
//! Ничего не удаляется навсегда: «удалить» всегда значит «в корзину». Индекс правится сразу.

use crate::db::Db;
use crate::rules::{move_file, unique_path};
use std::path::Path;

pub type Errors = Vec<(String, String)>;

/// Уже исчезнувшие с диска файлы просто убираются из индекса.
pub fn trash_files(db: &mut Db, paths: &[String]) -> (Vec<String>, Errors) {
    let mut done = Vec::new();
    let mut errors = Vec::new();
    for p in paths {
        let path = Path::new(p);
        let r = if std::fs::symlink_metadata(path).is_ok() {
            if path.is_dir() {
                Err("это папка, а не файл".to_string())
            } else {
                trash::delete(path).map_err(|e| e.to_string())
            }
        } else {
            Ok(())
        };
        match r {
            Ok(()) => done.push(p.clone()),
            Err(e) => errors.push((p.clone(), e)),
        }
    }
    let _ = db.forget(&done);
    (done, errors)
}

/// Переносит файлы в папку. При совпадении имени добавляется номер. Возвращает ([(было, стало)], ошибки).
pub fn move_files(db: &mut Db, paths: &[String], dest_dir: &str) -> (Vec<(String, String)>, Errors) {
    let dest = Path::new(dest_dir);
    if !dest.is_dir() {
        return (vec![], vec![(dest_dir.to_string(), "папка назначения не найдена".into())]);
    }
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for p in paths {
        let src = Path::new(p);
        let r: Result<Option<String>, String> = (|| {
            if !src.is_file() {
                return Err("файл не найден".into());
            }
            if src.parent() == Some(dest) {
                return Ok(None);
            }
            let target = unique_path(&dest.join(src.file_name().unwrap_or_default()));
            move_file(src, &target).map_err(|e| e.to_string())?;
            Ok(Some(target.to_string_lossy().into_owned()))
        })();
        match r {
            Ok(Some(t)) => {
                let _ = db.rename_path(p, &t);
                done.push((p.clone(), t));
            }
            Ok(None) => {}
            Err(e) => errors.push((p.clone(), e)),
        }
    }
    (done, errors)
}

/// Копирует файлы в папку, оригиналы не трогаются. Копии появятся в индексе после следующей индексации.
pub fn copy_files(paths: &[String], dest_dir: &str) -> (Vec<(String, String)>, Errors) {
    let dest = Path::new(dest_dir);
    if !dest.is_dir() {
        return (vec![], vec![(dest_dir.to_string(), "папка назначения не найдена".into())]);
    }
    let (mut done, mut errors) = (Vec::new(), Vec::new());
    for p in paths {
        let src = Path::new(p);
        let r = if !src.is_file() {
            Err("файл не найден".to_string())
        } else {
            let target = unique_path(&dest.join(src.file_name().unwrap_or_default()));
            std::fs::copy(src, &target).map(|_| target.to_string_lossy().into_owned()).map_err(|e| e.to_string())
        };
        match r {
            Ok(t) => done.push((p.clone(), t)),
            Err(e) => errors.push((p.clone(), e)),
        }
    }
    (done, errors)
}

/// Текст ошибки, если имя файла недопустимо в Windows.
pub fn check_name(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("имя не может быть пустым");
    }
    if name.chars().any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') || (c as u32) < 32) {
        return Some("имя не должно содержать символы \\ / : * ? \" < > |");
    }
    if name != name.trim_end_matches([' ', '.']) || name.trim_start() != name {
        return Some("имя не может начинаться с пробела или заканчиваться пробелом и точкой");
    }
    let stem = name.split('.').next().unwrap_or("").to_lowercase();
    let reserved = ["con", "prn", "aux", "nul"].contains(&stem.as_str())
        || ((stem.starts_with("com") || stem.starts_with("lpt")) && stem.len() == 4 && stem.as_bytes()[3].is_ascii_digit() && stem.as_bytes()[3] != b'0');
    if reserved {
        return Some("это имя зарезервировано системой");
    }
    None
}

/// Переименовывает файл в его папке. Возвращает новый путь или понятный текст ошибки.
pub fn rename(db: &mut Db, path: &str, new_name: &str) -> Result<String, String> {
    if let Some(e) = check_name(new_name) {
        return Err(e.to_string());
    }
    let src = Path::new(path);
    if !src.is_file() {
        return Err("файл не найден".into());
    }
    let target = src.with_file_name(new_name);
    if target == src {
        return Ok(path.to_string());
    }
    if target.exists() {
        return Err("файл с таким именем уже есть".into());
    }
    std::fs::rename(src, &target).map_err(|e| e.to_string())?;
    let t = target.to_string_lossy().into_owned();
    let _ = db.rename_path(path, &t);
    Ok(t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn names() {
        assert!(check_name("ok.txt").is_none());
        assert!(check_name("").is_some());
        assert!(check_name("a:b").is_some());
        assert!(check_name("end.").is_some());
        assert!(check_name("CON.txt").is_some());
        assert!(check_name("com1").is_some());
        assert!(check_name("com0").is_none());
        assert!(check_name("combo").is_none());
    }

    #[test]
    fn move_rename_copy_keep_index_in_sync() {
        let d = tempfile::tempdir().unwrap();
        let (a, out) = (d.path().join("a.txt"), d.path().join("out"));
        fs::create_dir(&out).unwrap();
        fs::write(&a, "привет").unwrap();
        fs::write(out.join("a.txt"), "занято").unwrap();
        let mut db = Db::memory().unwrap();
        let p = a.to_string_lossy().into_owned();
        db.conn.execute("INSERT INTO files(path,name,ext,size,mtime,ctime,content,indexed_at) VALUES(?1,'a.txt','.txt',1,1,1,'привет',1)", [&p]).unwrap();

        let (done, err) = move_files(&mut db, std::slice::from_ref(&p), &out.to_string_lossy());
        assert!(err.is_empty(), "{err:?}");
        assert!(done[0].1.ends_with("a (1).txt"));
        assert_eq!(fs::read_to_string(&done[0].1).unwrap(), "привет");
        let n: String = db.conn.query_row("SELECT name FROM files", [], |r| r.get(0)).unwrap();
        assert_eq!(n, "a (1).txt");

        let np = rename(&mut db, &done[0].1, "b.md").unwrap();
        assert!(np.ends_with("b.md") && Path::new(&np).exists());
        assert_eq!(rename(&mut db, &np, "a.txt"), Err("файл с таким именем уже есть".into()));
        assert!(rename(&mut db, &np, "x?").is_err());

        let (c, e) = copy_files(std::slice::from_ref(&np), &out.to_string_lossy());
        assert!(e.is_empty());
        assert!(Path::new(&c[0].1).exists() && Path::new(&np).exists());
        let (_, e) = copy_files(&[np], "/нет/такой/папки");
        assert_eq!(e.len(), 1);
    }
}
