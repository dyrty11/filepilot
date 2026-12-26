//! Полнотекстовый индекс на tantivy. SQLite хранит файлы и их текст, здесь только обратный индекс: слова → номера файлов (`files.id`).
//! Фильтры (тип, размер, дата, папка) лежат в индексе быстрыми полями, поэтому поиск с ними не теряет результаты.

use std::ops::Bound;
use std::path::{Path, PathBuf};
use std::time::Duration;
use tantivy::collector::TopDocs;
use tantivy::directory::MmapDirectory;
use tantivy::query::{AllQuery, BooleanQuery, Occur, PhraseQuery, Query, RangeQuery, RegexQuery, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, NumericOptions, Schema, Value, STORED, STRING, TEXT};
use tantivy::{doc, Index, IndexReader, IndexWriter, ReloadPolicy, TantivyDocument, Term};

pub type Res<T> = Result<T, tantivy::TantivyError>;

/// «Ё» и «е» считаются одной буквой, как и раньше в поиске по индексу.
pub fn fold(s: &str) -> String {
    s.replace(['ё', 'Ё'], "е")
}

/// Слова текста так, как их режет индекс: по всему, что не буква и не цифра, в нижнем регистре.
pub fn terms(s: &str) -> Vec<String> {
    fold(s).to_lowercase().split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_string).collect()
}

/// Папка для сравнения: единый разделитель, без хвостового, в нижнем регистре.
pub fn norm_dir(s: &str) -> String {
    let s = if cfg!(windows) { s.replace('/', "\\") } else { s.to_string() };
    s.trim_end_matches(['\\', '/']).to_lowercase()
}

/// Все папки над файлом: `C:\a\b\x.txt` → `c:`, `c:\a`, `c:\a\b`.
fn ancestors(path: &str) -> Vec<String> {
    path.char_indices().filter(|(_, c)| *c == '/' || *c == '\\').map(|(i, _)| norm_dir(&path[..i])).collect()
}

#[derive(Clone, Copy)]
pub struct Fields {
    pub id: Field,
    pub name: Field,
    pub content: Field,
    pub ext: Field,
    pub size: Field,
    pub mtime: Field,
    pub dirs: Field,
}

fn schema() -> (Schema, Fields) {
    let mut b = Schema::builder();
    let num = NumericOptions::default().set_indexed().set_fast();
    let f = Fields {
        id: b.add_u64_field("id", num.clone().set_stored()),
        name: b.add_text_field("name", TEXT),
        content: b.add_text_field("content", TEXT),
        ext: b.add_text_field("ext", STRING),
        size: b.add_u64_field("size", num.clone()),
        mtime: b.add_u64_field("mtime", num),
        dirs: b.add_text_field("dirs", STRING),
    };
    let _ = STORED;
    (b.build(), f)
}

/// Файл для индекса. `content` без текста (облачная заглушка, бинарный файл) — ищется только по имени.
pub struct Doc {
    pub id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: u64,
    pub mtime: f64,
    pub content: Option<String>,
}

pub struct Fts {
    index: Index,
    dir: Option<PathBuf>,
    pub f: Fields,
}

fn busy(e: &tantivy::TantivyError) -> bool {
    matches!(e, tantivy::TantivyError::LockFailure(..))
}

impl Fts {
    pub fn open(dir: &Path) -> Res<Fts> {
        let (s, f) = schema();
        std::fs::create_dir_all(dir).map_err(|e| tantivy::TantivyError::SystemError(e.to_string()))?;
        let index = Index::open_or_create(MmapDirectory::open(dir)?, s)?;
        Ok(Fts { index, dir: Some(dir.to_path_buf()), f })
    }

    pub fn memory() -> Fts {
        let (s, f) = schema();
        Fts { index: Index::create_in_ram(s), dir: None, f }
    }

