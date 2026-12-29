//! Проверка и установка обновлений из GitHub Releases.
//!
//! Скачивается `FilePilot-App.zip`, сумма сверяется с `SHA256SUMS.txt` из того же релиза, потом запущенный exe
//! переименовывается в `.old`, а на его место кладётся новый. Переименовать работающий exe Windows разрешает,
//! поэтому программа обновляет сама себя и просит перезапуск.

use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;
use std::time::Duration;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
#[cfg(windows)]
pub const FILES: [&str; 1] = ["FilePilot.exe"];
#[cfg(not(windows))]
pub const FILES: [&str; 1] = ["FilePilot"];
const APP_ASSET: &str = "FilePilot-App.zip";
const SUMS_ASSET: &str = "SHA256SUMS.txt";
const API_LATEST: &str = "https://api.github.com/repos/dyrty11/filepilot/releases/latest";
const DOWNLOAD_PREFIX: &str = "https://github.com/dyrty11/filepilot/releases/download/";
const MAX_ZIP: u64 = 96 * 1024 * 1024;
const MAX_EXE: u64 = 96 * 1024 * 1024;

pub fn parse_version(s: &str) -> Option<[u32; 3]> {
    let s = s.trim().trim_start_matches(['v', 'V']);
    let s = s.split(['-', '+']).next().unwrap_or("");
    let mut it = s.split('.');
    let v = [it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next().unwrap_or("0").parse().ok()?];
    it.next().is_none().then_some(v)
}

