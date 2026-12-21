//! Карта диска: крупнейшие файлы, папки и типы файлов.

use crate::db::Db;
use crate::search::Hit;
use std::collections::HashMap;

pub const ROOT_LABEL: &str = "(файлы в корне)";
pub const NO_EXT_LABEL: &str = "(без расширения)";

#[derive(Debug, Clone, PartialEq)]
pub struct FolderRow {
    pub folder: String,
    pub size: u64,
    pub files: u64,
    pub share: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct TypeRow {
    pub ext: String,
    pub files: u64,
    pub size: u64,
    pub share: f64,
}

pub fn top_files(db: &Db, limit: usize, min_size: u64) -> Vec<Hit> {
    let Ok(mut st) = db.conn.prepare("SELECT path, name, size, mtime FROM files WHERE size >= ?1 ORDER BY size DESC LIMIT ?2") else { return vec![] };
    let rows = st.query_map(rusqlite::params![min_size as i64, limit as i64], |r| {
        Ok(Hit {
            path: r.get(0)?,
            name: r.get(1)?,
            size: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u64,
            mtime: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
            snippet: String::new(),
        })
    });
    rows.map(|r| r.filter_map(Result::ok).collect()).unwrap_or_default()
}

/// Размер по папкам первого уровня внутри каждой проиндексированной папки.
pub fn by_folder(db: &Db, roots: &[String], limit: usize) -> Vec<FolderRow> {
    let sep = std::path::MAIN_SEPARATOR;
    let mut totals: HashMap<String, (u64, u64)> = HashMap::new();
    for root in roots {
        let base = root.trim_end_matches(['\\', '/']).to_string();
        let prefix = format!("{base}{sep}");
        let Ok(mut st) = db.conn.prepare("SELECT path, size FROM files WHERE substr(path, 1, ?1) = ?2") else { continue };
        let Ok(rows) = st.query_map(rusqlite::params![prefix.chars().count() as i64, prefix], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?.unwrap_or(0) as u64))
        }) else {
            continue;
        };
        for (path, size) in rows.filter_map(Result::ok) {
            let rest = &path[prefix.len().min(path.len())..];
            let key = match rest.find(['\\', '/']) {
                Some(i) => format!("{base}{sep}{}", &rest[..i]),
                None => format!("{base} {ROOT_LABEL}"),
            };
            let e = totals.entry(key).or_default();
            e.0 += size;
            e.1 += 1;
        }
    }
    let grand = totals.values().map(|v| v.0).sum::<u64>().max(1) as f64;
    let mut rows: Vec<FolderRow> = totals.into_iter().map(|(folder, (size, files))| FolderRow { folder, size, files, share: size as f64 / grand }).collect();
    rows.sort_by(|a, b| b.size.cmp(&a.size).then_with(|| a.folder.cmp(&b.folder)));
    rows.truncate(limit);
    rows
}

pub fn by_type(db: &Db, limit: usize) -> Vec<TypeRow> {
    let Ok(mut st) = db.conn.prepare("SELECT COALESCE(NULLIF(ext, ''), ?1), COUNT(*), COALESCE(SUM(size), 0) FROM files GROUP BY 1 ORDER BY 3 DESC LIMIT ?2")
    else {
        return vec![];
    };
    let rows: Vec<(String, u64, u64)> = st
        .query_map(rusqlite::params![NO_EXT_LABEL, limit as i64], |r| Ok((r.get(0)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)))
        .map(|r| r.filter_map(Result::ok).collect())
        .unwrap_or_default();
    let total = rows.iter().map(|r| r.2).sum::<u64>().max(1) as f64;
    rows.into_iter().map(|(ext, files, size)| TypeRow { ext, files, size, share: size as f64 / total }).collect()
}

/// Оставляет `top` самых крупных, остальное складывает в «прочее». Возвращает (крупные, размер прочего).
pub fn group_top(items: &[(String, u64)], top: usize) -> (Vec<(String, u64)>, u64) {
    let mut v: Vec<(String, u64)> = items.iter().filter(|i| i.1 > 0).cloned().collect();
    v.sort_by_key(|i| std::cmp::Reverse(i.1));
    let rest = v.iter().skip(top).map(|i| i.1).sum();
    v.truncate(top);
    (v, rest)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates() {
        let db = Db::memory().unwrap();
        let sep = std::path::MAIN_SEPARATOR;
        for (p, s) in [("a/x.txt", 100), ("a/y.txt", 50), ("b/z.pdf", 400), ("top.txt", 10), ("noext", 5)] {
            let path = format!("{sep}r{sep}{}", p.replace('/', &sep.to_string()));
            let name = p.rsplit('/').next().unwrap();
            db.conn
                .execute(
                    "INSERT INTO files(path,name,ext,size,mtime,ctime,content,indexed_at) VALUES(?1,?2,?3,?4,1,1,'',1)",
                    rusqlite::params![path, name, crate::db::ext_of(name), s],
                )
                .unwrap();
        }
        assert_eq!(top_files(&db, 2, 0).iter().map(|h| h.name.as_str()).collect::<Vec<_>>(), vec!["z.pdf", "x.txt"]);
        let f = by_folder(&db, &[format!("{sep}r")], 10);
        assert_eq!(f[0].size, 400);
        assert!(f[0].folder.ends_with('b'));
        assert_eq!(f.len(), 3);
        assert!(f.iter().any(|r| r.folder.contains(ROOT_LABEL) && r.files == 2));
        let t = by_type(&db, 10);
        assert_eq!(t[0].ext, ".pdf");
        assert!(t.iter().any(|r| r.ext == NO_EXT_LABEL));
        let (top, rest) = group_top(&[("a".into(), 5), ("b".into(), 9), ("c".into(), 1), ("z".into(), 0)], 2);
        assert_eq!(top, vec![("b".to_string(), 9), ("a".to_string(), 5)]);
        assert_eq!(rest, 1);
    }
}
