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
    #[serde(skip_serializing)]
    pub expected_size: Option<u64>,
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
            expected_size: None,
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

fn set_error(state: &Arc<SharedState>, msg: impl Into<String>) {
    let mut up = state.update.lock().unwrap();
    up.status = "error".to_string();
    up.error = Some(msg.into());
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
        set_error(state, "Не удалось запустить curl.exe");
        return;
    };

    if !res.status.success() {
        set_error(state, "Не удалось связаться с GitHub");
        return;
    }

    let Ok(json) = serde_json::from_slice::<serde_json::Value>(&res.stdout) else {
        set_error(state, "Некорректный ответ GitHub API");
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
    let mut exp_size = None;
    if let Some(assets) = json.get("assets").and_then(|v| v.as_array()) {
        for asset in assets {
            let name = asset.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if name.eq_ignore_ascii_case("pc-control.exe") || name.to_lowercase().ends_with(".exe") {
                if let Some(u) = asset.get("browser_download_url").and_then(|v| v.as_str()) {
                    dl_url = Some(u.to_string());
                    exp_size = asset.get("size").and_then(|v| v.as_u64());
                    break;
                }
            }
        }
    }

    let mut up = state.update.lock().unwrap();
    up.latest_version = Some(latest_ver);
    up.download_url = dl_url.clone();
    up.expected_size = exp_size;
    up.update_available = is_newer && dl_url.is_some();
    up.status = if up.update_available {
        "available".to_string()
    } else {
        "up_to_date".to_string()
    };
}

fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 { TABLE[((n >> 6) & 63) as usize] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[(n & 63) as usize] as char } else { '=' });
    }
    out
}

fn encode_ps_utf16le_base64(script: &str) -> String {
    let mut bytes = Vec::with_capacity(script.len() * 2);
    for u in script.encode_utf16() {
        bytes.extend_from_slice(&u.to_le_bytes());
    }
    encode_base64(&bytes)
}

fn ps_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

pub fn download_and_install(state: Arc<SharedState>) -> Result<(), String> {
    let need_check = {
        let up = state.update.lock().unwrap();
        up.download_url.is_none() && up.status != "downloading" && up.status != "installing"
    };
    if need_check {
        check_for_updates(&state);
    }

    let (dl_url, exp_size) = {
        let mut up = state.update.lock().unwrap();
        if up.status == "downloading" || up.status == "installing" {
            return Err("Обновление уже выполняется".into());
        }
        let Some(url) = up.download_url.clone() else {
            return Err("Ссылка на обновление не найдена".into());
        };
        up.status = "downloading".to_string();
        up.error = None;
        (url, up.expected_size)
    };

    let current_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            set_error(&state, format!("Не удалось определить путь exe: {}", e));
            return Err(e.to_string());
        }
    };

    let pid = std::process::id();
    let temp_exe = std::env::temp_dir().join(format!("pc-control-update-{}.exe", pid));
    let _ = fs::remove_file(&temp_exe);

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
    if !ok_dl || !is_valid_pe_exe(&temp_exe, exp_size) {
        let _ = fs::remove_file(&temp_exe);
        set_error(&state, "Не удалось скачать корректный exe-файл");
        return Err("Ошибка скачивания обновления".into());
    }

    {
        let mut up = state.update.lock().unwrap();
        up.status = "installing".to_string();
    }

    let src_ps = ps_single_quote(&temp_exe.to_string_lossy());
    let dst_ps = ps_single_quote(&current_exe.to_string_lossy());
    let ps_script = format!(
        "Wait-Process -Id {pid} -Timeout 15 -ErrorAction SilentlyContinue; \
         $src = {src}; $dst = {dst}; \
         $ok = $false; \
         for ($i = 0; $i -lt 10; $i++) {{ \
           try {{ \
             Copy-Item -LiteralPath $src -Destination $dst -Force -ErrorAction Stop; \
             Remove-Item -LiteralPath $src -Force -ErrorAction SilentlyContinue; \
             $ok = $true; break \
           }} catch {{ Start-Sleep -Milliseconds 500 }} \
         }}; \
         Start-Process -FilePath $dst -ArgumentList '--silent'",
        pid = pid,
        src = src_ps,
        dst = dst_ps
    );
    let encoded = encode_ps_utf16le_base64(&ps_script);

    if let Err(e) = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-EncodedCommand", &encoded])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
    {
        let _ = fs::remove_file(&temp_exe);
        set_error(&state, format!("Не удалось запустить установку: {}", e));
        return Err(e.to_string());
    }

    thread::spawn(|| {
        thread::sleep(Duration::from_millis(400));
        std::process::exit(0);
    });

    Ok(())
}

fn is_valid_pe_exe(path: &std::path::Path, expected_size: Option<u64>) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if meta.len() < 100_000 {
        return false;
    }
    if let Some(exp) = expected_size {
        if exp > 0 && meta.len() != exp {
            return false;
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_semver_compare() {
        assert!(parse_semver("v0.1.12") > parse_semver("0.1.11"));
        assert!(parse_semver("v0.2.0") > parse_semver("v0.1.99"));
        assert_eq!(parse_semver("V1.2.3-beta"), (1, 2, 3));
    }

    #[test]
    fn test_base64_and_ps_quote() {
        assert_eq!(encode_base64(b"hello"), "aGVsbG8=");
        assert_eq!(ps_single_quote("C:\\Users\\Иван's\\a & b.exe"), "'C:\\Users\\Иван''s\\a & b.exe'");
        assert!(!encode_ps_utf16le_base64("Write-Output 'Привет'").is_empty());
    }
}