pub fn is_newer(latest: &str, current: &str) -> bool {
    match (parse_version(latest), parse_version(current)) {
        (Some(l), Some(c)) => l > c,
        _ => false,
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release {
    pub version: String,
    pub notes: String,
    pub zip_url: String,
    pub sums_url: String,
    /// Размер архива в байтах (0, если GitHub не сообщил).
    pub size: u64,
    /// Дата выпуска «ГГГГ-ММ-ДД».
    pub date: String,
}

#[derive(Deserialize)]
struct ApiAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

#[derive(Deserialize)]
struct ApiRelease {
    tag_name: String,
    body: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    assets: Vec<ApiAsset>,
}

pub fn parse_release(json: &str) -> Result<Release, String> {
    let r: ApiRelease = serde_json::from_str(json).map_err(|e| format!("не разобрать ответ GitHub: {e}"))?;
    if parse_version(&r.tag_name).is_none() {
        return Err(format!("странный номер версии «{}»", r.tag_name));
    }
    let zip = r.assets.iter().find(|a| a.name == APP_ASSET).ok_or("в релизе нет архива программы, обновите вручную")?;
    let sums = r.assets.iter().find(|a| a.name == SUMS_ASSET).ok_or("в релизе нет контрольных сумм, обновите вручную")?;
    for a in [zip, sums] {
        if !a.browser_download_url.starts_with(DOWNLOAD_PREFIX) {
            return Err("адрес загрузки не с официальной страницы релизов, обновление отменено".into());
        }
    }
    Ok(Release {
        version: r.tag_name.trim_start_matches(['v', 'V']).to_string(),
        notes: r.body.unwrap_or_default(),
        zip_url: zip.browser_download_url.clone(),
        sums_url: sums.browser_download_url.clone(),
        size: zip.size,
        date: r.published_at.unwrap_or_default().chars().take(10).collect(),
    })
}

fn agent() -> ureq::Agent {
    let cfg = ureq::Agent::config_builder().timeout_global(Some(Duration::from_secs(120))).user_agent(format!("FilePilot/{VERSION}"));
    #[cfg(windows)]
    let cfg =
        cfg.tls_config(ureq::tls::TlsConfig::builder().provider(ureq::tls::TlsProvider::NativeTls).root_certs(ureq::tls::RootCerts::PlatformVerifier).build());
    cfg.build().into()
}

fn fetch(url: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut resp =
        agent().get(url).header("Accept", "application/vnd.github+json, application/octet-stream").call().map_err(|e| format!("нет связи с GitHub: {e}"))?;
    resp.body_mut().with_config().limit(limit).read_to_vec().map_err(|e| format!("не скачать: {e}"))
}

/// Спрашивает GitHub про последний релиз. `Ok(None)`, если установлена последняя версия.
pub fn check() -> Result<Option<Release>, String> {
    let bytes = fetch(API_LATEST, 2 * 1024 * 1024)?;
    let rel = parse_release(&String::from_utf8_lossy(&bytes))?;
    Ok(is_newer(&rel.version, VERSION).then_some(rel))
}

/// Ищет в файле `хеш  имя` строку нужного файла и сверяет SHA-256.
pub fn verify_sha256(data: &[u8], sums: &str, name: &str) -> Result<(), String> {
    let expected = sums
        .lines()
        .filter_map(|l| {
            let mut p = l.split_whitespace();
            let (h, n) = (p.next()?, p.next()?);
            (n.trim_start_matches('*') == name).then(|| h.to_lowercase())
        })
        .next()
        .ok_or("в файле контрольных сумм нет нужной строки")?;
    if expected.len() != 64 || !expected.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("файл контрольных сумм повреждён".into());
    }
    let actual: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
    if actual == expected {
        Ok(())
    } else {
        Err("контрольная сумма не совпала, обновление отменено".into())
    }
}

/// Достаёт из zip только наш exe (по имени файла, папки внутри архива игнорируются).
pub fn extract(zip_bytes: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    let mut archive = zip::ZipArchive::new(Cursor::new(zip_bytes)).map_err(|e| format!("архив повреждён: {e}"))?;
    let mut out = HashMap::new();
    for i in 0..archive.len() {
        let file = archive.by_index(i).map_err(|e| format!("архив повреждён: {e}"))?;
        let full = file.name().map(|n| n.into_owned()).unwrap_or_default();
        let base = full.rsplit(['/', '\\']).next().unwrap_or("").to_string();
        if !FILES.contains(&base.as_str()) {
            continue;
        }
        let mut buf = Vec::new();
        file.take(MAX_EXE + 1).read_to_end(&mut buf).map_err(|e| format!("не распаковать {base}: {e}"))?;
        if buf.len() as u64 > MAX_EXE {
            return Err(format!("{base} слишком большой"));
        }
        out.insert(base, buf);
    }
    for f in FILES {
        if !out.contains_key(f) {
            return Err(format!("в архиве нет {f}"));
        }
    }
    Ok(out)
}

/// Заменяет exe в папке. Старый остаётся как `.old` до следующего запуска.
pub fn apply(dir: &Path, files: &HashMap<String, Vec<u8>>) -> Result<Vec<String>, String> {
    let mut done: Vec<String> = Vec::new();
    for name in FILES {
        let target = dir.join(name);
        if !target.exists() {
            continue;
        }
        let Some(bytes) = files.get(name) else { continue };
        let new = dir.join(format!("{name}.new"));
        let old = dir.join(format!("{name}.old"));
        let step = (|| -> Result<(), String> {
            std::fs::write(&new, bytes).map_err(|e| format!("не записать {name}: {e}"))?;
            let _ = std::fs::remove_file(&old);
            std::fs::rename(&target, &old).map_err(|e| format!("не переименовать {name}: {e}"))?;
            if let Err(e) = std::fs::rename(&new, &target) {
                let _ = std::fs::rename(&old, &target);
                return Err(format!("не поставить новый {name}: {e}"));
            }
            Ok(())
        })();
        if let Err(e) = step {
            let _ = std::fs::remove_file(&new);
            return Err(e);
        }
        done.push(name.to_string());
    }
    if done.is_empty() {
        return Err("в папке программы не нашлось exe для обновления".into());
    }
    Ok(done)
}

/// Удаляет `.old` после прошлого обновления.
pub fn cleanup_old(dir: &Path) {
    for name in FILES {
        let _ = std::fs::remove_file(dir.join(format!("{name}.old")));
    }
}

static EXE: std::sync::OnceLock<Option<std::path::PathBuf>> = std::sync::OnceLock::new();

/// Путь к запущенному exe. Запоминается при первом вызове, до обновления: после переименования
/// работающего файла Windows начинает отдавать уже имя `.old`.
pub fn exe_path() -> Option<std::path::PathBuf> {
    EXE.get_or_init(|| std::env::current_exe().ok()).clone()
}

pub fn install_dir() -> Option<std::path::PathBuf> {
    exe_path()?.parent().map(Path::to_path_buf)
}

/// Скачивает, проверяет и ставит обновление в папку запущенной программы.
pub fn install(rel: &Release) -> Result<Vec<String>, String> {
    let dir = install_dir().ok_or("не определить папку программы")?;
    if !rel.zip_url.starts_with(DOWNLOAD_PREFIX) || !rel.sums_url.starts_with(DOWNLOAD_PREFIX) {
        return Err("адрес загрузки не с официальной страницы релизов".into());
    }
    let zip = fetch(&rel.zip_url, MAX_ZIP)?;
    let sums = fetch(&rel.sums_url, 64 * 1024)?;
    verify_sha256(&zip, &String::from_utf8_lossy(&sums), APP_ASSET)?;
    let files = extract(&zip)?;
    apply(&dir, &files)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v1.0.0"), Some([1, 0, 0]));
        assert_eq!(parse_version("1.0.0-dev"), Some([1, 0, 0]));
        assert_eq!(parse_version("1.2.3.4"), None);
        assert!(is_newer("1.0.1", "1.0.0"));
        assert!(is_newer("v1.0.0", "0.10.2"));
        assert!(!is_newer("0.10.2", "1.0.0"));
        assert!(!is_newer("мусор", "1.0.0"));
    }

    fn api(url: &str, sums: bool) -> String {
        let mut assets = format!(r#"{{"name":"FilePilot-App.zip","browser_download_url":"{url}/FilePilot-App.zip"}}"#);
        if sums {
            assets += &format!(r#",{{"name":"SHA256SUMS.txt","browser_download_url":"{url}/SHA256SUMS.txt"}}"#);
        }
        format!(r#"{{"tag_name":"v1.0.1","body":"Что нового","assets":[{assets}]}}"#)
    }

    #[test]
    fn release_parsing_and_safety() {
        let ok = parse_release(&api("https://github.com/dyrty11/filepilot/releases/download/v1.0.1", true)).unwrap();
        assert_eq!(ok.version, "1.0.1");
        assert!(parse_release(&api("https://github.com/dyrty11/filepilot/releases/download/v1.0.1", false)).is_err());
        assert!(parse_release(&api("https://evil.example/x", true)).is_err());
        assert!(parse_release(r#"{"tag_name":"latest","assets":[]}"#).is_err());
    }

    #[test]
    fn sha_check() {
        let sums = "deadbeef  other.zip\n2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824 *FilePilot-App.zip\n";
        verify_sha256(b"hello", sums, "FilePilot-App.zip").unwrap();
        assert!(verify_sha256(b"hellO", sums, "FilePilot-App.zip").is_err());
        assert!(verify_sha256(b"hello", sums, "missing.zip").is_err());
        assert!(verify_sha256(b"hello", "abc  FilePilot-App.zip", "FilePilot-App.zip").is_err());
    }

    fn make_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (n, b) in entries {
            w.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            w.write_all(b).unwrap();
        }
        w.finish().unwrap().into_inner()
    }

    #[test]
    fn extract_and_apply() {
        let name = FILES[0];
        let z = make_zip(&[(&format!("FilePilot-Portable/{name}"), b"new"), ("readme.txt", b"r"), ("../evil.exe", b"x")]);
        let f = extract(&z).unwrap();
        assert_eq!(f.len(), 1);
        assert!(extract(&make_zip(&[("readme.txt", b"r")])).is_err());
        let dir = tempfile::tempdir().unwrap();
        assert!(apply(dir.path(), &f).is_err());
        std::fs::write(dir.path().join(name), b"old").unwrap();
        apply(dir.path(), &f).unwrap();
        assert_eq!(std::fs::read(dir.path().join(name)).unwrap(), b"new");
        assert_eq!(std::fs::read(dir.path().join(format!("{name}.old"))).unwrap(), b"old");
        cleanup_old(dir.path());
        assert!(!dir.path().join(format!("{name}.old")).exists());
    }
}