    /// Писать может один за раз; если индекс занят другим потоком или программой, ждём (как busy_timeout у SQLite).
    fn writer(&self) -> Res<IndexWriter> {
        let mut tries = 0;
        loop {
            match self.index.writer_with_num_threads(2, 100_000_000) {
                Ok(w) => return Ok(w),
                Err(e) if busy(&e) && tries < 300 => {
                    tries += 1;
                    std::thread::sleep(Duration::from_millis(100));
                }
                Err(e) => return Err(e),
            }
        }
    }

    fn reader(&self) -> Res<IndexReader> {
        self.index.reader_builder().reload_policy(ReloadPolicy::Manual).try_into()
    }

    fn make(&self, d: &Doc) -> TantivyDocument {
        let f = &self.f;
        let mut t = doc!(f.id => d.id as u64, f.name => fold(&d.name), f.ext => d.ext.as_str(), f.size => d.size, f.mtime => d.mtime.max(0.0) as u64);
        if let Some(c) = &d.content {
            t.add_text(f.content, fold(c));
        }
        for a in ancestors(&d.path) {
            t.add_text(f.dirs, a);
        }
        t
    }

    /// Записывает (или заменяет) файлы одним коммитом.
    pub fn put(&self, docs: &[Doc]) -> Res<()> {
        if docs.is_empty() {
            return Ok(());
        }
        let mut w = self.writer()?;
        for d in docs {
            w.delete_term(Term::from_field_u64(self.f.id, d.id as u64));
            w.add_document(self.make(d))?;
        }
        w.commit()?;
        Ok(())
    }

