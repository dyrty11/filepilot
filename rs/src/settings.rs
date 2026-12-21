//! Настройки пользователя. Формат файла тот же, что у прежней версии (`settings.json`), поэтому настройки переходят сами.

use crate::config;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct SavedSearch {
    pub name: String,
    pub query: String,
    pub exts: String,
    pub min_kb: Option<u64>,
    pub max_kb: Option<u64>,
    pub older: Option<u32>,
    pub folder: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Settings {
    pub folders: Vec<String>,
    pub auto_index: bool,
    pub filters_enabled: bool,
    pub language: String,
    pub reindex_minutes: u32,
    pub check_updates: bool,
    pub last_update_check: f64,
    pub skipped_version: String,
    pub last_seen_version: String,
    pub saved_searches: Vec<SavedSearch>,
    pub history: Vec<String>,
    pub tray: bool,
    pub hotkey: bool,
    pub hotkey_seen: bool,
    pub exclude: Vec<String>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            folders: vec![],
            auto_index: false,
            filters_enabled: false,
            language: "auto".into(),
            reindex_minutes: 0,
            check_updates: true,
            last_update_check: 0.0,
            skipped_version: String::new(),
            last_seen_version: String::new(),
            saved_searches: vec![],
            history: vec![],
            tray: false,
            hotkey: false,
            hotkey_seen: false,
            exclude: vec![],
        }
    }
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(|v| v.as_array())
        .map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect())
        .unwrap_or_default()
}

impl Settings {
    /// Разбор JSON с запасом: неверные поля заменяются значениями по умолчанию, а не ломают загрузку.
    pub fn from_json(text: &str) -> Settings {
        let Ok(Value::Object(m)) = serde_json::from_str::<Value>(text) else { return Settings::default() };
        let b = |k: &str, d: bool| m.get(k).and_then(|v| v.as_bool()).unwrap_or(d);
        let s = |k: &str| m.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string();
        let lang = s("language");
        let minutes = m.get("reindex_minutes").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let mut history = strings(m.get("history"));
        history.truncate(20);
        Settings {
            folders: m.get("folders").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|x| x.as_str()).map(String::from).collect()).unwrap_or_default(),
            auto_index: b("auto_index", false),
            filters_enabled: b("filters_enabled", false),
            language: if lang == "ru" || lang == "en" { lang } else { "auto".into() },
            reindex_minutes: if matches!(minutes, 15 | 60 | 360) { minutes } else { 0 },
            check_updates: b("check_updates", true),
            last_update_check: m.get("last_update_check").and_then(|v| v.as_f64()).unwrap_or(0.0),
            skipped_version: s("skipped_version"),
            last_seen_version: s("last_seen_version"),
            tray: b("tray", false),
            hotkey: b("hotkey", false),
            hotkey_seen: b("hotkey_seen", false),
            history,
            exclude: strings(m.get("exclude")),
            saved_searches: m
                .get("saved_searches")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|e| serde_json::from_value::<SavedSearch>(e.clone()).ok()).filter(|e| !e.name.is_empty()).collect())
                .unwrap_or_default(),
        }
    }

    pub fn load() -> Settings {
        std::fs::read_to_string(config::settings_path()).map(|t| Settings::from_json(&t)).unwrap_or_default()
    }

    /// Атомарная запись: файл не повредится при сбое.
    pub fn save(&self) -> std::io::Result<()> {
        config::ensure_dirs();
        let p = config::settings_path();
        let tmp = p.with_extension("tmp");
        std::fs::write(&tmp, serde_json::to_string_pretty(self).unwrap_or_default())?;
        std::fs::rename(&tmp, &p)
    }

    pub fn add_folder(&mut self, folder: &str) -> bool {
        let f = norm_folder(folder);
        if self.folders.contains(&f) {
            return false;
        }
        self.folders.push(f);
        true
    }

    pub fn remove_folder(&mut self, folder: &str) -> bool {
        let f = norm_folder(folder);
        let n = self.folders.len();
        self.folders.retain(|x| *x != f);
        n != self.folders.len()
    }

    pub fn add_exclude(&mut self, pat: &str) -> bool {
        let p = pat.trim();
        if p.is_empty() || self.exclude.iter().any(|x| x == p) {
            return false;
        }
        self.exclude.push(p.to_string());
        true
    }

    pub fn remove_exclude(&mut self, pat: &str) -> bool {
        let n = self.exclude.len();
        self.exclude.retain(|x| x != pat);
        n != self.exclude.len()
    }

    pub fn add_history(&mut self, query: &str) {
        let q = query.split_whitespace().collect::<Vec<_>>().join(" ");
        if q.is_empty() {
            return;
        }
        self.history.retain(|h| *h != q);
        self.history.insert(0, q);
        self.history.truncate(20);
    }

    pub fn save_search(&mut self, e: SavedSearch) {
        self.saved_searches.retain(|x| x.name != e.name);
        self.saved_searches.push(e);
    }

    pub fn delete_search(&mut self, name: &str) {
        self.saved_searches.retain(|x| x.name != name);
    }
}

/// Папка без лишнего слеша в конце (кроме корня диска).
pub fn norm_folder(f: &str) -> String {
    let t = f.trim();
    let cut = t.trim_end_matches(['\\', '/']);
    if cut.is_empty() || (cut.len() == 2 && cut.ends_with(':')) {
        t.to_string()
    } else {
        cut.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_python_settings() {
        let s = Settings::from_json(
            r#"{"folders":["C:\\Docs"],"auto_index":true,"language":"de","reindex_minutes":60,"history":["a","b"],
                "exclude":[" node_modules ",""],"saved_searches":[{"name":"x","query":"q","exts":"pdf","min_kb":null,"max_kb":null,"older":null,"folder":""},{"query":"no name"}]}"#,
        );
        assert_eq!(s.folders, vec!["C:\\Docs"]);
        assert!(s.auto_index);
        assert_eq!(s.language, "auto");
        assert_eq!(s.reindex_minutes, 60);
        assert_eq!(s.exclude, vec!["node_modules"]);
        assert_eq!(s.saved_searches.len(), 1);
        assert!(s.check_updates);
    }

    #[test]
    fn broken_file_gives_defaults() {
        assert_eq!(Settings::from_json("не json"), Settings::default());
        assert_eq!(Settings::from_json("[1,2]"), Settings::default());
    }

    #[test]
    fn history_and_folders() {
        let mut s = Settings::default();
        s.add_history("  один   два ");
        s.add_history("три");
        s.add_history("один два");
        assert_eq!(s.history, vec!["один два", "три"]);
        assert!(s.add_folder("/a/b/"));
        assert!(!s.add_folder("/a/b"));
        assert!(s.remove_folder("/a/b/"));
        let json = serde_json::to_string(&s).unwrap();
        assert_eq!(Settings::from_json(&json), s);
    }
}
