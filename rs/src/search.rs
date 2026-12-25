//! Поиск по содержимому (FTS5) с фильтрами и операторами в строке запроса. Подсветка помечается служебными символами.

use crate::config::now;
use crate::db::Db;
use regex::Regex;
use rusqlite::types::Value;
use std::sync::OnceLock;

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

/// Слова дополняются до префиксов: «догов» найдёт «договор». Кавычки означают точную фразу.
pub fn build_fts_query(q: &str) -> String {
    let mut parts: Vec<String> = Vec::new();
    for tok in tokens(q) {
        if tok.len() > 2 && tok.starts_with('"') && tok.ends_with('"') {
            parts.push(format!("\"{}\"", tok[1..tok.len() - 1].replace('"', "")));
        } else if is_op(&tok) {
            parts.push(tok);
        } else {
            for w in words(&tok) {
                parts.push(if w.chars().count() > 1 { format!("\"{w}\"*") } else { format!("\"{w}\"") });
            }
        }
    }
    while parts.first().is_some_and(|p| is_op(p)) {
        parts.remove(0);
    }
    while parts.last().is_some_and(|p| is_op(p)) {
        parts.pop();
    }
    parts.join(" ")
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

    let mut fts = build_fts_query(&q);
    let name_fts = f.name.as_deref().map(build_fts_query).unwrap_or_default();
    if !name_fts.is_empty() {
        fts = if fts.is_empty() { format!("name : ({name_fts})") } else { format!("({fts}) AND name : ({name_fts})") };
    }
    if !fts.is_empty() {
        let mut p = vec![Value::Text(fts)];
        let sql = format!(
            "SELECT f.path, f.name, f.size, f.mtime, snippet(files_fts, 1, '{HL_START}', '{HL_END}', '…', 24) AS snippet \
             FROM files_fts JOIN files f ON f.id = files_fts.rowid WHERE files_fts MATCH ?{} ORDER BY rank LIMIT ?",
            where_clause(&f, &mut p)
        );
        p.push(lim.clone());
        if let Ok(v) = run(db, &sql, p) {
            return v;
        }
        // некорректный запрос: ищем простым LIKE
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
        let db = Db::memory().unwrap();
        let rows = [
            ("/d/договор.txt", "договор.txt", ".txt", 2048, 100.0, "Договор аренды офиса на 2024 год"),
            ("/d/отчёт.pdf", "отчёт.pdf", ".pdf", 9_000_000, 200.0, "Квартальный отчёт: продажи выросли"),
            ("/e/notes.md", "notes.md", ".md", 100, 300.0, "meeting notes about the contract"),
        ];
        let sep = std::path::MAIN_SEPARATOR.to_string();
        for (p, n, e, s, m, c) in rows {
            let p = p.replace('/', &sep);
            db.conn
                .execute(
                    "INSERT INTO files(path,name,ext,size,mtime,ctime,content,indexed_at) VALUES(?1,?2,?3,?4,?5,?5,?6,1)",
                    rusqlite::params![p, n, e, s, m, c],
                )
                .unwrap();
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
    fn fts_query() {
        assert_eq!(build_fts_query("догов арен"), "\"догов\"* \"арен\"*");
        assert_eq!(build_fts_query("\"точная фраза\""), "\"точная фраза\"");
        assert_eq!(build_fts_query("OR a OR"), "\"a\"");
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