    pub fn remove(&self, ids: &[i64]) -> Res<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let mut w = self.writer()?;
        for id in ids {
            w.delete_term(Term::from_field_u64(self.f.id, *id as u64));
        }
        w.commit()?;
        Ok(())
    }

    pub fn clear(&self) -> Res<()> {
        let mut w = self.writer()?;
        w.delete_all_documents()?;
        w.commit()?;
        Ok(())
    }

    /// Сколько файлов в индексе.
    pub fn count(&self) -> u64 {
        self.reader().map(|r| r.searcher().num_docs()).unwrap_or(0)
    }

    /// Номера файлов по запросу, лучшие первыми.
    pub fn find(&self, q: &dyn Query, limit: usize) -> Res<Vec<i64>> {
        let searcher = self.reader()?.searcher();
        let top = searcher.search(q, &TopDocs::with_limit(limit.max(1)))?;
        let mut ids = Vec::with_capacity(top.len());
        for (_, addr) in top {
            let d: TantivyDocument = searcher.doc(addr)?;
            if let Some(id) = d.get_first(self.f.id).and_then(|v| v.as_u64()) {
                ids.push(id as i64);
            }
        }
        Ok(ids)
    }

    /// Сливает сегменты в один и чистит лишние файлы.
    pub fn compact(&self) -> Res<()> {
        let ids = self.index.searchable_segment_ids()?;
        let mut w = self.writer()?;
        if ids.len() > 1 {
            let _ = w.merge(&ids).wait();
        }
        let _ = w.garbage_collect_files().wait();
        Ok(())
    }

    /// Размер файлов индекса на диске.
    pub fn bytes(&self) -> u64 {
        let Some(d) = &self.dir else { return 0 };
        std::fs::read_dir(d).map(|r| r.filter_map(|e| e.ok()).filter_map(|e| e.metadata().ok()).filter(|m| m.is_file()).map(|m| m.len()).sum()).unwrap_or(0)
    }

    // ---- части запросов ----

    /// Слово или его начало («догов» найдёт «договор») в одном из полей.
    pub fn word(&self, w: &str, fields: &[Field]) -> Box<dyn Query> {
        let clauses: Vec<(Occur, Box<dyn Query>)> = fields
            .iter()
            .map(|&fl| {
                let q: Box<dyn Query> = if w.chars().count() > 1 {
                    match RegexQuery::from_pattern(&format!("{}.*", regex::escape(w)), fl) {
                        Ok(r) => Box::new(r),
                        Err(_) => Box::new(TermQuery::new(Term::from_field_text(fl, w), IndexRecordOption::Basic)),
                    }
                } else {
                    Box::new(TermQuery::new(Term::from_field_text(fl, w), IndexRecordOption::Basic))
                };
                (Occur::Should, q)
            })
            .collect();
        Box::new(BooleanQuery::new(clauses))
    }

    /// Точная фраза в одном из полей.
    pub fn phrase(&self, words: &[String], fields: &[Field]) -> Box<dyn Query> {
        let clauses: Vec<(Occur, Box<dyn Query>)> = fields
            .iter()
            .map(|&fl| {
                let q: Box<dyn Query> = if words.len() == 1 {
                    Box::new(TermQuery::new(Term::from_field_text(fl, &words[0]), IndexRecordOption::Basic))
                } else {
                    Box::new(PhraseQuery::new(words.iter().map(|w| Term::from_field_text(fl, w)).collect()))
                };
                (Occur::Should, q)
            })
            .collect();
        Box::new(BooleanQuery::new(clauses))
    }

    pub fn all(&self) -> Box<dyn Query> {
        Box::new(AllQuery)
    }

    pub fn ext_in(&self, exts: &[String]) -> Box<dyn Query> {
        let clauses: Vec<(Occur, Box<dyn Query>)> = exts
            .iter()
            .map(|e| (Occur::Should, Box::new(TermQuery::new(Term::from_field_text(self.f.ext, e), IndexRecordOption::Basic)) as Box<dyn Query>))
            .collect();
        Box::new(BooleanQuery::new(clauses))
    }

    pub fn range(&self, field: Field, lo: Option<u64>, hi: Option<u64>) -> Box<dyn Query> {
        let b = |v: Option<u64>| v.map_or(Bound::Unbounded, |x| Bound::Included(Term::from_field_u64(field, x)));
        Box::new(RangeQuery::new(b(lo), b(hi)))
    }

    pub fn in_folder(&self, folder: &str) -> Box<dyn Query> {
        Box::new(TermQuery::new(Term::from_field_text(self.f.dirs, &norm_dir(folder)), IndexRecordOption::Basic))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn terms_and_dirs() {
        assert_eq!(terms("Ёлка_и Договор-2024.TXT"), ["елка", "и", "договор", "2024", "txt"]);
        assert_eq!(ancestors("C:\\a\\b\\x.txt"), ["c:", "c:\\a", "c:\\a\\b"]);
        assert_eq!(ancestors("/d/x.txt"), vec![String::new(), norm_dir("/d")]);
    }

    #[test]
    fn put_find_remove() {
        let ft = Fts::memory();
        let d = |id: i64, path: &str, text: &str| Doc {
            id,
            path: path.into(),
            name: path.rsplit('/').next().unwrap().into(),
            ext: ".txt".into(),
            size: 10 * id as u64,
            mtime: 100.0,
            content: Some(text.into()),
        };
        ft.put(&[d(1, "/a/x.txt", "Договор аренды"), d(2, "/b/y.txt", "список покупок")]).unwrap();
        assert_eq!(ft.count(), 2);
        let q = ft.word("догов", &[ft.f.content]);
        assert_eq!(ft.find(&*q, 10).unwrap(), vec![1]);
        let q = ft.phrase(&["списко".into()], &[ft.f.content]);
        assert!(ft.find(&*q, 10).unwrap().is_empty());
        let q = ft.range(ft.f.size, Some(15), None);
        assert_eq!(ft.find(&*q, 10).unwrap(), vec![2]);
        let q = ft.in_folder("/a/");
        assert_eq!(ft.find(&*q, 10).unwrap(), vec![1]);
        ft.put(&[d(1, "/a/x.txt", "новый текст")]).unwrap();
        assert_eq!(ft.count(), 2);
        ft.remove(&[1]).unwrap();
        assert_eq!(ft.count(), 1);
        ft.clear().unwrap();
        assert_eq!(ft.count(), 0);
    }
}
