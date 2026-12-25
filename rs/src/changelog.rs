//! Разбор CHANGELOG.md: окно «Что нового» показывает записи версий, которых пользователь ещё не видел.

/// Одна версия: номер и строки изменений (без пустых).
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    pub version: String,
    pub lines: Vec<String>,
}

fn parse_ver(v: &str) -> Vec<u32> {
    v.trim().trim_start_matches('v').split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Версия `a` новее `b`.
pub fn newer(a: &str, b: &str) -> bool {
    let (mut x, mut y) = (parse_ver(a), parse_ver(b));
    let n = x.len().max(y.len());
    x.resize(n, 0);
    y.resize(n, 0);
    x > y
}

/// Все записи файла по порядку (в файле новые сверху).
pub fn parse(text: &str) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("## ") {
            out.push(Entry { version: v.trim().to_string(), lines: Vec::new() });
        } else if let Some(e) = out.last_mut() {
            let l = line.trim();
            if !l.is_empty() {
                e.lines.push(l.trim_start_matches("- ").to_string());
            }
        }
    }
    out
}

/// Записи новее `seen` и не новее `current`, не больше `max` штук. Пустой `seen` — первая установка, показывать нечего.
pub fn since(text: &str, seen: &str, current: &str, max: usize) -> Vec<Entry> {
    if seen.trim().is_empty() {
        return Vec::new();
    }
    parse(text).into_iter().filter(|e| newer(&e.version, seen) && !newer(&e.version, current)).take(max).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const T: &str = "# История\n\n## 1.1.0\n- Консоль\n- Что нового\n\n## 1.0.3\n- Установщик\n\n## 1.0.0\n- Первая\n";

    #[test]
    fn versions_compare_by_number() {
        assert!(newer("1.10.0", "1.9.9"));
        assert!(!newer("1.0.3", "1.0.3"));
        assert!(newer("v2", "1.9"));
    }

    #[test]
    fn parses_entries() {
        let e = parse(T);
        assert_eq!(e.len(), 3);
        assert_eq!(e[0].version, "1.1.0");
        assert_eq!(e[0].lines, vec!["Консоль", "Что нового"]);
    }

    #[test]
    fn shows_only_unseen() {
        let e = since(T, "1.0.0", "1.1.0", 5);
        assert_eq!(e.iter().map(|x| x.version.as_str()).collect::<Vec<_>>(), ["1.1.0", "1.0.3"]);
        assert!(since(T, "1.1.0", "1.1.0", 5).is_empty());
        assert!(since(T, "", "1.1.0", 5).is_empty());
        assert_eq!(since(T, "1.0.0", "1.0.3", 5).len(), 1);
        assert_eq!(since(T, "0.1", "1.1.0", 2).len(), 2);
    }
}
