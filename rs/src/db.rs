//! SQLite + FTS5. Схема совпадает с прежней версией, поэтому существующий индекс открывается как есть.
//! Соединение на каждый поток: индексатор работает в фоне, окно читает параллельно.

use crate::config;
use rusqlite::{params, Connection};
use std::path::Path;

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

CREATE VIRTUAL TABLE IF NOT EXISTS files_fts USING fts5(
    name, content, content='files', content_rowid='id', tokenize='unicode61'
);

CREATE TRIGGER IF NOT EXISTS files_ai AFTER INSERT ON files BEGIN
    INSERT INTO files_fts(rowid, name, content) VALUES (new.id, new.name, new.content);
END;
CREATE TRIGGER IF NOT EXISTS files_ad AFTER DELETE ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, content) VALUES ('delete', old.id, old.name, old.content);
END;
CREATE TRIGGER IF NOT EXISTS files_au AFTER UPDATE ON files BEGIN
    INSERT INTO files_fts(files_fts, rowid, name, content) VALUES ('delete', old.id, old.name, old.content);
    INSERT INTO files_fts(rowid, name, content) VALUES (new.id, new.name, new.content);
END;
";

pub struct Db {
    pub conn: Connection,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Stats {
    pub files: u64,
    pub bytes: u64,
    pub db_bytes: u64,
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
        Ok(Db { conn })
    }

    pub fn memory() -> rusqlite::Result<Db> {
        let conn = Connection::open_in_memory()?;
        conn.execute_batch(SCHEMA)?;
        Ok(Db { conn })
    }

    /// Убрать файлы из индекса (после удаления или переноса).
    pub fn forget(&mut self, paths: &[String]) -> rusqlite::Result<()> {
        let tx = self.conn.transaction()?;
        {
            let mut st = tx.prepare("DELETE FROM files WHERE path = ?1")?;
            for p in paths {
                st.execute([p])?;
            }
        }
        tx.commit()
    }

    /// Файл переименован или перенесён: правим запись, поиск по содержимому продолжает его находить.
    pub fn rename_path(&mut self, old: &str, new: &str) -> rusqlite::Result<()> {
        let name = Path::new(new).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let ext = ext_of(&name);
        let tx = self.conn.transaction()?;
        tx.execute("DELETE FROM files WHERE path = ?1", [new])?;
        tx.execute("UPDATE files SET path = ?1, name = ?2, ext = ?3 WHERE path = ?4", params![new, name, ext, old])?;
        tx.commit()
    }

    pub fn clear_index(&mut self) -> rusqlite::Result<u64> {
        let n: u64 = self.conn.query_row("SELECT COUNT(*) FROM files", [], |r| r.get(0))?;
        self.conn.execute("DELETE FROM files", [])?;
        self.conn.execute("INSERT INTO files_fts(files_fts) VALUES('optimize')", [])?;
        Ok(n)
    }

    pub fn stats(&self) -> Stats {
        let (files, bytes): (u64, u64) =
            self.conn.query_row("SELECT COUNT(*), COALESCE(SUM(size), 0) FROM files", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap_or((0, 0));
        let db_bytes = self.conn.path().map(db_size).unwrap_or(0);
        Stats { files, bytes, db_bytes }
    }

    /// Сжимает индекс: сливает сегменты поиска и возвращает место диску. Возвращает размер до и после.
    pub fn optimize(&mut self) -> rusqlite::Result<(u64, u64)> {
        let before = self.stats().db_bytes;
        self.conn.execute("INSERT INTO files_fts(files_fts) VALUES('optimize')", [])?;
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        self.conn.execute_batch("VACUUM")?;
        let _ = self.conn.query_row("PRAGMA wal_checkpoint(TRUNCATE)", [], |_| Ok(()));
        Ok((before, self.stats().db_bytes))
    }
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
    fn fts5_available_and_rename() {
        let mut db = Db::memory().unwrap();
        db.conn
            .execute("INSERT INTO files(path,name,ext,size,mtime,ctime,content,indexed_at) VALUES('/a/x.txt','x.txt','.txt',3,1,1,'договор',1)", [])
            .unwrap();
        let n: i64 = db.conn.query_row("SELECT COUNT(*) FROM files_fts WHERE files_fts MATCH 'договор'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        db.rename_path("/a/x.txt", "/b/y.md").unwrap();
        let (name, ext): (String, String) = db.conn.query_row("SELECT name, ext FROM files", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((name.as_str(), ext.as_str()), ("y.md", ".md"));
        let n: i64 = db.conn.query_row("SELECT COUNT(*) FROM files_fts WHERE files_fts MATCH 'договор'", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
        db.forget(&["/b/y.md".into()]).unwrap();
        assert_eq!(db.stats().files, 0);
    }
}
