//! Правила сортировки: перенос, архивация (zip) и отправка в корзину. Постоянного удаления нет намеренно.

use crate::config::{self, now};
use crate::db::Db;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    #[default]
    Move,
    Archive,
    Trash,
}

impl Action {
    pub const ALL: [Action; 3] = [Action::Move, Action::Archive, Action::Trash];
    pub fn label(self) -> &'static str {
        match self {
            Action::Move => "Переместить",
            Action::Archive => "Архивировать (zip)",
            Action::Trash => "В корзину",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub name: String,
    pub action: Action,
    pub folder: Option<String>,
    pub ext: Vec<String>,
    pub older_than_days: Option<u32>,
    pub pattern: Option<String>,
    pub dest: Option<String>,
    pub enabled: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Rule { name: String::new(), action: Action::Move, folder: None, ext: vec![], older_than_days: None, pattern: None, dest: None, enabled: true }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct RulesFile {
    #[serde(default)]
    rules: Vec<serde_json::Value>,
}

impl Rule {
    /// Текст ошибки или None, если правило корректно.
    pub fn validate(&self) -> Option<&'static str> {
        if self.name.trim().is_empty() {
            return Some("Укажите имя правила.");
        }
        if self.folder.as_deref().is_none_or(|f| f.trim().is_empty()) {
            return Some("Укажите папку-источник.");
        }
        if self.action != Action::Trash && self.dest.as_deref().is_none_or(|f| f.trim().is_empty()) {
            return Some("Укажите папку назначения.");
        }
        if self.ext.is_empty() && self.pattern.as_deref().is_none_or(str::is_empty) && self.older_than_days.is_none() {
            return Some("Задайте хотя бы одно условие: расширения, шаблон имени или возраст файла.");
        }
        None
    }
}

pub fn load_rules() -> Vec<Rule> {
    let Ok(text) = std::fs::read_to_string(config::rules_path()) else { return vec![] };
    parse_rules(&text)
}

pub fn parse_rules(text: &str) -> Vec<Rule> {
    let Ok(f) = serde_json::from_str::<RulesFile>(text) else { return vec![] };
    f.rules.into_iter().filter_map(|v| serde_json::from_value(v).ok()).collect()
}

pub fn save_rules(rules: &[Rule]) -> std::io::Result<()> {
    config::ensure_dirs();
    let p = config::rules_path();
    let tmp = p.with_extension("tmp");
    std::fs::write(&tmp, serde_json::to_string_pretty(&serde_json::json!({ "rules": rules })).unwrap_or_default())?;
    std::fs::rename(&tmp, &p)
}

fn norm(p: &str) -> String {
    let s = p.replace('\\', "/");
    let s = s.trim_end_matches('/').to_string();
    if cfg!(windows) {
        s.to_lowercase()
    } else {
        s
    }
}

pub fn inside(path: &str, folder: &str) -> bool {
    let (p, f) = (norm(path), norm(folder));
    p.starts_with(&format!("{f}/"))
}

/// Шаблон имени: * и ? без учёта регистра.
pub fn glob_match(pattern: &str, name: &str) -> bool {
    globset::GlobBuilder::new(&pattern.to_lowercase())
        .literal_separator(false)
        .build()
        .map(|g| g.compile_matcher().is_match(name.to_lowercase()))
        .unwrap_or(false)
}

pub struct Row {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub mtime: f64,
}

pub fn matches(rule: &Rule, row: &Row) -> bool {
    if rule.folder.as_deref().is_some_and(|f| !f.is_empty() && !inside(&row.path, f)) {
        return false;
    }
    if rule.action != Action::Trash && rule.dest.as_deref().is_some_and(|d| !d.is_empty() && inside(&row.path, d)) {
        return false; // файл уже лежит в папке назначения
    }
    if !rule.ext.is_empty() {
        let ext = crate::db::ext_of(&row.name);
        if !rule.ext.iter().any(|e| (if e.starts_with('.') { e.to_lowercase() } else { format!(".{}", e.to_lowercase()) }) == ext) {
            return false;
        }
    }
    if rule.pattern.as_deref().is_some_and(|p| !p.is_empty() && !glob_match(p, &row.name)) {
        return false;
    }
    if rule.older_than_days.is_some_and(|d| (now() - row.mtime) / 86400.0 < d as f64) {
        return false;
    }
    true
}

pub fn plan(db: &Db, rule: &Rule) -> Vec<Row> {
    let Ok(mut st) = db.conn.prepare("SELECT path, name, size, mtime FROM files") else { return vec![] };
    let rows = st.query_map([], |r| {
        Ok(Row { path: r.get(0)?, name: r.get(1)?, size: r.get::<_, Option<i64>>(2)?.unwrap_or(0) as u64, mtime: r.get::<_, Option<f64>>(3)?.unwrap_or(0.0) })
    });
    rows.map(|r| r.filter_map(Result::ok).filter(|row| matches(rule, row)).collect()).unwrap_or_default()
}

/// Свободное имя рядом: report.pdf → report (1).pdf. Существующие файлы не затираются.
pub fn unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = path.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (1..).map(|i| path.with_file_name(format!("{stem} ({i}){ext}"))).find(|c| !c.exists()).unwrap()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Done {
    pub file: String,
    pub action: Action,
    pub dest: Option<String>,
    pub size: u64,
    pub error: Option<String>,
}

fn archive(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::io::Write;
    let mut z = zip::ZipWriter::new(File::create(dst)?);
    let opts = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    z.start_file(src.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(), opts).map_err(std::io::Error::other)?;
    z.write_all(&std::fs::read(src)?)?;
    z.finish().map_err(std::io::Error::other)?;
    Ok(())
}

/// Перенос с запасным путём: между дисками rename не работает, тогда копируем и удаляем.
pub fn move_file(src: &Path, dst: &Path) -> std::io::Result<()> {
    if std::fs::rename(src, dst).is_ok() {
        return Ok(());
    }
    std::fs::copy(src, dst)?;
    std::fs::remove_file(src)
}

/// Выполняет правило. В пробном режиме ничего не меняет, а возвращает план действий.
pub fn apply(db: &mut Db, rule: &Rule, dry_run: bool, cancel: &AtomicBool, on_progress: &mut dyn FnMut(usize, usize)) -> Result<Vec<Done>, String> {
    if let Some(e) = rule.validate() {
        return Err(e.to_string());
    }
    let items = plan(db, rule);
    let mut out = Vec::new();
    let mut changed = Vec::new();
    for (i, item) in items.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        on_progress(i + 1, items.len());
        let src = Path::new(&item.path);
        if !src.exists() {
            continue;
        }
        let dir = rule.dest.as_deref().unwrap_or("");
        let mut dst = match rule.action {
            Action::Move => Some(Path::new(dir).join(&item.name)),
            Action::Archive => Some(Path::new(dir).join(format!("{}.zip", item.name))),
            Action::Trash => None,
        };
        let mut done =
            Done { file: item.path.clone(), action: rule.action, dest: dst.as_ref().map(|d| d.to_string_lossy().into_owned()), size: item.size, error: None };
        if !dry_run {
            let r: Result<(), String> = (|| {
                match rule.action {
                    Action::Trash => trash::delete(src).map_err(|e| e.to_string())?,
                    Action::Move => {
                        let d = dst.as_mut().unwrap();
                        std::fs::create_dir_all(d.parent().unwrap()).map_err(|e| e.to_string())?;
                        *d = unique_path(d);
                        move_file(src, d).map_err(|e| e.to_string())?;
                    }
                    Action::Archive => {
                        let d = dst.as_mut().unwrap();
                        std::fs::create_dir_all(d.parent().unwrap()).map_err(|e| e.to_string())?;
                        *d = unique_path(d);
                        archive(src, d).map_err(|e| e.to_string())?;
                        trash::delete(src).map_err(|e| e.to_string())?;
                    }
                }
                Ok(())
            })();
            match r {
                Ok(()) => {
                    changed.push(item.path.clone());
                    done.dest = dst.map(|d| d.to_string_lossy().into_owned());
                }
                Err(e) => done.error = Some(e),
            }
        }
        out.push(done);
    }
    if !changed.is_empty() {
        let _ = db.forget(&changed);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::indexer::index_folders;
    use std::fs;

    fn rule(dir: &Path) -> Rule {
        Rule {
            name: "pdf".into(),
            action: Action::Move,
            folder: Some(dir.join("in").to_string_lossy().into_owned()),
            ext: vec!["pdf".into()],
            dest: Some(dir.join("out").to_string_lossy().into_owned()),
            ..Rule::default()
        }
    }

    fn setup() -> (tempfile::TempDir, Db) {
        let d = tempfile::tempdir().unwrap();
        fs::create_dir_all(d.path().join("in")).unwrap();
        fs::create_dir_all(d.path().join("out")).unwrap();
        fs::write(d.path().join("in/a.pdf"), "1").unwrap();
        fs::write(d.path().join("in/b.PDF"), "2").unwrap();
        fs::write(d.path().join("in/c.txt"), "3").unwrap();
        fs::write(d.path().join("out/a.pdf"), "old").unwrap();
        let mut db = Db::memory().unwrap();
        let c = AtomicBool::new(false);
        index_folders(&mut db, &[d.path().to_string_lossy().into_owned()], &[], &c, &mut |_, _, _| {}).unwrap();
        (d, db)
    }

    #[test]
    fn validation() {
        let mut r = Rule { name: "x".into(), ..Rule::default() };
        assert_eq!(r.validate(), Some("Укажите папку-источник."));
        r.folder = Some("/a".into());
        assert_eq!(r.validate(), Some("Укажите папку назначения."));
        r.action = Action::Trash;
        assert_eq!(r.validate(), Some("Задайте хотя бы одно условие: расширения, шаблон имени или возраст файла."));
        r.pattern = Some("*.tmp".into());
        assert_eq!(r.validate(), None);
    }

    #[test]
    fn dry_run_changes_nothing_then_apply_moves() {
        let (d, mut db) = setup();
        let r = rule(d.path());
        let c = AtomicBool::new(false);
        let plan = apply(&mut db, &r, true, &c, &mut |_, _| {}).unwrap();
        assert_eq!(plan.len(), 2);
        assert!(d.path().join("in/a.pdf").exists());

        let done = apply(&mut db, &r, false, &c, &mut |_, _| {}).unwrap();
        assert_eq!(done.len(), 2);
        assert!(done.iter().all(|x| x.error.is_none()), "{done:?}");
        assert!(!d.path().join("in/a.pdf").exists());
        assert_eq!(fs::read_to_string(d.path().join("out/a.pdf")).unwrap(), "old"); // чужой файл не затёрт
        assert_eq!(fs::read_to_string(d.path().join("out/a (1).pdf")).unwrap(), "1");
        assert!(d.path().join("in/c.txt").exists());
        assert_eq!(plan_len(&db, &r), 0);
    }

    fn plan_len(db: &Db, r: &Rule) -> usize {
        plan(db, r).len()
    }

    #[test]
    fn json_compat() {
        let rs = parse_rules(
            r#"{"rules":[{"name":"a","action":"archive","folder":"C:\\x","ext":["pdf"],"older_than_days":30,"pattern":null,"dest":"D:\\y","enabled":false},{"action":"nonsense"}]}"#,
        );
        assert_eq!(rs.len(), 1);
        assert_eq!(rs[0].action, Action::Archive);
        assert!(!rs[0].enabled);
        assert_eq!(rs[0].older_than_days, Some(30));
    }

    #[test]
    fn unique_and_glob() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.pdf");
        assert_eq!(unique_path(&p), p);
        fs::write(&p, "x").unwrap();
        assert_eq!(unique_path(&p), d.path().join("r (1).pdf"));
        assert!(glob_match("*.TMP", "a.tmp"));
        assert!(!glob_match("a?", "abc"));
    }

    #[test]
    fn archive_makes_zip() {
        let (d, mut db) = setup();
        let mut r = rule(d.path());
        r.action = Action::Archive;
        r.ext = vec!["txt".into()];
        let c = AtomicBool::new(false);
        let done = apply(&mut db, &r, false, &c, &mut |_, _| {}).unwrap();
        // исходник уходит в корзину (на сервере без корзины может быть ошибка), но zip создан
        assert_eq!(done.len(), 1);
        let z = zip::ZipArchive::new(File::open(d.path().join("out/c.txt.zip")).unwrap()).unwrap();
        assert_eq!(z.len(), 1);
    }
}
