//! Поиск по содержимому (tantivy) с фильтрами и операторами в строке запроса. Подсветка помечается служебными символами.

use crate::config::now;
use crate::db::Db;
use crate::fts::{terms, Fts};
use regex::Regex;
use rusqlite::types::Value;
use std::sync::OnceLock;
use tantivy::query::{BooleanQuery, Occur, Query};
use tantivy::schema::Field;

pub const HL_START: char = '\u{2}';
pub const HL_END: char = '\u{3}';

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Filters {
    pub exts: Vec<String>,
    pub min_kb: Option<u64>,
    pub max_kb: Option<u64>,
    pub older_days: Option<u32>,
    pub newer_days: Option<u32>,
    pub folder: Option<String>,
    pub name: Option<String>,
}

impl Filters {
    pub fn active(&self) -> bool {
        !self.exts.is_empty()
            || self.min_kb.is_some()
            || self.max_kb.is_some()
            || self.older_days.is_some()
            || self.newer_days.is_some()
            || self.folder.is_some()
            || self.name.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mtime: f64,
    pub snippet: String,
}

fn rx(cell: &'static OnceLock<Regex>, pat: &str) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pat).unwrap())
}

/// «pdf, docx; .txt» → [".pdf", ".docx", ".txt"]
pub fn parse_exts(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || c == ',' || c == ';')
        .map(|e| e.trim().to_lowercase())
        .map(|e| e.trim_start_matches('*').to_string())
        .filter(|e| !e.is_empty())
        .map(|e| if e.starts_with('.') { e } else { format!(".{e}") })
        .collect()
}

/// «5mb» → 5120, «100kb» → 100, «2» → 2048 (без единицы считаем мегабайты).
pub fn size_kb(text: &str) -> Option<u64> {
    static R: OnceLock<Regex> = OnceLock::new();
    let m = rx(&R, r"(?i)^(\d+(?:[.,]\d+)?)\s*(kb|кб|mb|мб|gb|гб)?$").captures(text.trim())?;
    let num: f64 = m[1].replace(',', ".").parse().ok()?;
    let unit = m.get(2).map(|u| u.as_str().to_lowercase()).unwrap_or_else(|| "mb".into());
    let k = match unit.as_str() {
        "kb" | "кб" => 1.0,
        "mb" | "мб" => 1024.0,
        _ => 1024.0 * 1024.0,
    };
    Some(((num * k) as u64).max(1))
}

/// Достаёт из строки операторы ext: name: in: older: newer: bigger: smaller:. Фразы в кавычках не трогает.
pub fn parse_operators(query: &str) -> (String, Filters) {
    static R: OnceLock<Regex> = OnceLock::new();
    static WS: OnceLock<Regex> = OnceLock::new();
    let re = rx(&R, r#"(?i)"[^"]*"|(?:^|\s)(ext|in|name|older|newer|bigger|smaller):(?:"([^"]*)"|(\S+))"#);
    let mut ops = Filters::default();
    let text = re.replace_all(query, |c: &regex::Captures| {
        let Some(key) = c.get(1) else { return c[0].to_string() };
        let val = c.get(2).or(c.get(3)).map(|m| m.as_str().trim().to_string()).unwrap_or_default();
        let days = |v: &str| v.parse::<u32>().ok().filter(|d| *d > 0);
        match key.as_str().to_lowercase().as_str() {
            "ext" => ops.exts = parse_exts(&val),
            "name" => ops.name = Some(val).filter(|v| !v.is_empty()),
            "in" => ops.folder = Some(val).filter(|v| !v.is_empty()),
            "older" => ops.older_days = days(&val),
            "newer" => ops.newer_days = days(&val),
            "bigger" => ops.min_kb = size_kb(&val),
            "smaller" => ops.max_kb = size_kb(&val),
            _ => {}
        }
        " ".to_string()
    });
    (rx(&WS, r"\s+").replace_all(&text, " ").trim().to_string(), ops)
}

/// Оператор в строке поиска сильнее поля в панели фильтров.
pub fn merge_filters(base: &Filters, ops: &Filters) -> Filters {
    Filters {
        exts: if ops.exts.is_empty() { base.exts.clone() } else { ops.exts.clone() },
        min_kb: ops.min_kb.or(base.min_kb),
        max_kb: ops.max_kb.or(base.max_kb),
        older_days: ops.older_days.or(base.older_days),
        newer_days: ops.newer_days.or(base.newer_days),
        folder: ops.folder.clone().or_else(|| base.folder.clone()),
        name: ops.name.clone().or_else(|| base.name.clone()),
    }
}

fn is_op(s: &str) -> bool {
    matches!(s, "AND" | "OR" | "NOT")
}

fn words(s: &str) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r"\w+").find_iter(s).map(|m| m.as_str().to_string()).collect()
}

