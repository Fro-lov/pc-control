use serde::Serialize;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::PathBuf;
use std::sync::Mutex;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};

#[derive(Debug, Clone, Serialize)]
pub struct QuotaBucket {
    pub id: String,
    pub window: String,
    pub remaining_pct: Option<f64>,
    pub reset_in: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuotaGroup {
    pub name: String,
    pub buckets: Vec<QuotaBucket>,
}

#[derive(Debug, Clone, Serialize)]
pub struct QuotaPayload {
    pub available: bool,
    pub note: Option<String>,
    pub groups: Vec<QuotaGroup>,
}

static QUOTA_CACHE: Mutex<Option<(Instant, QuotaPayload)>> = Mutex::new(None);

fn daemon_dir() -> Option<PathBuf> {
    let home = std::env::var("USERPROFILE").ok()?;
    Some(PathBuf::from(home).join(".gemini").join("antigravity").join("daemon"))
}

fn parse_iso_utc_unix(iso: &str) -> Option<i64> {
    // Expected format: 2026-12-12T22:11:58Z
    let s = iso.trim().trim_end_matches('Z');
    let (date_part, time_part) = s.split_once('T')?;
    let mut d_it = date_part.split('-');
    let y: i64 = d_it.next()?.parse().ok()?;
    let m: i64 = d_it.next()?.parse().ok()?;
    let d: i64 = d_it.next()?.parse().ok()?;
    let mut t_it = time_part.split(':');
    let hh: i64 = t_it.next()?.parse().ok()?;
    let mm: i64 = t_it.next()?.parse().ok()?;
    let ss: i64 = t_it.next()?.split('.').next()?.parse().ok()?;

    // Howard Hinnant's civil_from_days / days_from_civil algorithm
    let y_adj = if m <= 2 { y - 1 } else { y };
    let era = if y_adj >= 0 { y_adj } else { y_adj - 399 } / 400;
    let yoe = y_adj - era * 400;
    let m_adj = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * m_adj + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hh * 3600 + mm * 60 + ss)
}

fn format_reset_remaining(iso: Option<&str>) -> String {
    let Some(s) = iso else {
        return "--".to_string();
    };
    let Some(target) = parse_iso_utc_unix(s) else {
        return "--".to_string();
    };
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let diff = target - now;
    if diff <= 0 {
        return "0м".to_string();
    }
    let days = diff / 86400;
    let hours = (diff % 86400) / 3600;
    let mins = (diff % 3600) / 60;
    if days >= 1 {
        format!("{}д{}ч", days, hours)
    } else if hours >= 1 {
        format!("{}ч{:02}м", hours, mins)
    } else {
        format!("{}м", ((diff + 59) / 60).max(1))
    }
}

pub fn query_gemini_quota() -> QuotaPayload {
    {
        let guard = QUOTA_CACHE.lock().unwrap();
        if let Some((ts, ref cached)) = *guard {
            if ts.elapsed() < Duration::from_secs(5) {
                return cached.clone();
            }
        }
    }

    let result = fetch_quota_uncached();
    *QUOTA_CACHE.lock().unwrap() = Some((Instant::now(), result.clone()));
    result
}

fn fetch_quota_uncached() -> QuotaPayload {
    let Some(dir) = daemon_dir() else {
        return QuotaPayload {
            available: false,
            note: Some("Antigravity не найден".into()),
            groups: vec![],
        };
    };
    let Ok(entries) = fs::read_dir(&dir) else {
        return QuotaPayload {
            available: false,
            note: Some("Antigravity не запущен".into()),
            groups: vec![],
        };
    };

    let mut hubs: Vec<(SystemTime, PathBuf)> = Vec::new();
    for e in entries.flatten() {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with("hub_") && name.ends_with(".json") && p.is_file() {
            let mtime = e
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(UNIX_EPOCH);
            hubs.push((mtime, p));
        }
    }
    hubs.sort_by_key(|a| std::cmp::Reverse(a.0));

    let mut sys = System::new();
    sys.refresh_processes_specifics(
        ProcessesToUpdate::All,
        true,
        ProcessRefreshKind::nothing(),
    );

    for (_mtime, path) in hubs {
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        let Ok(hub) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let pid = hub.get("pid").and_then(|v| v.as_u64()).unwrap_or(0) as u32;
        let port = hub
            .get("httpPort")
            .or_else(|| hub.get("port"))
            .and_then(|v| v.as_u64())
            .unwrap_or(0) as u16;
        let csrf = hub
            .get("csrfToken")
            .or_else(|| hub.get("csrf_token"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim()
            .to_string();

        if pid == 0 || port == 0 || csrf.is_empty() {
            continue;
        }
        if sys.process(Pid::from_u32(pid)).is_none() {
            continue;
        }

        let addr: SocketAddr = format!("127.0.0.1:{}", port).parse().unwrap();
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(800)) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(1500)));
        let req = format!(
            "POST /exa.language_server_pb.LanguageServerService/RetrieveUserQuotaSummary HTTP/1.1\r\n\
             Host: 127.0.0.1:{port}\r\n\
             Content-Type: application/json\r\n\
             x-codeium-csrf-token: {csrf}\r\n\
             Content-Length: 2\r\n\
             Connection: close\r\n\r\n{{}}",
            port = port,
            csrf = csrf
        );
        if stream.write_all(req.as_bytes()).is_err() {
            continue;
        }
        let mut raw = String::new();
        if stream.read_to_string(&mut raw).is_err() {
            continue;
        }
        let Some(body) = raw.split("\r\n\r\n").nth(1) else {
            continue;
        };
        let Ok(payload) = serde_json::from_str::<serde_json::Value>(body) else {
            continue;
        };

        let raw_groups = payload
            .get("response")
            .and_then(|r| r.get("groups"))
            .or_else(|| payload.get("groups"))
            .and_then(|v| v.as_array());

        let Some(raw_groups) = raw_groups else {
            continue;
        };

        let mut groups = Vec::new();
        for g in raw_groups {
            let gname = g
                .get("displayName")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let is_gemini = gname.to_lowercase().contains("gemini");
            let mut buckets = Vec::new();
            if let Some(arr) = g.get("buckets").and_then(|v| v.as_array()) {
                for b in arr {
                    let bid = b.get("bucketId").and_then(|v| v.as_str()).unwrap_or("");
                    if !is_gemini && !bid.to_lowercase().starts_with("gemini-") {
                        continue;
                    }
                    let frac = b.get("remainingFraction").and_then(|v| v.as_f64());
                    let pct = frac.map(|f| (f * 1000.0).round() / 10.0);
                    let window = b
                        .get("window")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    let reset_iso = b.get("resetTime").and_then(|v| v.as_str());
                    buckets.push(QuotaBucket {
                        id: bid.to_string(),
                        window,
                        remaining_pct: pct,
                        reset_in: format_reset_remaining(reset_iso),
                    });
                }
            }
            if !buckets.is_empty() {
                groups.push(QuotaGroup {
                    name: if gname.is_empty() {
                        "Gemini Models".into()
                    } else {
                        gname.to_string()
                    },
                    buckets,
                });
            }
        }

        return QuotaPayload {
            available: !groups.is_empty(),
            note: None,
            groups,
        };
    }

    QuotaPayload {
        available: false,
        note: Some("Antigravity не запущен".into()),
        groups: vec![],
    }
}
