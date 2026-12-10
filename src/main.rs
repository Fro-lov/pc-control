#![windows_subsystem = "windows"]

mod config;
mod server;
mod tray;
mod ui;
mod updater;
mod win_api;

use config::{load_config, save_config, SharedState};
use server::spawn_http_server;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;
use tray::run_tray_loop;
use updater::{parse_semver, spawn_startup_update_check, CURRENT_VERSION};
use win_api::{enable_dpi_awareness, get_router_net_info, open_url_in_browser};
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn notify_existing_instance(base_port: u16) -> bool {
    let mut ports: Vec<u16> = (base_port..=base_port.saturating_add(20)).collect();
    if base_port != 8765 {
        ports.extend(8765..=8775);
    }
    for p in ports {
        let addr: SocketAddr = format!("127.0.0.1:{}", p).parse().unwrap();
        let Ok(mut stream) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) else {
            continue;
        };
        let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
        let req = format!(
            "GET /api/instance?ver={} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n",
            CURRENT_VERSION
        );
        if stream.write_all(req.as_bytes()).is_err() {
            continue;
        }
        let mut resp = String::new();
        let _ = stream.read_to_string(&mut resp);
        if let Some(body) = resp.split("\r\n\r\n").nth(1) {
            if let Ok(json) = serde_json::from_str::<serde_json::Value>(body) {
                if json.get("app").and_then(|v| v.as_str()) == Some("pc-control") {
                    let running_ver = json.get("version").and_then(|v| v.as_str()).unwrap_or("0.0.0");
                    if parse_semver(CURRENT_VERSION) > parse_semver(running_ver) {
                        if let Ok(mut s2) = TcpStream::connect_timeout(&addr, Duration::from_millis(250)) {
                            let r2 = "POST /api/instance?action=takeover HTTP/1.1\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = s2.write_all(r2.as_bytes());
                        }
                        for _ in 0..25 {
                            if std::net::TcpListener::bind(("0.0.0.0", p)).is_ok() {
                                break;
                            }
                            std::thread::sleep(Duration::from_millis(100));
                        }
                        return false; // Take over
                    }
                    return true; // Running instance notified user
                }
            }
        }
    }
    true
}

fn main() {
    enable_dpi_awareness();
    let cfg = load_config();
    let base_port = cfg.port;

    unsafe {
        let name: Vec<u16> = "Local\\PcControlSingleInstance"
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        let _mutex = CreateMutexW(std::ptr::null(), 0, name.as_ptr());
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if notify_existing_instance(base_port) {
                return;
            }
        }
    }

    let silent = std::env::args().any(|a| a == "--silent" || a == "--minimized");
    let has_devices = !cfg.devices.is_empty();
    let should_open_browser =
        !silent && (!has_devices || cfg.open_on_start_with_devices);

    // Wait briefly for LAN IP on autostart if network is still coming up
    let mut lan_ip = get_router_net_info().lan_ip;
    if lan_ip == "127.0.0.1" {
        for _ in 0..4 {
            std::thread::sleep(Duration::from_secs(1));
            lan_ip = get_router_net_info().lan_ip;
            if lan_ip != "127.0.0.1" {
                break;
            }
        }
    }

    let mut cfg_mut = cfg;
    let mut ip_changed_old: Option<String> = None;
    if lan_ip != "127.0.0.1" {
        if let Some(ref prev) = cfg_mut.last_lan_ip {
            if prev != &lan_ip && has_devices {
                ip_changed_old = Some(prev.clone());
            }
        }
        if cfg_mut.last_lan_ip.as_deref() != Some(lan_ip.as_str()) {
            cfg_mut.last_lan_ip = Some(lan_ip);
            save_config(&cfg_mut);
        }
    }

    let state = SharedState::new(cfg_mut);
    let port = spawn_http_server(state.clone());
    spawn_startup_update_check(state.clone());

    let startup_msg = if let Some(old_ip) = ip_changed_old {
        open_url_in_browser(&format!(
            "http://127.0.0.1:{}/qr?ip_changed=1&old={}",
            port, old_ip
        ));
        "Сменился локальный IP компьютера — откройте новый QR-код для телефона"
    } else if should_open_browser {
        open_url_in_browser(&format!("http://127.0.0.1:{}/qr", port));
        "PC-Control запущено, открываю панель управления в браузере..."
    } else {
        "PC-Control запущено в фоне"
    };

    run_tray_loop(state, startup_msg);
}