fn tokens(q: &str) -> Vec<String> {
    static R: OnceLock<Regex> = OnceLock::new();
    rx(&R, r#""[^"]+"|\S+"#).find_iter(q).map(|m| m.as_str().to_string()).collect()
}

/// Строка поиска → запрос индекса. Слова дополняются до префиксов («догов» найдёт «договор»), кавычки — точная фраза, AND/OR/NOT работают.
/// `None`, если в строке нет ни одного слова.
fn text_query(ft: &Fts, q: &str, fields: &[Field]) -> Option<Box<dyn Query>> {
    let mut groups: Vec<Vec<(Occur, Box<dyn Query>)>> = vec![Vec::new()];
    let mut negate = false;
    let add = |groups: &mut Vec<Vec<(Occur, Box<dyn Query>)>>, negate: &mut bool, query: Box<dyn Query>| {
        let occur = if std::mem::take(negate) { Occur::MustNot } else { Occur::Must };
        groups.last_mut().expect("есть группа").push((occur, query));
    };
    for tok in tokens(q) {
        if tok.len() > 2 && tok.starts_with('"') && tok.ends_with('"') {
            let w = terms(&tok[1..tok.len() - 1]);
            if !w.is_empty() {
                add(&mut groups, &mut negate, ft.phrase(&w, fields));
            }
        } else if is_op(&tok) {
            match tok.as_str() {
                "OR" if groups.last().is_some_and(|g| !g.is_empty()) => groups.push(Vec::new()),
                "NOT" => negate = true,
                _ => {}
            }
        } else {
            for w in terms(&tok) {
                add(&mut groups, &mut negate, ft.word(&w, fields));
            }
        }
    }
    let mut parts: Vec<Box<dyn Query>> = Vec::new();
    for mut g in groups.into_iter().filter(|g| !g.is_empty()) {
        if g.iter().all(|(o, _)| *o == Occur::MustNot) {
            g.push((Occur::Must, ft.all()));
        }
        parts.push(Box::new(BooleanQuery::new(g)));
    }
    match parts.len() {
        0 => None,
        1 => parts.pop(),
        _ => Some(Box::new(BooleanQuery::new(parts.into_iter().map(|p| (Occur::Should, p)).collect()))),
    }
}

/// Условия фильтров для индекса.
fn filter_clauses(ft: &Fts, f: &Filters) -> Vec<(Occur, Box<dyn Query>)> {
    let mut c: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    if !f.exts.is_empty() {
        c.push((Occur::Must, ft.ext_in(&f.exts)));
    }
    if f.min_kb.is_some() || f.max_kb.is_some() {
        c.push((Occur::Must, ft.range(ft.f.size, f.min_kb.map(|k| k * 1024), f.max_kb.map(|k| k * 1024))));
    }
    let day = |d: u32| (now() - d as f64 * 86400.0).max(0.0) as u64;
    if f.older_days.is_some() || f.newer_days.is_some() {
        c.push((Occur::Must, ft.range(ft.f.mtime, f.newer_days.map(day), f.older_days.map(day))));
    }
    if let Some(folder) = &f.folder {
        c.push((Occur::Must, ft.in_folder(folder)));
    }
    c
}

/// Сколько символов текста просматриваем в поисках места для выдержки.
const SNIPPET_SCAN: usize = 200_000;

/// Выдержка вокруг первого совпадения, совпадения помечены `HL_START`/`HL_END`.
pub fn make_snippet(text: &str, query: &str) -> String {
    let ms = find_matches(text, query);
    let Some(&(first, _)) = ms.first() else { return String::new() };
    let start = text[..first].char_indices().rev().nth(59).map(|(i, _)| i).unwrap_or(0);
    let mut end = (first + 180).min(text.len());
    while !text.is_char_boundary(end) {
        end += 1;
    }
    let clean = |s: &str| s.replace(['\n', '\r', '\t'], " ");
    let mut out = String::new();
    if start > 0 {
        out.push('…');
    }
    let mut cur = start;
    for &(s, e) in ms.iter().filter(|(s, _)| *s >= start && *s < end) {
        let e = e.min(end);
        if s < cur {
            continue;
        }
        out.push_str(&clean(&text[cur..s]));
        out.push(HL_START);
        out.push_str(&clean(&text[s..e]));
        out.push(HL_END);
        cur = e;
    }
    out.push_str(&clean(&text[cur..end]));
    if end < text.len() {
        out.push('…');
    }
    out
}

/// Файлы по номерам из индекса, в том же порядке, с выдержками.
fn load_hits(db: &Db, ids: &[i64], query: &str) -> rusqlite::Result<Vec<Hit>> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let sql = format!("SELECT id, path, name, size, mtime, substr(content, 1, {SNIPPET_SCAN}) FROM files WHERE id IN ({})", vec!["?"; ids.len()].join(","));
    let mut st = db.conn.prepare(&sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(ids.iter()), |r| {
        let content: Option<String> = r.get(5)?;
        Ok((
            r.get::<_, i64>(0)?,
            Hit {
                path: r.get(1)?,
                name: r.get(2)?,
                size: r.get::<_, Option<i64>>(3)?.unwrap_or(0).max(0) as u64,
                mtime: r.get::<_, Option<f64>>(4)?.unwrap_or(0.0),
                snippet: content.map(|c| make_snippet(&c, query)).unwrap_or_default(),
            },
        ))
    })?;
    let mut by_id: std::collections::HashMap<i64, Hit> = rows.collect::<rusqlite::Result<_>>()?;
    Ok(ids.iter().filter_map(|i| by_id.remove(i)).collect())
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_")
}

