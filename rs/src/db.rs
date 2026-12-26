//! SQLite хранит файлы, их метаданные и извлечённый текст; полнотекстовый поиск ведёт tantivy (`fts`) рядом с базой.
//! Соединение на каждый поток: индексатор работает в фоне, окно читает параллельно.

use crate::config;
use crate::fts::{Doc, Fts};
use rusqlite::{params, Connection};
use std::path::{Path, PathBuf};

pub const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS files (
    id         INTEGER PRIMARY KEY,
    path       TEXT UNIQUE NOT NULL,
    name       TEXT NOT NULL,
    ext        TEXT,
    size       INTEGER,
    mtime      REAL,
    ctime      REAL,
    content    TEXT,
    indexed_at REAL
);
CREATE INDEX IF NOT EXISTS idx_files_ext   ON files(ext);
CREATE INDEX IF NOT EXISTS idx_files_size  ON files(size);
CREATE INDEX IF NOT EXISTS idx_files_mtime ON files(mtime);
";

/// Версия устройства индекса в `PRAGMA user_version`: 2 — поиск на tantivy. Раньше (FTS5) было 0.
const LAYOUT: i64 = 2;

/// Запись о файле с номером для поиска.
pub const UPSERT: &str = "INSERT INTO files(path, name, ext, size, mtime, ctime, content, indexed_at) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8) \
    ON CONFLICT(path) DO UPDATE SET name=excluded.name, ext=excluded.ext, size=excluded.size, mtime=excluded.mtime, ctime=excluded.ctime, content=excluded.content, indexed_at=excluded.indexed_at \
    RETURNING id";

pub struct Db {
    pub conn: Connection,
    pub ft: Fts,
    /// Индекс сделан старой версией (FTS5): поиск заработает после `ensure_fts`.
    pub needs_rebuild: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
    pub db_bytes: u64,
}

pub(crate) fn fts_err(e: impl std::fmt::Display) -> rusqlite::Error {
    rusqlite::Error::ToSqlConversionFailure(e.to_string().into())
}

fn ft_dir(db: &Path) -> PathBuf {
    db.with_extension("tv")
}

impl Db {
    /// Индекс в папке данных программы.
    pub fn open_default() -> rusqlite::Result<Db> {
        config::ensure_dirs();
        Db::open(&config::db_path())
    }

    pub fn open(path: &Path) -> rusqlite::Result<Db> {
        let conn = Connection::open(path)?;
        conn.busy_timeout(std::time::Duration::from_secs(30))?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        conn.pragma_update(None, "cache_size", -65536)?;
        conn.pragma_update(None, "temp_store", "MEMORY")?;
        conn.execute_batch(SCHEMA)?;
        let ft = Fts::open(&ft_dir(path)).map_err(fts_err)?;
        Db::with_fts(conn, ft)
    }

