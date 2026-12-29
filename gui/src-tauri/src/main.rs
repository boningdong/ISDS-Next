#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use isds_desktop::{State, commands};
use tauri::Manager;

fn main() {
    tauri::Builder::default()
        .manage(State::default())
        .setup(|app| {
            #[cfg(feature = "offline-test")]
            let path = std::env::home_dir()
                .ok_or("missing fixture home")?
                .join("captures");
            #[cfg(not(feature = "offline-test"))]
            let path = app.path().document_dir()?.join("ISDS Next");
            app.state::<State>()
                .lock()
                .map_err(|_| "instrument stopped")?
                .library
                .directory = Some(path);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::connect,
            commands::open_file,
            commands::poll,
            commands::action
        ])
        .run(tauri::generate_context!())
        .expect("desktop runtime failed");
}