fn where_clause(f: &Filters, params: &mut Vec<Value>) -> String {
    let mut cond: Vec<String> = Vec::new();
    if !f.exts.is_empty() {
        cond.push(format!("f.ext IN ({})", vec!["?"; f.exts.len()].join(",")));
        params.extend(f.exts.iter().map(|e| Value::Text(e.clone())));
    }
    if let Some(k) = f.min_kb {
        cond.push("f.size >= ?".into());
        params.push(Value::Integer((k * 1024) as i64));
    }
    if let Some(k) = f.max_kb {
        cond.push("f.size <= ?".into());
        params.push(Value::Integer((k * 1024) as i64));
    }
    if let Some(d) = f.older_days {
        cond.push("f.mtime <= ?".into());
        params.push(Value::Real(now() - d as f64 * 86400.0));
    }
    if let Some(d) = f.newer_days {
        cond.push("f.mtime >= ?".into());
        params.push(Value::Real(now() - d as f64 * 86400.0));
    }
    if let Some(folder) = &f.folder {
        let base = folder.trim_end_matches(['\\', '/']);
        cond.push("f.path LIKE ? ESCAPE '\\'".into());
        params.push(Value::Text(format!("{}{}%", like_escape(base), if cfg!(windows) { "\\\\" } else { "/" })));
    }
    if cond.is_empty() {
        String::new()
    } else {
        format!(" AND {}", cond.join(" AND "))
    }
}

