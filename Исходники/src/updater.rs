// Обновления через GitHub Releases: проверка последнего релиза и замена exe на лету.
// Сеть — через встроенный в Windows curl.exe (без лишних зависимостей и TLS-библиотек).

use std::os::windows::process::CommandExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::sys;

pub const REPO: &str = "Spamerovith/cplus-cleaner";
// CPLUS_FAKE_VERSION — только для проверки обновления в тестовой сборке.
pub const VERSION: &str = match option_env!("CPLUS_FAKE_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub enum State {
    Idle,
    Checking,
    UpToDate,
    Available { tag: String, url: String },
    Downloading { tag: String },
    Failed(String),
}

fn curl(args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new(sys::system32("curl.exe"))
        .args(["-fsSL", "-A", "CPlusCleaner-Updater"])
        .args(args)
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .output()
        .ok()?;
    if out.status.success() {
        Some(out.stdout)
    } else {
        None
    }
}

/// Значения всех строковых полей `key` в JSON (простой разбор без зависимостей).
fn json_strings(json: &str, key: &str) -> Vec<String> {
    let pat = format!("\"{key}\"");
    let mut res = Vec::new();
    let mut rest = json;
    while let Some(i) = rest.find(&pat) {
        rest = &rest[i + pat.len()..];
        let r = rest.trim_start();
        let Some(r) = r.strip_prefix(':') else { continue };
        let r = r.trim_start();
        let Some(r) = r.strip_prefix('"') else { continue };
        if let Some(end) = r.find('"') {
            res.push(r[..end].to_string());
        }
    }
    res
}

fn parse_ver(s: &str) -> Vec<u32> {
    s.trim_start_matches(['v', 'V'])
        .split(|c: char| !c.is_ascii_digit())
        .filter(|p| !p.is_empty())
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}

pub fn is_newer(remote: &str, local: &str) -> bool {
    let (mut a, mut b) = (parse_ver(remote), parse_ver(local));
    let n = a.len().max(b.len());
    a.resize(n, 0);
    b.resize(n, 0);
    a > b
}

/// Проверка последнего релиза.
pub fn check() -> State {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let Some(body) = curl(&["--max-time", "15", "-H", "Accept: application/vnd.github+json", &url]) else {
        return State::Failed("Не удалось проверить обновления".into());
    };
    let json = String::from_utf8_lossy(&body);
    let Some(tag) = json_strings(&json, "tag_name").into_iter().next() else {
        return State::Failed("Релиз не найден".into());
    };
    if !is_newer(&tag, VERSION) {
        return State::UpToDate;
    }
    let Some(url) = json_strings(&json, "browser_download_url")
        .into_iter()
        .find(|u| u.to_lowercase().ends_with(".exe"))
    else {
        return State::Failed("В релизе нет exe-файла".into());
    };
    State::Available { tag, url }
}

fn old_path() -> Option<PathBuf> {
    std::env::current_exe().ok().map(|p| p.with_extension("old"))
}

/// Удаляет остаток предыдущей версии после обновления.
pub fn cleanup_old() {
    if let Some(p) = old_path() {
        let _ = std::fs::remove_file(p);
    }
}

/// Скачивает новую версию, подменяет exe и перезапускает программу.
pub fn install(url: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = exe.with_extension("new");
    let _ = std::fs::remove_file(&new);
    let new_s = new.to_string_lossy().to_string();
    if curl(&["--max-time", "600", "-o", &new_s, url]).is_none() {
        let _ = std::fs::remove_file(&new);
        return Err("Не удалось скачать обновление".into());
    }
    let ok = std::fs::read(&new).map(|b| b.len() > 500_000 && b.starts_with(b"MZ")).unwrap_or(false);
    if !ok {
        let _ = std::fs::remove_file(&new);
        return Err("Скачанный файл повреждён".into());
    }
    let old = exe.with_extension("old");
    let _ = std::fs::remove_file(&old);
    // Запущенный exe нельзя удалить, но можно переименовать.
    std::fs::rename(&exe, &old).map_err(|e| format!("Не удалось заменить файл: {e}"))?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(format!("Не удалось заменить файл: {e}"));
    }
    // ShellExecute сам запросит повышение прав, если оно нужно.
    let file = sys::wide(exe.as_os_str());
    let verb = sys::wide("open");
    let h = unsafe {
        windows_sys::Win32::UI::Shell::ShellExecuteW(
            std::ptr::null_mut(),
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if (h as isize) <= 32 {
        return Err("Обновление установлено. Перезапустите программу".into());
    }
    std::process::exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn versions_and_json() {
        assert!(is_newer("v1.0.1", "1.0.0"));
        assert!(is_newer("v1.1", "1.0.9"));
        assert!(!is_newer("v1.0.0", "1.0.0"));
        assert!(!is_newer("0.9.9", "1.0.0"));
        let j = r#"{"tag_name": "v1.2.0","assets":[{"browser_download_url":"https://x/a.zip"},{"browser_download_url": "https://x/CPlusCleaner.exe"}]}"#;
        assert_eq!(json_strings(j, "tag_name"), vec!["v1.2.0"]);
        assert_eq!(json_strings(j, "browser_download_url")[1], "https://x/CPlusCleaner.exe");
    }
}
