use crate::config::{constant_time_eq, generate_token, save_config, DeviceEntry, ModulesConfig, SharedState};
use crate::quota::{query_gemini_quota, QuotaPayload};
use crate::tray::show_balloon;
use crate::ui::{render_qr_page, DASHBOARD_HTML, FAQ_HTML, LOGIN_HTML};
use crate::updater::{check_for_updates, download_and_install, parse_semver, UpdateState, CURRENT_VERSION};
use crate::win_api::{
    capture_screen, collect_start_apps, default_app_icon_png, enum_visible_windows,
    extract_icon_png, get_clipboard_text, get_router_net_info, is_autostart_enabled,
    launch_shortcut, lock_workstation, monitor_off, monitor_on, query_nvidia_gpu, set_autostart,
    set_clipboard_text, StartAppsPayload, CREATE_NO_WINDOW,
};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::net::IpAddr;
use std::os::windows::process::CommandExt;
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use sysinfo::{Networks, System};
use tiny_http::{Header, Method, Request, Response, StatusCode};

const COOKIE_NAME: &str = "pc_ctrl_session";

#[derive(Serialize)]
struct RunningApp {
    name: String,
    proc: String,
    exe: String,
    title: String,
    mem_mb: u64,
    has_window: bool,
    count: usize,
}

#[derive(Serialize)]
struct RunningPayload {
    apps: Vec<RunningApp>,
}

#[derive(Serialize)]
struct NetSpeed {
    down_bps: u64,
    up_bps: u64,
}

#[derive(Serialize)]
struct DeviceView {
    id: String,
    name: String,
    last_ip: Option<String>,
    last_seen_unix: Option<u64>,
    is_current: bool,
}

#[derive(Serialize)]
struct StatsPayload {
    version: String,
    auto_update: bool,
    autostart: bool,
    open_on_start_with_devices: bool,
    update: UpdateState,
    is_local: bool,
    devices: Vec<DeviceView>,
    cpu_pct: f32,
    cpu_cores: usize,
    ram_used_gb: f64,
    ram_total_gb: f64,
    ram_pct: f64,
    uptime_sec: u64,
    gpu: Option<crate::win_api::GpuInfo>,
    net: Option<NetSpeed>,
    quota: Option<QuotaPayload>,
    running: Option<RunningPayload>,
    modules: ModulesConfig,
    monitor_on: bool,
    power_pending: Option<String>,
    power_remaining_sec: u64,
}

struct RuntimeMetrics {
    sys: System,
    nets: Networks,
    last_net_ts: Instant,
}

impl RuntimeMetrics {
    fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        let nets = Networks::new_with_refreshed_list();
        Self {
            sys,
            nets,
            last_net_ts: Instant::now(),
        }
    }
}

fn header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).unwrap()
}

