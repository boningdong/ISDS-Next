#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use isds_desktop::{State, commands};

fn main() {
    tauri::Builder::default()
        .manage(State::default())
        .invoke_handler(tauri::generate_handler![
            commands::connect,
            commands::poll,
            commands::action
        ])
        .run(tauri::generate_context!())
        .expect("desktop runtime failed");
}
