#![windows_subsystem = "windows"]

mod config;
mod server;
mod tray;
mod ui;
mod win_api;

use config::{load_config, SharedState};
use server::spawn_http_server;
use tray::run_tray_loop;

fn main() {
    let cfg = load_config();
    let state = SharedState::new(cfg);
    spawn_http_server(state.clone());
    run_tray_loop(state);
}