fn send_html(req: Request, code: u16, html: String, extra: Vec<Header>) {
    let mut resp = Response::from_string(html)
        .with_status_code(StatusCode(code))
        .with_header(header("Content-Type", "text/html; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"));
    for h in extra {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

fn send_json<T: Serialize>(req: Request, code: u16, data: &T, extra: Vec<Header>) {
    let body = serde_json::to_string(data).unwrap_or_else(|_| "{}".into());
    let mut resp = Response::from_string(body)
        .with_status_code(StatusCode(code))
        .with_header(header("Content-Type", "application/json; charset=utf-8"))
        .with_header(header("Cache-Control", "no-store"));
    for h in extra {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

fn send_bytes(req: Request, code: u16, ctype: &str, bytes: Vec<u8>, cache: &str) {
    let resp = Response::from_data(bytes)
        .with_status_code(StatusCode(code))
        .with_header(header("Content-Type", ctype))
        .with_header(header("Cache-Control", cache));
    let _ = req.respond(resp);
}

fn redirect(req: Request, location: &str, extra: Vec<Header>) {
    let mut resp = Response::from_string("")
        .with_status_code(StatusCode(302))
        .with_header(header("Location", location))
        .with_header(header("Cache-Control", "no-store"));
    for h in extra {
        resp = resp.with_header(h);
    }
    let _ = req.respond(resp);
}

fn parse_query(url: &str) -> (&str, HashMap<String, String>) {
    let mut map = HashMap::new();
    let Some((path, qs)) = url.split_once('?') else {
        return (url, map);
    };
    for pair in qs.split('&') {
        if let Some((k, v)) = pair.split_once('=') {
            map.insert(percent_decode(k), percent_decode(v));
        }
    }
    (path, map)
}

fn percent_decode(s: &str) -> String {
    let bytes = s.replace('+', " ").into_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn extract_cookie_token(req: &Request) -> Option<String> {
    for h in req.headers() {
        if h.field.equiv("Cookie") {
            for part in h.value.as_str().split(';') {
                let p = part.trim();
                if let Some(val) = p.strip_prefix(&format!("{}=", COOKIE_NAME)) {
                    return Some(val.to_string());
                }
            }
        }
    }
    None
}

fn make_session_cookie(token: &str) -> Header {
    header(
        "Set-Cookie",
        &format!(
            "{}={}; Path=/; HttpOnly; SameSite=Lax; Max-Age=2592000",
            COOKIE_NAME, token
        ),
    )
}

fn clear_session_cookie() -> Header {
    header(
        "Set-Cookie",
        &format!("{}=; Path=/; HttpOnly; SameSite=Lax; Max-Age=0", COOKIE_NAME),
    )
}

fn now_unix_sec() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn cleanup_stale_devices(cfg: &mut crate::config::AppConfig) -> bool {
    let now = now_unix_sec();
    let before = cfg.devices.len();
    cfg.devices.retain(|d| {
        if d.last_seen_unix.is_some() {
            return true;
        }
        match d.created_at_unix {
            Some(ts) => now.saturating_sub(ts) <= 600,
            None => true,
        }
    });
    cfg.devices.len() != before
}

fn validate_token_and_touch(
    state: &SharedState,
    provided: &str,
    remote_ip: IpAddr,
) -> Option<(String, Option<String>)> {
    let mut cfg = state.cfg.lock().unwrap();
    if constant_time_eq(provided, &cfg.token) {
        return Some((cfg.token.clone(), None));
    }
    let now_unix = now_unix_sec();
    let ip_str = remote_ip.to_string();
    let mut matched = None;
    let mut dirty = false;
    for dev in cfg.devices.iter_mut() {
        if constant_time_eq(provided, &dev.token) {
            matched = Some((dev.token.clone(), Some(dev.id.clone())));
            let need_update = dev.last_ip.as_deref() != Some(ip_str.as_str())
                || dev.last_seen_unix.map(|t| now_unix.saturating_sub(t) > 60).unwrap_or(true);
            if need_update {
                dev.last_ip = Some(ip_str);
                dev.last_seen_unix = Some(now_unix);
                dirty = true;
            }
            break;
        }
    }
    if dirty {
        save_config(&cfg);
    }
    matched
}

fn read_body_json(req: &mut Request) -> serde_json::Value {
    let mut buf = String::new();
    let _ = req.as_reader().take(65536).read_to_string(&mut buf);
    serde_json::from_str(&buf).unwrap_or(serde_json::Value::Null)
}

fn is_loopback(ip: IpAddr) -> bool {
    ip.is_loopback()
}

fn is_allowed_host(req: &Request) -> bool {
    let Some(host) = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Host"))
        .map(|h| h.value.as_str().trim())
    else {
        return true;
    };
    let host_no_port = if host.starts_with('[') {
        host.split(']').next().unwrap_or(host).trim_start_matches('[')
    } else {
        host.split(':').next().unwrap_or(host)
    };
    if host_no_port.eq_ignore_ascii_case("localhost") || host_no_port.eq_ignore_ascii_case("127.0.0.1") || host_no_port == "::1" {
        return true;
    }
    host_no_port.parse::<IpAddr>().is_ok()
}

fn is_valid_local_origin(req: &Request) -> bool {
    let origin = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Origin"))
        .map(|h| h.value.as_str().trim());
    let referer = req
        .headers()
        .iter()
        .find(|h| h.field.equiv("Referer"))
        .map(|h| h.value.as_str().trim());

    let check_url = |u: &str| -> bool {
        let rest = u.strip_prefix("http://").unwrap_or("");
        let host = rest.split('/').next().unwrap_or("");
        let h = host.split(':').next().unwrap_or("");
        h.eq_ignore_ascii_case("127.0.0.1") || h.eq_ignore_ascii_case("localhost")
    };

    if let Some(o) = origin {
        return check_url(o);
    }
    if let Some(r) = referer {
        return check_url(r);
    }
    true
}

fn is_json_content_type(req: &Request) -> bool {
    req.headers()
        .iter()
        .find(|h| h.field.equiv("Content-Type"))
        .map(|h| h.value.as_str().to_lowercase().contains("application/json"))
        .unwrap_or(false)
}

fn handle_request(
    mut req: Request,
    state: Arc<SharedState>,
    metrics: Arc<Mutex<RuntimeMetrics>>,
    apps_cache: Arc<Mutex<Option<(Instant, StartAppsPayload)>>>,
    icon_png: Arc<Vec<u8>>,
) {
    let remote_ip = req
        .remote_addr()
        .map(|a| a.ip())
        .unwrap_or_else(|| "0.0.0.0".parse().unwrap());
    if !is_allowed_host(&req) {
        send_json(req, 403, &serde_json::json!({"error": "Invalid Host"}), vec![]);
        return;
    }
    let full_url = req.url().to_string();
    let (path, query) = parse_query(&full_url);
    let method = req.method().clone();

    // Single-instance check & takeover (127.0.0.1 only)
    if path == "/api/instance" {
        if !is_loopback(remote_ip) || !is_valid_local_origin(&req) {
            send_json(req, 403, &serde_json::json!({"error": "Forbidden"}), vec![]);
            return;
        }
        if method == Method::Post && query.get("action").map(|s| s.as_str()) == Some("takeover") {
            send_json(req, 200, &serde_json::json!({"ok": true}), vec![]);
            thread::spawn(|| {
                thread::sleep(Duration::from_millis(100));
                std::process::exit(0);
            });
            return;
        }
        let other_ver = query.get("ver").map(|s| s.as_str()).unwrap_or("0.0.0");
        if parse_semver(other_ver) <= parse_semver(CURRENT_VERSION) {
            show_balloon(
                "PC Control",
                &format!("Приложение уже запущено (v{})", CURRENT_VERSION),
            );
        }
        send_json(
            req,
            200,
            &serde_json::json!({"app": "pc-control", "version": CURRENT_VERSION}),
            vec![],
        );
        return;
    }

    // Local-only QR setup pages (always accessible from 127.0.0.1 even if server is paused)
    if path == "/qr" && method == Method::Get {
        if !is_loopback(remote_ip) {
            send_html(req, 403, "Forbidden: local access only".into(), vec![]);
            return;
        }
        let port = state.active_port.load(Ordering::Relaxed);
        let dev_id = query.get("device").map(|s| s.as_str()).unwrap_or("");
        let (token, enabled, dev_name, was_activated) = {
            let cfg = state.cfg.lock().unwrap();
            if !dev_id.is_empty() {
                if let Some(d) = cfg.devices.iter().find(|x| x.id == dev_id) {
                    (
                        d.token.clone(),
                        cfg.enabled,
                        Some(d.name.clone()),
                        d.last_seen_unix.is_some(),
                    )
                } else {
                    (cfg.token.clone(), cfg.enabled, None, false)
                }
            } else {
                (cfg.token.clone(), cfg.enabled, None, false)
            }
        };
        let net_info = get_router_net_info();
        let dev_opt = if dev_id.is_empty() { None } else { Some(dev_id) };
        let ip_changed = query.get("ip_changed").map(|s| s == "1").unwrap_or(false);
        let old_ip = query.get("old").map(|s| s.as_str());
        send_html(
            req,
            200,
            render_qr_page(
                &net_info,
                port,
                &token,
                enabled,
                dev_name.as_deref(),
                dev_opt,
                was_activated,
                ip_changed,
                old_ip,
            ),
            vec![],
        );
        return;
    }

    if path == "/qr/rotate" && method == Method::Post {
        if !is_loopback(remote_ip) || !is_valid_local_origin(&req) {
            send_html(req, 403, "Forbidden".into(), vec![]);
            return;
        }
        {
            let mut cfg = state.cfg.lock().unwrap();
            cfg.token = generate_token();
            save_config(&cfg);
        }
        redirect(req, "/qr", vec![]);
        return;
    }

    if path == "/api/devices/status" && method == Method::Get {
        if !is_loopback(remote_ip) {
            send_json(req, 403, &serde_json::json!({"error": "Forbidden"}), vec![]);
            return;
        }
        let id = query.get("id").map(|s| s.as_str()).unwrap_or("");
        let activated = state
            .cfg
            .lock()
            .unwrap()
            .devices
            .iter()
            .find(|d| d.id == id)
            .map(|d| d.last_seen_unix.is_some())
            .unwrap_or(false);
        send_json(req, 200, &serde_json::json!({"activated": activated}), vec![]);
        return;
    }

    if path == "/api/devices/rename" && method == Method::Post {
        if !is_loopback(remote_ip) || !is_valid_local_origin(&req) || !is_json_content_type(&req) {
            send_json(req, 403, &serde_json::json!({"error": "Forbidden"}), vec![]);
            return;
        }
        let body = read_body_json(&mut req);
        let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
        let name = body
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or("Мой телефон")
            .trim()
            .to_string();
        let final_name = if name.is_empty() { "Мой телефон".to_string() } else { name };
        {
            let mut cfg = state.cfg.lock().unwrap();
            if let Some(d) = cfg.devices.iter_mut().find(|x| x.id == id) {
                d.name = final_name.clone();
                save_config(&cfg);
            }
        }
        send_json(req, 200, &serde_json::json!({"ok": true, "name": final_name}), vec![]);
        return;
    }

    if path == "/faq" && method == Method::Get {
        send_html(req, 200, FAQ_HTML.to_string(), vec![]);
        return;
    }

    // Static PWA assets
    if path == "/manifest.json" && method == Method::Get {
        let m = serde_json::json!({
            "name": "PC Control",
            "short_name": "PC Control",
            "start_url": "/",
            "display": "standalone",
            "background_color": "#0d1117",
            "theme_color": "#0d1117",
            "icons": [{"src": "/icon.png", "sizes": "192x192", "type": "image/png"}]
        });
        send_json(req, 200, &m, vec![]);
        return;
    }

    if path == "/icon.png" && method == Method::Get {
        send_bytes(req, 200, "image/png", (*icon_png).clone(), "public, max-age=86400");
        return;
    }

    // Check if server is paused from tray
    let (enabled, auto_update, open_on_start, modules) = {
        let cfg = state.cfg.lock().unwrap();
        (
            cfg.enabled,
            cfg.auto_update,
            cfg.open_on_start_with_devices,
            cfg.modules.clone(),
        )
    };

    if !enabled {
        send_html(req, 503, "Веб-пульт отключён в трее на ПК.".into(), vec![]);
        return;
    }

    // Rate limit check
    if state.limiter.lock().unwrap().is_blocked(remote_ip) {
        send_json(
            req,
            429,
            &serde_json::json!({"error": "Слишком много неверных попыток. Подождите 2 минуты."}),
            vec![],
        );
        return;
    }

    // QR auth endpoint: /auth?token=... -> sets HttpOnly cookie & redirects via 200 OK HTML
    if path == "/auth" && method == Method::Get {
        let provided = query.get("token").map(|s| s.as_str()).unwrap_or("");
        if let Some((valid_tok, _)) = validate_token_and_touch(&state, provided, remote_ip) {
            state.limiter.lock().unwrap().reset(remote_ip);
            let target = if is_loopback(remote_ip) { "/" } else { "/?from=qr" };
            let html = format!(
                r#"<!doctype html><html><head><meta charset="utf-8"><meta http-equiv="refresh" content="0;url={t}"></head><body style="background:#0d1117;color:#e6edf3;font-family:sans-serif;padding:24px">Вход выполнен, перенаправление...<script>location.replace('{t}');</script></body></html>"#,
                t = target
            );
            send_html(req, 200, html, vec![make_session_cookie(&valid_tok)]);
        } else {
            state.limiter.lock().unwrap().record_fail(remote_ip);
            redirect(req, "/login", vec![]);
        }
        return;
    }

    if path == "/login" && method == Method::Get {
        send_html(req, 200, LOGIN_HTML.to_string(), vec![]);
        return;
    }

    if path == "/api/login" && method == Method::Post {
        let body = read_body_json(&mut req);
        let provided = body.get("token").and_then(|v| v.as_str()).unwrap_or("");
        if let Some((valid_tok, _)) = validate_token_and_touch(&state, provided, remote_ip) {
            state.limiter.lock().unwrap().reset(remote_ip);
            send_json(
                req,
                200,
                &serde_json::json!({"ok": true}),
                vec![make_session_cookie(&valid_tok)],
            );
        } else {
            state.limiter.lock().unwrap().record_fail(remote_ip);
            send_json(req, 401, &serde_json::json!({"error": "Неверный токен"}), vec![]);
        }
        return;
    }

    // Cookie authentication for all remaining routes
    let cookie_tok = extract_cookie_token(&req);
    let auth_info = cookie_tok
        .as_deref()
        .and_then(|t| validate_token_and_touch(&state, t, remote_ip));
    let authed = auth_info.is_some();
    let current_device_id = auth_info.and_then(|(_, dev_id)| dev_id);

    if path == "/" && method == Method::Get {
        if !authed {
            if is_loopback(remote_ip) {
                redirect(req, "/qr", vec![]);
            } else {
                redirect(req, "/login", vec![]);
            }
            return;
        }
        send_html(req, 200, DASHBOARD_HTML.to_string(), vec![]);
        return;
    }

    if !authed {
        send_json(req, 401, &serde_json::json!({"error": "Unauthorized"}), vec![]);
        return;
    }

    // Authenticated API routes
    match (method, path) {
        (Method::Get, "/api/stats") => {
            let mut m = metrics.lock().unwrap();
            m.sys.refresh_cpu_usage();
            m.sys.refresh_memory();

            let net = if modules.network {
                m.nets.refresh(true);
                let dt = m.last_net_ts.elapsed().as_secs_f64().max(0.1);
                m.last_net_ts = Instant::now();
                let (mut rx, mut tx) = (0u64, 0u64);
                for data in m.nets.values() {
                    rx += data.received();
                    tx += data.transmitted();
                }
                Some(NetSpeed {
                    down_bps: (rx as f64 / dt) as u64,
                    up_bps: (tx as f64 / dt) as u64,
                })
            } else {
                None
            };

            let running = if modules.running_apps {
                m.sys.refresh_processes(sysinfo::ProcessesToUpdate::All, true);
                let (wins, win_pids) = enum_visible_windows();
                let mut win_title_by_pid: HashMap<u32, String> = HashMap::new();
                for w in wins {
                    win_title_by_pid.entry(w.pid).or_insert(w.title);
                }

                let skip: HashSet<&str> = [
                    "system", "registry", "memory compression", "idle", "smss.exe", "csrss.exe",
                    "wininit.exe", "services.exe", "lsass.exe", "svchost.exe", "fontdrvhost.exe",
                    "winlogon.exe", "dwm.exe", "conhost.exe", "sihost.exe", "taskhostw.exe",
                    "ctfmon.exe", "runtimebroker.exe", "dllhost.exe", "wmiprvse.exe",
                    "explorer.exe", "searchhost.exe", "startmenuexperiencehost.exe",
                    "shellexperiencehost.exe", "textinputhost.exe", "audiodg.exe",
                ]
                .into_iter()
                .collect();

                let mut grouped: HashMap<String, RunningApp> = HashMap::new();
                for (pid, proc_info) in m.sys.processes() {
                    let pname = proc_info.name().to_string_lossy().to_string();
                    let low = pname.to_lowercase();
                    if skip.contains(low.as_str()) {
                        continue;
                    }
                    let pid_u32 = pid.as_u32();
                    let exe = proc_info
                        .exe()
                        .map(|p| p.to_string_lossy().to_string())
                        .unwrap_or_default();
                    let mem_mb = proc_info.memory() / (1024 * 1024);
                    let has_win = win_pids.contains(&pid_u32);
                    let title = win_title_by_pid.get(&pid_u32).cloned().unwrap_or_default();

                    let entry = grouped.entry(low).or_insert_with(|| RunningApp {
                        name: pname.strip_suffix(".exe").unwrap_or(&pname).to_string(),
                        proc: pname.clone(),
                        exe: exe.clone(),
                        title: String::new(),
                        mem_mb: 0,
                        has_window: false,
                        count: 0,
                    });
                    if entry.exe.is_empty() && !exe.is_empty() {
                        entry.exe = exe;
                    }
                    if entry.title.is_empty() && !title.is_empty() {
                        entry.title = title;
                    }
                    entry.mem_mb += mem_mb;
                    entry.count += 1;
                    if has_win {
                        entry.has_window = true;
                    }
                }
                let mut apps: Vec<RunningApp> = grouped.into_values().collect();
                apps.sort_by(|a, b| {
                    b.has_window
                        .cmp(&a.has_window)
                        .then_with(|| b.mem_mb.cmp(&a.mem_mb))
                });
                apps.truncate(30);
                Some(RunningPayload { apps })
            } else {
                None
            };

            let ram_total = m.sys.total_memory() as f64 / (1024.0 * 1024.0 * 1024.0);
            let ram_used = m.sys.used_memory() as f64 / (1024.0 * 1024.0 * 1024.0);
            let ram_pct = if ram_total > 0.0 {
                (ram_used / ram_total) * 100.0
            } else {
                0.0
            };

            let (pending, rem_sec) = {
                let mut p = state.power_pending.lock().unwrap();
                if let Some((kind, until)) = p.as_ref() {
                    let now = Instant::now();
                    if *until > now {
                        (Some(kind.clone()), until.duration_since(now).as_secs())
                    } else {
                        *p = None;
                        (None, 0)
                    }
                } else {
                    (None, 0)
                }
            };

            let update_info = state.update.lock().unwrap().clone();
            let devices: Vec<DeviceView> = {
                let mut cfg = state.cfg.lock().unwrap();
                if cleanup_stale_devices(&mut cfg) {
                    save_config(&cfg);
                }
                cfg.devices
                    .iter()
                    .map(|d| DeviceView {
                        id: d.id.clone(),
                        name: d.name.clone(),
                        last_ip: d.last_ip.clone(),
                        last_seen_unix: d.last_seen_unix,
                        is_current: current_device_id.as_deref() == Some(d.id.as_str()),
                    })
                    .collect()
            };
            let quota = if modules.ai_quota {
                Some(query_gemini_quota())
            } else {
                None
            };

            let payload = StatsPayload {
                version: CURRENT_VERSION.to_string(),
                auto_update,
                autostart: is_autostart_enabled(),
                open_on_start_with_devices: open_on_start,
                update: update_info,
                is_local: is_loopback(remote_ip),
                devices,
                cpu_pct: (m.sys.global_cpu_usage() * 10.0).round() / 10.0,
                cpu_cores: m.sys.cpus().len(),
                ram_used_gb: (ram_used * 10.0).round() / 10.0,
                ram_total_gb: (ram_total * 10.0).round() / 10.0,
                ram_pct: (ram_pct * 10.0).round() / 10.0,
                uptime_sec: System::uptime(),
                gpu: query_nvidia_gpu(),
                net,
                quota,
                running,
                modules,
                monitor_on: state.monitor_on.load(Ordering::Relaxed),
                power_pending: pending,
                power_remaining_sec: rem_sec,
            };
            send_json(req, 200, &payload, vec![]);
        }
        (Method::Post, "/api/devices/add") => {
            if !is_loopback(remote_ip) || !is_valid_local_origin(&req) || !is_json_content_type(&req) {
                send_json(req, 403, &serde_json::json!({"error": "Только с ПК"}), vec![]);
                return;
            }
            let body = read_body_json(&mut req);
            let name = body
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("Устройство")
                .trim()
                .to_string();
            let id = generate_token()[..10].to_string();
            let tok = generate_token();
            {
                let mut cfg = state.cfg.lock().unwrap();
                cfg.devices.push(DeviceEntry {
                    id: id.clone(),
                    name: if name.is_empty() { "Устройство".into() } else { name },
                    token: tok,
                    last_ip: None,
                    last_seen_unix: None,
                    created_at_unix: Some(now_unix_sec()),
                });
                save_config(&cfg);
            }
            send_json(req, 200, &serde_json::json!({"ok": true, "id": id}), vec![]);
        }
        (Method::Post, "/api/devices/remove") => {
            if !is_loopback(remote_ip) || !is_valid_local_origin(&req) || !is_json_content_type(&req) {
                send_json(req, 403, &serde_json::json!({"error": "Только с ПК"}), vec![]);
                return;
            }
            let body = read_body_json(&mut req);
            let id = body.get("id").and_then(|v| v.as_str()).unwrap_or("");
            {
                let mut cfg = state.cfg.lock().unwrap();
                cfg.devices.retain(|d| d.id != id);
                save_config(&cfg);
            }
            send_json(req, 200, &serde_json::json!({"ok": true}), vec![]);
        }
        (Method::Post, "/api/devices/unlink") => {
            if let Some(cur_id) = current_device_id {
                let mut cfg = state.cfg.lock().unwrap();
                cfg.devices.retain(|d| d.id != cur_id);
                save_config(&cfg);
            }
            send_json(
                req,
                200,
                &serde_json::json!({"ok": true}),
                vec![clear_session_cookie()],
            );
        }
        (Method::Post, "/api/modules") => {
            let body = read_body_json(&mut req);
            let (updated, auto_upd, open_start) = {
                let mut cfg = state.cfg.lock().unwrap();
                if let Some(v) = body.get("screenshot").and_then(|x| x.as_bool()) {
                    cfg.modules.screenshot = v;
                }
                if let Some(v) = body.get("network").and_then(|x| x.as_bool()) {
                    cfg.modules.network = v;
                }
                if let Some(v) = body.get("clipboard").and_then(|x| x.as_bool()) {
                    cfg.modules.clipboard = v;
                }
                if let Some(v) = body.get("running_apps").and_then(|x| x.as_bool()) {
                    cfg.modules.running_apps = v;
                }
                if let Some(v) = body.get("start_menu").and_then(|x| x.as_bool()) {
                    cfg.modules.start_menu = v;
                }
                if let Some(v) = body.get("ai_quota").and_then(|x| x.as_bool()) {
                    cfg.modules.ai_quota = v;
                }
                if let Some(v) = body.get("auto_update").and_then(|x| x.as_bool()) {
                    cfg.auto_update = v;
                }
                if let Some(v) = body.get("open_on_start_with_devices").and_then(|x| x.as_bool()) {
                    cfg.open_on_start_with_devices = v;
                }
                save_config(&cfg);
                (cfg.modules.clone(), cfg.auto_update, cfg.open_on_start_with_devices)
            };
            if let Some(v) = body.get("autostart").and_then(|x| x.as_bool()) {
                set_autostart(v);
            }
            send_json(
                req,
                200,
                &serde_json::json!({
                    "modules": updated,
                    "auto_update": auto_upd,
                    "autostart": is_autostart_enabled(),
                    "open_on_start_with_devices": open_start
                }),
                vec![],
            );
        }
        (Method::Post, "/api/update/check") => {
            check_for_updates(&state);
            let up = state.update.lock().unwrap().clone();
            send_json(req, 200, &up, vec![]);
        }
        (Method::Post, "/api/update") => {
            let st = Arc::clone(&state);
            thread::spawn(move || {
                let _ = download_and_install(st);
            });
            send_json(
                req,
                200,
                &serde_json::json!({"ok": true, "message": "Скачиваю и устанавливаю обновление..."}),
                vec![],
            );
        }
        (Method::Get, "/api/screenshot") => {
            if !modules.screenshot {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let fmt = query.get("fmt").map(|s| s.as_str()).unwrap_or("jpeg");
            match capture_screen(fmt) {
                Ok((bytes, ctype)) => send_bytes(req, 200, ctype, bytes, "no-store"),
                Err(e) => send_json(req, 500, &serde_json::json!({"error": e}), vec![]),
            }
        }
        (Method::Get, "/api/clipboard") => {
            if !modules.clipboard {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            send_json(req, 200, &serde_json::json!({"text": get_clipboard_text()}), vec![]);
        }
        (Method::Post, "/api/clipboard") => {
            if !modules.clipboard {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let body = read_body_json(&mut req);
            let text = body.get("text").and_then(|v| v.as_str()).unwrap_or("");
            let ok = set_clipboard_text(text);
            send_json(req, if ok { 200 } else { 500 }, &serde_json::json!({"ok": ok}), vec![]);
        }
        (Method::Get, "/api/apps") => {
            if !modules.start_menu {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let refresh = query.get("refresh").map(|s| s == "1").unwrap_or(false);
            let cached_opt = if !refresh {
                let guard = apps_cache.lock().unwrap();
                guard
                    .as_ref()
                    .filter(|(ts, _)| ts.elapsed() < Duration::from_secs(300))
                    .map(|(_, data)| data.clone())
            } else {
                None
            };
            let payload = match cached_opt {
                Some(data) => data,
                None => {
                    let fresh = collect_start_apps();
                    *apps_cache.lock().unwrap() = Some((Instant::now(), fresh.clone()));
                    fresh
                }
            };
            send_json(req, 200, &payload, vec![]);
        }
        (Method::Get, "/api/app-icon") => {
            if !modules.start_menu && !modules.running_apps {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let target = query.get("path").cloned().unwrap_or_default();
            if target.is_empty() {
                send_json(req, 404, &serde_json::json!({"error": "No path"}), vec![]);
                return;
            }
            if let Some(cached) = state.icon_cache.lock().unwrap().get(&target).cloned() {
                send_bytes(req, 200, "image/png", cached, "public, max-age=86400");
                return;
            }
            if let Some(png) = extract_icon_png(&target) {
                let mut cache = state.icon_cache.lock().unwrap();
                if cache.len() < 400 {
                    cache.insert(target, png.clone());
                }
                send_bytes(req, 200, "image/png", png, "public, max-age=86400");
            } else {
                send_json(req, 404, &serde_json::json!({"error": "No icon"}), vec![]);
            }
        }
        (Method::Post, "/api/launch") => {
            if !modules.start_menu {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let body = read_body_json(&mut req);
            let p = body.get("path").and_then(|v| v.as_str()).unwrap_or("");
            match launch_shortcut(p) {
                Ok(msg) => send_json(req, 200, &serde_json::json!({"ok": true, "message": msg}), vec![]),
                Err(e) => send_json(req, 400, &serde_json::json!({"ok": false, "message": e}), vec![]),
            }
        }
        (Method::Post, "/api/close") => {
            if !modules.running_apps {
                send_json(req, 403, &serde_json::json!({"error": "Модуль отключён"}), vec![]);
                return;
            }
            let body = read_body_json(&mut req);
            let proc_name = body.get("proc").and_then(|v| v.as_str()).unwrap_or("");
            if proc_name.is_empty() {
                send_json(req, 400, &serde_json::json!({"error": "No process"}), vec![]);
                return;
            }
            let _ = Command::new("taskkill")
                .args(["/IM", proc_name, "/T"])
                .creation_flags(CREATE_NO_WINDOW)
                .spawn();
            send_json(
                req,
                200,
                &serde_json::json!({"ok": true, "message": format!("Отправлен сигнал закрытия: {}", proc_name)}),
                vec![],
            );
        }
        (Method::Post, "/api/power") => {
            let body = read_body_json(&mut req);
            let action = body.get("action").and_then(|v| v.as_str()).unwrap_or("");
            let delay = body
                .get("delay_sec")
                .and_then(|v| v.as_u64())
                .unwrap_or(10)
                .clamp(5, 86400);

            match action {
                "shutdown" => {
                    *state.power_pending.lock().unwrap() =
                        Some(("shutdown".into(), Instant::now() + Duration::from_secs(delay)));
                    let _ = Command::new("shutdown")
                        .args(["/s", "/t", &delay.to_string()])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                    let label = if delay >= 60 {
                        format!("{} мин", delay / 60)
                    } else {
                        format!("{} сек", delay)
                    };
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": format!("Выключение ПК через {}", label)}),
                        vec![],
                    );
                }
                "reboot" => {
                    *state.power_pending.lock().unwrap() =
                        Some(("reboot".into(), Instant::now() + Duration::from_secs(10)));
                    let _ = Command::new("shutdown")
                        .args(["/r", "/t", "10"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "Перезагрузка ПК через 10 секунд"}),
                        vec![],
                    );
                }
                "cancel" => {
                    *state.power_pending.lock().unwrap() = None;
                    let _ = Command::new("shutdown")
                        .args(["/a"])
                        .creation_flags(CREATE_NO_WINDOW)
                        .spawn();
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "Таймер отменён"}),
                        vec![],
                    );
                }
                "sleep" => {
                    thread::spawn(|| {
                        thread::sleep(Duration::from_millis(800));
                        let _ = Command::new("rundll32.exe")
                            .args(["powrprof.dll,SetSuspendState", "0,1,0"])
                            .creation_flags(CREATE_NO_WINDOW)
                            .spawn();
                    });
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "Перевод ПК в спящий режим"}),
                        vec![],
                    );
                }
                "lock" => {
                    lock_workstation();
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "ПК заблокирован"}),
                        vec![],
                    );
                }
                "monitor_off" => {
                    state.monitor_on.store(false, Ordering::Relaxed);
                    monitor_off();
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "Монитор переведён в режим ожидания", "monitor_on": false}),
                        vec![],
                    );
                }
                "monitor_on" => {
                    state.monitor_on.store(true, Ordering::Relaxed);
                    monitor_on();
                    send_json(
                        req,
                        200,
                        &serde_json::json!({"ok": true, "message": "Монитор включён", "monitor_on": true}),
                        vec![],
                    );
                }
                _ => send_json(
                    req,
                    400,
                    &serde_json::json!({"ok": false, "message": "Неизвестное действие"}),
                    vec![],
                ),
            }
        }
        _ => send_json(req, 404, &serde_json::json!({"error": "Not found"}), vec![]),
    }
}

pub fn spawn_http_server(state: Arc<SharedState>) -> u16 {
    let base_port = state.cfg.lock().unwrap().port;
    let metrics = Arc::new(Mutex::new(RuntimeMetrics::new()));
    let apps_cache: Arc<Mutex<Option<(Instant, StartAppsPayload)>>> = Arc::new(Mutex::new(None));
    let icon_png = Arc::new(default_app_icon_png());

    let mut bound_server = None;
    let mut active_port = base_port;
    for p in base_port..=base_port.saturating_add(20) {
        let addr = format!("0.0.0.0:{}", p);
        if let Ok(s) = tiny_http::Server::http(&addr) {
            bound_server = Some(s);
            active_port = p;
            break;
        }
    }
    state.active_port.store(active_port, Ordering::Relaxed);

    if let Some(server) = bound_server {
        thread::spawn(move || {
            for req in server.incoming_requests() {
                let st = Arc::clone(&state);
                let mt = Arc::clone(&metrics);
                let ac = Arc::clone(&apps_cache);
                let ic = Arc::clone(&icon_png);
                thread::spawn(move || handle_request(req, st, mt, ac, ic));
            }
        });
    }
    active_port
}