    pub fn memory() -> rusqlite::Result<Db> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Db::with_fts(conn, Fts::memory())
    }

    fn with_fts(conn: Connection, ft: Fts) -> rusqlite::Result<Db> {
        let layout: i64 = conn.query_row("PRAGMA user_version", [], |r| r.get(0))?;
        let mut needs_rebuild = false;
        if layout < LAYOUT {
            let has_rows: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM files)", [], |r| r.get(0))?;
            let old_fts: bool = conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'files_fts')", [], |r| r.get(0))?;
            if has_rows || old_fts {
                needs_rebuild = true;
            } else {
                conn.pragma_update(None, "user_version", LAYOUT)?;
            }
        }
        Ok(Db { conn, ft, needs_rebuild })
    }

    /// Поиск и сам индекс согласованы: столько же файлов, сколько в таблице.
    pub fn fts_consistent(&self) -> bool {
        !self.needs_rebuild && self.ft.count() == self.count()
    }

    fn count(&self) -> u64 {
        self.conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0)).unwrap_or(0)
    }

    /// Строит поиск заново из текста, который уже лежит в таблице (файлы с диска не читаются). Нужно после обновления со старого индекса
    /// и после сбоя, когда таблица и поиск разошлись. `progress(сделано, всего)`.
    pub fn rebuild_fts(&mut self, progress: &mut dyn FnMut(u64, u64)) -> rusqlite::Result<()> {
        let was_old: bool = self.conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'files_fts')", [], |r| r.get(0))?;
        if was_old {
            self.conn.execute_batch(
                "DROP TRIGGER IF EXISTS files_ai; DROP TRIGGER IF EXISTS files_ad; DROP TRIGGER IF EXISTS files_au; DROP TABLE IF EXISTS files_fts;",
            )?;
        }
        self.ft.clear().map_err(fts_err)?;
        let total = self.count();
        let mut done = 0u64;
        {
            let mut st = self.conn.prepare("SELECT id, path, name, ext, size, mtime, content FROM files")?;
            let mut rows = st.query([])?;
            let mut batch: Vec<Doc> = Vec::new();
            let mut bytes = 0usize;
            while let Some(r) = rows.next()? {
                let d = row_doc(r)?;
                bytes += d.content.as_ref().map_or(0, |c| c.len());
                batch.push(d);
                done += 1;
                if batch.len() >= 2000 || bytes >= 64 << 20 {
                    self.ft.put(&batch).map_err(fts_err)?;
                    batch.clear();
                    bytes = 0;
                    progress(done, total);
                }
            }
            self.ft.put(&batch).map_err(fts_err)?;
        }
        self.conn.pragma_update(None, "user_version", LAYOUT)?;
        self.needs_rebuild = false;
        progress(total, total);
        if was_old {
            // старая таблица поиска занимала больше половины файла: возвращаем место
            let _ = self.conn.execute_batch("VACUUM");
            let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        }
        Ok(())
    }

    /// Перестраивает поиск, если он устарел или разошёлся с таблицей.
    pub fn ensure_fts(&mut self, progress: &mut dyn FnMut(u64, u64)) -> rusqlite::Result<bool> {
        if self.fts_consistent() {
            return Ok(false);
        }
        self.rebuild_fts(progress)?;
        Ok(true)
    }

    /// Записывает файл сразу в таблицу и в поиск. Для тестов и разовых вставок; индексатор пишет пачками.
    pub fn add_record(&mut self, path: &str, size: u64, mtime: f64, content: Option<&str>) -> rusqlite::Result<i64> {
        let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = ext_of(&name);
        let id: i64 = self.conn.query_row(UPSERT, params![path, name, ext, size as i64, mtime, mtime, content, mtime], |r| r.get(0))?;
        self.ft.put(&[Doc { id, path: path.into(), name, ext, size, mtime, content: content.map(str::to_string) }]).map_err(fts_err)?;
        Ok(id)
    }

    /// Убрать файлы из индекса (после удаления или переноса).
    pub fn forget(&mut self, paths: &[String]) -> rusqlite::Result<()> {
        let mut ids = Vec::new();
        let tx = self.conn.transaction()?;
        {
            let mut find = tx.prepare("SELECT id FROM files WHERE path = ?1")?;
            let mut del = tx.prepare("DELETE FROM files WHERE path = ?1")?;
            for p in paths {
                if let Ok(id) = find.query_row([p], |r| r.get::<_, i64>(0)) {
                    ids.push(id);
                }
                del.execute([p])?;
            }
        }
        tx.commit()?;
        self.ft.remove(&ids).map_err(fts_err)
    }

    /// Файл переименован или перенесён: правим запись, поиск по содержимому продолжает его находить.
    pub fn rename_path(&mut self, old: &str, new: &str) -> rusqlite::Result<()> {
        let name = Path::new(new).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = ext_of(&name);
        let replaced: Option<i64> = self.conn.query_row("SELECT id FROM files WHERE path = ?1", [new], |r| r.get(0)).ok();
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM files WHERE path = ?1", [new])?;
        tx.execute("UPDATE files SET path = ?1, name = ?2, ext = ?3 WHERE path = ?4", params![new, name, ext, old])?;
        tx.commit()?;
        if let Some(id) = replaced {
            self.ft.remove(&[id]).map_err(fts_err)?;
        }
        let doc = self.conn.query_row("SELECT id, path, name, ext, size, mtime, content FROM files WHERE path = ?1", [new], row_doc);
        if let Ok(d) = doc {
            self.ft.put(&[d]).map_err(fts_err)?;
        }
        Ok(())
    }

    pub fn clear_index(&mut self) -> rusqlite::Result<u64> {
        let n = self.count();
        self.conn.execute("DELETE FROM files", [])?;
        self.ft.clear().map_err(fts_err)?;
        Ok(n)
    }

    pub fn stats(&self) -> Stats {
        let (files, bytes): (u64, u64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM files", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or((0, 0));
        let db_bytes = self.conn.path().map(db_size).unwrap_or(0) + self.ft.bytes();
        Stats { files, bytes, db_bytes }
    }

    /// Сжимает индекс: сливает сегменты поиска и возвращает место диску. Возвращает размер до и после.
    pub fn optimize(&mut self) -> rusqlite::Result<(u64, u64)> {
        let before = self.stats().db_bytes;
        self.ft.compact().map_err(fts_err)?;
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        self.conn.execute_batch("VACUUM")?;
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        Ok((before, self.stats().db_bytes))
    }
}

