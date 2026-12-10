#![windows_subsystem = "windows"]

mod config;
mod server;
mod tray;
mod ui;
mod updater;
mod win_api;

use config::{load_config, SharedState};
use server::spawn_http_server;
use tray::run_tray_loop;
use updater::spawn_startup_update_check;
use win_api::open_url_in_browser;

fn main() {
    let silent = std::env::args().any(|a| a == "--silent" || a == "--minimized");
    let cfg = load_config();
    let state = SharedState::new(cfg);
    let port = spawn_http_server(state.clone());
    spawn_startup_update_check(state.clone());
    if !silent {
        open_url_in_browser(&format!("http://127.0.0.1:{}/qr", port));
    }
    run_tray_loop(state);
}