fn run(db: &Db, sql: &str, params: Vec<Value>) -> rusqlite::Result<Vec<Hit>> {
    let mut st = db.conn.prepare(sql)?;
    let rows = st.query_map(rusqlite::params_from_iter(params), |r| {
        Ok(Hit {
            path: r.get(0)?,
            name: r.get(1)?,
            size: r.get::<_, Option<i64>>(2)?.unwrap_or(0).max(0) as u64,
            mtime: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0),
            snippet: r.get::<_, Option<String>>(4)?.unwrap_or_default(),
        })
    })?;
    rows.collect()
}

pub fn search(db: &Db, query: &str, filters: &Filters, limit: usize) -> Vec<Hit> {
    let (q, ops) = parse_operators(query);
    let f = merge_filters(filters, &ops);
    let lim = Value::Integer(limit as i64);
    if q.is_empty() && f.name.is_none() {
        if !f.active() {
            return Vec::new();
        }
        let mut p = Vec::new();
        let sql =
            format!("SELECT f.path, f.name, f.size, f.mtime, '' AS snippet FROM files f WHERE 1=1{} ORDER BY f.mtime DESC LIMIT ?", where_clause(&f, &mut p));
        p.push(lim);
        return run(db, &sql, p).unwrap_or_default();
    }

    let ft = &db.ft;
    let mut clauses: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    if let Some(tq) = text_query(ft, &q, &[ft.f.content, ft.f.name]) {
        clauses.push((Occur::Must, tq));
    }
    if let Some(nq) = f.name.as_deref().and_then(|n| text_query(ft, n, &[ft.f.name])) {
        clauses.push((Occur::Must, nq));
    }
    if !clauses.is_empty() {
        clauses.extend(filter_clauses(ft, &f));
        if let Ok(ids) = ft.find(&BooleanQuery::new(clauses), limit) {
            if let Ok(hits) = load_hits(db, &ids, &q) {
                return hits;
            }
        }
        // сбой индекса: ищем простым LIKE
    }
    let like = format!("%{}%", like_escape(&q));
    let mut p = vec![Value::Text(like.clone()), Value::Text(like)];
    let mut extra = String::new();
    let mut snippet = "substr(f.content, 1, 200)";
    if let Some(n) = &f.name {
        extra = " AND f.name LIKE ? ESCAPE '\\'".into();
        p.push(Value::Text(format!("%{}%", like_escape(n))));
        snippet = "''";
    }
    let sql = format!(
        "SELECT f.path, f.name, f.size, f.mtime, {snippet} AS snippet FROM files f WHERE (f.name LIKE ? ESCAPE '\\' OR f.content LIKE ? ESCAPE '\\'){extra}{} ORDER BY f.mtime DESC LIMIT ?",
        where_clause(&f, &mut p)
    );
    p.push(lim);
    run(db, &sql, p).unwrap_or_default()
}

pub const PREVIEW_LIMIT: usize = 300_000;

/// Текст файла из индекса (None, если файла нет в индексе).
/// Порядок результатов: по умолчанию по релевантности, как отдаёт поиск.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum SortBy {
    #[default]
    Relevance,
    Name,
    Size,
    Date,
}

/// Сортирует результаты. «По релевантности» порядок не меняет (его задаёт поиск); `desc` — от большего к меньшему.
pub fn sort_hits(hits: &mut [Hit], by: SortBy, desc: bool) {
    match by {
        SortBy::Relevance => return,
        SortBy::Name => hits.sort_by_key(|h| h.name.to_lowercase()),
        SortBy::Size => hits.sort_by_key(|h| h.size),
        SortBy::Date => hits.sort_by(|a, b| a.mtime.total_cmp(&b.mtime)),
    }
    if desc {
        hits.reverse();
    }
}

pub fn get_content(db: &Db, path: &str) -> Option<String> {
    db.conn
        .query_row("SELECT substr(content, 1, ?1) FROM files WHERE path = ?2", rusqlite::params![PREVIEW_LIMIT as i64, path], |r| r.get::<_, Option<String>>(0))
        .ok()
        .map(|c| c.unwrap_or_default())
}

