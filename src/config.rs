use crate::updater::UpdateState;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU16};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ModulesConfig {
    pub screenshot: bool,
    pub network: bool,
    pub clipboard: bool,
    pub running_apps: bool,
    pub start_menu: bool,
    pub ai_quota: bool,
}

impl Default for ModulesConfig {
    fn default() -> Self {
        Self {
            screenshot: true,
            network: false,
            clipboard: false,
            running_apps: false,
            start_menu: false,
            ai_quota: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DeviceEntry {
    pub id: String,
    pub name: String,
    pub token: String,
    pub last_ip: Option<String>,
    pub last_seen_unix: Option<u64>,
    #[serde(default)]
    pub created_at_unix: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub port: u16,
    pub token: String,
    pub enabled: bool,
    pub auto_update: bool,
    pub open_on_start_with_devices: bool,
    #[serde(default)]
    pub last_lan_ip: Option<String>,
    pub modules: ModulesConfig,
    pub devices: Vec<DeviceEntry>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            port: 8770,
            token: generate_token(),
            enabled: true,
            auto_update: true,
            open_on_start_with_devices: false,
            last_lan_ip: None,
            modules: ModulesConfig::default(),
            devices: Vec::new(),
        }
    }
}

pub fn config_path() -> PathBuf {
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
    exe.parent().unwrap_or(std::path::Path::new(".")).join("config.json")
}

pub fn generate_token() -> String {
    const CHARS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_-";
    let mut buf = [0u8; 24];
    unsafe {
        BCryptGenRandom(
            std::ptr::null_mut(),
            buf.as_mut_ptr(),
            buf.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        );
    }
    buf.iter().map(|b| CHARS[(*b as usize) % CHARS.len()] as char).collect()
}

pub fn load_config() -> AppConfig {
    let path = config_path();
    if let Ok(text) = fs::read_to_string(&path) {
        let clean = text.trim_start_matches('\u{feff}');
        if let Ok(mut cfg) = serde_json::from_str::<AppConfig>(clean) {
            if cfg.token.trim().is_empty() {
                cfg.token = generate_token();
                save_config(&cfg);
            }
            return cfg;
        }
    }
    let cfg = AppConfig::default();
    save_config(&cfg);
    cfg
}

pub fn save_config(cfg: &AppConfig) {
    let path = config_path();
    if let Ok(json) = serde_json::to_string_pretty(cfg) {
        let _ = fs::write(path, json);
    }
}

#[derive(Default)]
pub struct RateLimiter {
    attempts: HashMap<IpAddr, (u32, Instant)>,
}

impl RateLimiter {
    pub fn is_blocked(&mut self, ip: IpAddr) -> bool {
        if let Some((count, ts)) = self.attempts.get(&ip) {
            if ts.elapsed() > Duration::from_secs(120) {
                self.attempts.remove(&ip);
                return false;
            }
            return *count >= 8;
        }
        false
    }

    pub fn record_fail(&mut self, ip: IpAddr) {
        let now = Instant::now();
        let entry = self.attempts.entry(ip).or_insert((0, now));
        if entry.1.elapsed() > Duration::from_secs(120) {
            *entry = (1, now);
        } else {
            entry.0 += 1;
            entry.1 = now;
        }
    }

    pub fn reset(&mut self, ip: IpAddr) {
        self.attempts.remove(&ip);
    }
}

pub struct SharedState {
    pub cfg: Mutex<AppConfig>,
    pub active_port: AtomicU16,
    pub monitor_on: AtomicBool,
    pub limiter: Mutex<RateLimiter>,
    pub power_pending: Mutex<Option<(String, Instant)>>,
    pub icon_cache: Mutex<HashMap<String, Vec<u8>>>,
    pub update: Mutex<UpdateState>,
}

impl SharedState {
    pub fn new(cfg: AppConfig) -> Arc<Self> {
        let p = cfg.port;
        Arc::new(Self {
            cfg: Mutex::new(cfg),
            active_port: AtomicU16::new(p),
            monitor_on: AtomicBool::new(true),
            limiter: Mutex::new(RateLimiter::default()),
            power_pending: Mutex::new(None),
            icon_cache: Mutex::new(HashMap::new()),
            update: Mutex::new(UpdateState::default()),
        })
    }
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    let ab = a.as_bytes();
    let bb = b.as_bytes();
    if ab.len() != bb.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in ab.iter().zip(bb.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
