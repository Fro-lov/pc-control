#![windows_subsystem = "windows"]

mod config;
mod server;
mod tray;
mod ui;
mod updater;
mod win_api;

use config::{load_config, SharedState};
use server::spawn_http_server;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::time::Duration;
use tray::run_tray_loop;
use updater::{parse_semver, spawn_startup_update_check, CURRENT_VERSION};
use win_api::open_url_in_browser;
use windows_sys::Win32::Foundation::{GetLastError, ERROR_ALREADY_EXISTS};
use windows_sys::Win32::System::Threading::CreateMutexW;

fn notify_existing_instance(base_port: u16) -> bool {
    let start_port = base_port.min(8765);
    let end_port = base_port.saturating_add(20).max(8790);
    for p in start_port..=end_port {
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
                        std::thread::sleep(Duration::from_millis(700));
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
    let should_open_browser =
        !silent && (cfg.devices.is_empty() || cfg.open_on_start_with_devices);

    let state = SharedState::new(cfg);
    let port = spawn_http_server(state.clone());
    spawn_startup_update_check(state.clone());

    let startup_msg = if should_open_browser {
        open_url_in_browser(&format!("http://127.0.0.1:{}/qr", port));
        "PC-Control запущено, открываю панель управления в браузере..."
    } else {
        "PC-Control запущено в фоне"
    };

    run_tray_loop(state, startup_msg);
}