pub fn query_words(query: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for tok in tokens(&parse_operators(query).0) {
        if is_op(&tok) {
            continue;
        }
        out.extend(words(&tok).into_iter().filter(|w| !is_op(&w.to_uppercase())));
    }
    out.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()).then(a.cmp(b)));
    out.dedup();
    out
}

/// Диапазоны [начало, конец) совпадений в тексте: слово и его продолжение, как в префиксном поиске. Индексы в байтах.
pub fn find_matches(text: &str, query: &str) -> Vec<(usize, usize)> {
    let ws = query_words(query);
    if ws.is_empty() || text.is_empty() {
        return Vec::new();
    }
    let pat = format!(r"(?i)(?:{})\w*", ws.iter().map(|w| regex::escape(w)).collect::<Vec<_>>().join("|"));
    match Regex::new(&pat) {
        Ok(r) => r.find_iter(text).map(|m| (m.start(), m.end())).collect(),
        Err(_) => Vec::new(),
    }
}

/// Сохраняет результаты в CSV (UTF-8 с BOM, разделитель «;»: открывается в Excel).
pub fn export_csv(rows: &[Hit], dest: &std::path::Path) -> std::io::Result<usize> {
    let mut out = String::from("\u{feff}Путь;Имя;Размер, байт;Изменён\r\n");
    for r in rows {
        out.push_str(&format!("{};{};{};{}\r\n", csv_cell(&r.path), csv_cell(&r.name), r.size, crate::config::format_time(r.mtime)));
    }
    std::fs::write(dest, out)?;
    Ok(rows.len())
}

