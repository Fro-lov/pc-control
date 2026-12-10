use crate::config::SharedState;
use crate::win_api::CREATE_NO_WINDOW;
use serde::Serialize;
use std::fs;
use std::io::Read;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");
const LATEST_RELEASE_API: &str = "https://api.github.com/repos/Fro-lov/pc-control/releases/latest";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateState {
    pub current_version: String,
    pub latest_version: Option<String>,
    pub update_available: bool,
    pub download_url: Option<String>,
    pub status: String,
    pub error: Option<String>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            current_version: CURRENT_VERSION.to_string(),
            latest_version: None,
            update_available: false,
            download_url: None,
            status: "idle".to_string(),
            error: None,
        }
    }
}

pub fn parse_semver(v: &str) -> (u32, u32, u32) {
    let clean = v.trim().trim_start_matches('v').trim_start_matches('V');
    let core = clean.split('-').next().unwrap_or(clean);
    let mut parts = core.split('.');
    let major = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let minor = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    let patch = parts.next().and_then(|s| s.parse().ok()).unwrap_or(0);
    (major, minor, patch)
}

pub fn check_for_updates(state: &Arc<SharedState>) {
    {
        let mut up = state.update.lock().unwrap();
        up.status = "checking".to_string();
        up.error = None;
    }

    let out = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "10",
            "-H",
            "User-Agent: pc-control-updater",
            "-H",
            "Accept: application/vnd.github+json",
            LATEST_RELEASE_API,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .output();

    let Ok(res) = out else {
        let mut up = state.update.lock().unwrap();
        up.status = "error".to_string();
        up.error = Some("Не удалось запустить curl.exe".into());
        return;
    };

    if !res.status.success() {
        let mut up = state.update.lock().unwrap();
        up.status = "error".to_string();
        up.error = Some("Не удалось связаться с GitHub".into());
        return;
    }

    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&res.stdout) else {
        let mut up = state.update.lock().unwrap();
        up.status = "error".to_string();
        up.error = Some("Некорректный ответ GitHub API".into());
        return;
    };

    let tag = json
        .get("tag_name")
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if tag.is_empty() {
        let mut up = state.update.lock().unwrap();
        up.status = "up_to_date".to_string();
        return;
    }

    let latest_ver = tag.trim_start_matches('v').trim_start_matches('V').to_string();
    let is_newer = parse_semver(&latest_ver) > parse_semver(CURRENT_VERSION);

    let mut dl_url = None;
    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("pc-control.exe") || name.to_lowercase().ends_with(".exe") {
                if let Some(u) = asset.get("browser_download_url").and_then(|v| v.as_str()) {
                    dl_url = Some(u.to_string());
                    break;
                }
            }
        }
    }

    let mut up = state.update.lock().unwrap();
    up.latest_version = Some(latest_ver);
    up.download_url = dl_url.clone();
    up.update_available = is_newer && dl_url.is_some();
    up.status = if up.update_available {
        "available".to_string()
    } else {
        "up_to_date".to_string()
    };
}

pub fn download_and_install(state: Arc<SharedState>) -> Result<(), String> {
    let dl_url = {
        let mut up = state.update.lock().unwrap();
        if up.status == "downloading" || up.status == "installing" {
            return Err("Обновление уже выполняется".into());
        }
        let Some(url) = up.download_url.clone() else {
            return Err("Ссылка на обновление не найдена".into());
        };
        up.status = "downloading".to_string();
        up.error = None;
        url
    };

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let temp_dir = std::env::temp_dir();
    let temp_exe = temp_dir.join("pc-control-update.exe");
    let temp_bat = temp_dir.join("pc-control-apply.bat");

    let dl_res = Command::new("curl.exe")
        .args([
            "-fsSL",
            "--max-time",
            "60",
            "-H",
            "User-Agent: pc-control-updater",
            "-o",
            &temp_exe.to_string_lossy(),
            &dl_url,
        ])
        .creation_flags(CREATE_NO_WINDOW)
        .status();

    let ok_dl = dl_res.map(|s| s.success()).unwrap_or(false);
    if !ok_dl || !is_valid_pe_exe(&temp_exe) {
        let _ = fs::remove_file(&temp_exe);
        let mut up = state.update.lock().unwrap();
        up.status = "error".to_string();
        up.error = Some("Не удалось скачать корректный exe-файл".into());
        return Err("Ошибка скачивания обновления".into());
    }

    {
        let mut up = state.update.lock().unwrap();
        up.status = "installing".to_string();
    }

    let pid = std::process::id();
    let bat_content = format!(
        "@echo off\r\n:wait\r\ntasklist /FI \"PID eq {pid}\" 2>nul | find \"{pid}\" >nul\r\nif not errorlevel 1 (\r\n  timeout /t 1 /nobreak >nul\r\n  goto wait\r\n)\r\nmove /y \"{src}\" \"{dst}\" >nul\r\nstart \"\" \"{dst}\" --silent\r\ndel \"%~f0\"\r\n",
        pid = pid,
        src = temp_exe.to_string_lossy(),
        dst = current_exe.to_string_lossy(),
    );
    fs::write(&temp_bat, bat_content).map_err(|e| e.to_string())?;

    Command::new("cmd.exe")
        .args(["/C", &temp_bat.to_string_lossy()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| e.to_string())?;

    thread::spawn(|| {
        thread::sleep(Duration::from_millis(500));
        std::process::exit(0);
    });

    Ok(())
}

fn is_valid_pe_exe(path: &std::path::Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() < 100_000 {
        return false;
    }
    let Ok(mut f) = fs::File::open(path) else {
        return false;
    };
    let mut magic = [0u8; 2];
    if f.read_exact(&mut magic).is_err() {
        return false;
    }
    &magic == b"MZ"
}

pub fn spawn_startup_update_check(state: Arc<SharedState>) {
    thread::spawn(move || {
        thread::sleep(Duration::from_secs(3));
        check_for_updates(&state);

        let (should_auto, avail) = {
            let auto = state.cfg.lock().map(|c| c.auto_update).unwrap_or(true);
            let avail = state.update.lock().map(|u| u.update_available).unwrap_or(false);
            (auto, avail)
        };

        if should_auto && avail {
            let _ = download_and_install(state);
        }
    });
}