/// Строка `SELECT id, path, name, ext, size, mtime, content` как документ для поиска.
pub fn row_doc(r: &rusqlite::Row) -> rusqlite::Result<Doc> {
    Ok(Doc {
        id: r.get(0)?,
        path: r.get(1)?,
        name: r.get(2)?,
        ext: r.get::<_, Option<String>>(3)?.unwrap_or_default(),
        size: r.get::<_, Option<i64>>(4)?.unwrap_or(0).max(0) as u64,
        mtime: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0),
        content: r.get(6)?,
    })
}

/// Размер базы вместе со служебными файлами WAL.
fn db_size(path: &str) -> u64 {
    ["", "-wal", "-shm"].iter().filter_map(|s| std::fs::metadata(format!("{path}{s}")).ok()).map(|m| m.len()).sum()
}

/// Расширение с точкой в нижнем регистре: «Отчёт.PDF» → «.pdf».
pub fn ext_of(name: &str) -> String {
    match name.rfind('.') {
        Some(i) if i > 0 => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext() {
        assert_eq!(ext_of("Отчёт.PDF"), ".pdf");
        assert_eq!(ext_of(".gitignore"), "");
        assert_eq!(ext_of("a"), "");
    }

    #[test]
    fn rename_keeps_search() {
        let mut db = Db::memory().unwrap();
        db.add_record("/a/x.txt", 3, 1.0, Some("договор")).unwrap();
        let find = |db: &Db, w: &str| {
            let q = db.ft.word(w, &[db.ft.f.content]);
            db.ft.find(&*q, 10).unwrap().len()
        };
        assert_eq!(find(&db, "договор"), 1);
        db.rename_path("/a/x.txt", "/b/y.md").unwrap();
        let (name, ext): (String, String) = db.conn.query_row("SELECT name, ext FROM files", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((name.as_str(), ext.as_str()), ("y.md", ".md"));
        assert_eq!(find(&db, "договор"), 1);
        assert!(db.fts_consistent());
        db.forget(&["/b/y.md".into()]).unwrap();
        assert_eq!(db.stats().files, 0);
        assert_eq!(find(&db, "договор"), 0);
    }

    #[test]
    fn old_fts5_index_is_migrated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("index.db");
        {
            // база прежней версии: таблица, FTS5 и триггеры
            let conn = Connection::open(&path).unwrap();
            conn.execute_batch(
                "CREATE TABLE files (id INTEGER PRIMARY KEY, path TEXT UNIQUE NOT NULL, name TEXT NOT NULL, ext TEXT, size INTEGER, mtime REAL, ctime REAL, content TEXT, indexed_at REAL);
                 CREATE VIRTUAL TABLE files_fts USING fts5(name, content, content='files', content_rowid='id', tokenize='unicode61');
                 CREATE TRIGGER files_ai AFTER INSERT ON files BEGIN INSERT INTO files_fts(rowid, name, content) VALUES (new.id, new.name, new.content); END;
                 INSERT INTO files(path,name,ext,size,mtime,ctime,content,indexed_at) VALUES('/a/x.txt','x.txt','.txt',3,1,1,'Договор аренды',1);",
            )
            .unwrap();
        }
        let mut db = Db::open(&path).unwrap();
        assert!(db.needs_rebuild && !db.fts_consistent());
        assert!(db.ensure_fts(&mut |_, _| {}).unwrap());
        assert!(db.fts_consistent());
        let q = db.ft.word("аренд", &[db.ft.f.content]);
        assert_eq!(db.ft.find(&*q, 10).unwrap().len(), 1);
        let old: i64 = db.conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'files_%'", [], |r| r.get(0)).unwrap();
        assert_eq!(old, 0);
        drop(db);
        // повторное открытие уже ничего не перестраивает
        let db = Db::open(&path).unwrap();
        assert!(!db.needs_rebuild && db.fts_consistent());
    }
}