pub fn csv_cell(s: &str) -> String {
    if s.contains([';', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s.to_string()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sorting() {
        let h = |n: &str, size: u64, mtime: f64| Hit { path: format!("/{n}"), name: n.into(), size, mtime, snippet: String::new() };
        let mut v = vec![h("b.txt", 20, 3.0), h("A.txt", 30, 1.0), h("c.txt", 10, 2.0)];
        sort_hits(&mut v, SortBy::Name, false);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A.txt", "b.txt", "c.txt"]);
        sort_hits(&mut v, SortBy::Size, true);
        assert_eq!(v.iter().map(|x| x.size).collect::<Vec<_>>(), [30, 20, 10]);
        sort_hits(&mut v, SortBy::Date, false);
        assert_eq!(v.iter().map(|x| x.name.as_str()).collect::<Vec<_>>(), ["A.txt", "c.txt", "b.txt"]);
        let before = v.clone();
        sort_hits(&mut v, SortBy::Relevance, true);
        assert_eq!(v, before);
    }

    use super::*;

    fn db() -> Db {
        let mut db = Db::memory().unwrap();
        let rows = [
            ("/d/договор.txt", "договор.txt", ".txt", 2048, 100.0, "Договор аренды офиса на 2024 год"),
            ("/d/отчёт.pdf", "отчёт.pdf", ".pdf", 9_000_000, 200.0, "Квартальный отчёт: продажи выросли"),
            ("/e/notes.md", "notes.md", ".md", 100, 300.0, "meeting notes about the contract"),
        ];
        let sep = std::path::MAIN_SEPARATOR.to_string();
        for (p, _, _, s, m, c) in rows {
            db.add_record(&p.replace('/', &sep), s, m, Some(c)).unwrap();
        }
        db
    }

    #[test]
    fn operators() {
        let (q, f) = parse_operators(r#"договор ext:pdf,docx bigger:5mb in:"C:\Мои" older:30"#);
        assert_eq!(q, "договор");
        assert_eq!(f.exts, vec![".pdf", ".docx"]);
        assert_eq!(f.min_kb, Some(5120));
        assert_eq!(f.folder.as_deref(), Some(r"C:\Мои"));
        assert_eq!(f.older_days, Some(30));
        let (q, f) = parse_operators(r#""ext:pdf" слово"#);
        assert_eq!(q, r#""ext:pdf" слово"#);
        assert!(!f.active());
    }

    #[test]
    fn sizes() {
        assert_eq!(size_kb("5mb"), Some(5120));
        assert_eq!(size_kb("100кб"), Some(100));
        assert_eq!(size_kb("2"), Some(2048));
        assert_eq!(size_kb("abc"), None);
    }

    #[test]
    fn query_words_only() {
        let ft = Fts::memory();
        assert!(text_query(&ft, "", &[ft.f.content]).is_none());
        assert!(text_query(&ft, "OR AND", &[ft.f.content]).is_none());
        assert!(text_query(&ft, "?! ...", &[ft.f.content]).is_none());
        assert!(text_query(&ft, "договор", &[ft.f.content]).is_some());
    }

    #[test]
    fn boolean_phrase_and_yo() {
        let mut db = Db::memory().unwrap();
        db.add_record("/a/1.txt", 10, 1.0, Some("Ёлка стоит в углу комнаты")).unwrap();
        db.add_record("/a/2.txt", 10, 1.0, Some("в углу стоит шкаф")).unwrap();
        db.add_record("/a/3.txt", 10, 1.0, Some("ничего общего")).unwrap();
        let n = |q: &str| search(&db, q, &Filters::default(), 10).len();
        assert_eq!(n("елка"), 1, "ё и е одно и то же");
        assert_eq!(n("ёлка"), 1);
        assert_eq!(n("стоит углу"), 2);
        assert_eq!(n("\"стоит в углу\""), 1);
        assert_eq!(n("\"в углу\""), 2);
        assert_eq!(n("елка OR шкаф"), 2);
        assert_eq!(n("стоит NOT елка"), 1);
        assert_eq!(n("NOT елка"), 2);
        assert_eq!(n("несуществующее"), 0);
    }

    #[test]
    fn snippet_marks_match() {
        let text = format!("{} слово договор аренды {}", "а ".repeat(100), "б ".repeat(100));
        let s = make_snippet(&text, "догов");
        assert!(s.starts_with('…') && s.ends_with('…'), "{s}");
        assert!(s.contains(&format!("{HL_START}договор{HL_END}")), "{s}");
        assert!(s.chars().count() < 300);
        assert_eq!(make_snippet("ничего", "догов"), "");
    }

    #[test]
    fn finds_by_prefix_and_filters() {
        let db = db();
        let r = search(&db, "догов", &Filters::default(), 10);
        assert_eq!(r.len(), 1);
        assert!(r[0].snippet.contains(HL_START));
        assert_eq!(search(&db, "ext:pdf", &Filters::default(), 10).len(), 1);
        assert_eq!(search(&db, "bigger:1mb", &Filters::default(), 10)[0].name, "отчёт.pdf");
        assert_eq!(search(&db, "name:notes", &Filters::default(), 10).len(), 1);
        assert_eq!(search(&db, "", &Filters::default(), 10).len(), 0);
        let sep = std::path::MAIN_SEPARATOR;
        assert_eq!(search(&db, &format!("contract in:{sep}e"), &Filters::default(), 10).len(), 1);
        assert_eq!(search(&db, &format!("contract in:{sep}d"), &Filters::default(), 10).len(), 0);
    }

    #[test]
    fn broken_query_falls_back_to_like() {
        let db = db();
        // голый символ-оператор FTS не должен ронять поиск
        let r = search(&db, "аренды*", &Filters::default(), 10);
        assert_eq!(r.len(), 1);
    }

    #[test]
    fn highlight_ranges() {
        let m = find_matches("Договор и договоры", "догов");
        assert_eq!(m.len(), 2);
        assert_eq!(&"Договор и договоры"[m[1].0..m[1].1], "договоры");
    }

    #[test]
    fn csv() {
        assert_eq!(csv_cell("a;b"), "\"a;b\"");
        assert_eq!(csv_cell("ok"), "ok");
    }
}
