#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use isds_desktop::{State, commands};
use tauri::Manager;

fn main() {
    let context = tauri::generate_context!();
    #[cfg(feature = "offline-test")]
    let context = {
        isds_desktop::live::authorize(isds_session::Source::Simulator)
            .expect("private offline home required");
        let mut private = context;
        private.config_mut().app.windows[0].incognito = true;
        private
    };
    let mut desktop = isds_desktop::Desktop::default();
    desktop.offline = std::env::args_os().skip(1).any(|arg| arg == "--offline");
    let builder = tauri::Builder::default()
        .manage(State::new(desktop))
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
        });
    #[cfg(feature = "offline-test")]
    let builder = builder
        .on_page_load(|webview, event| {
            if event.event() == tauri::webview::PageLoadEvent::Finished
                && std::env::var_os("ISDS_TEST_WINDOW").is_some()
            {
                webview
                    .eval(include_str!("../tests/window.js"))
                    .expect("native offline checks");
            }
        })
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::connect,
            commands::open_file,
            commands::poll,
            commands::action,
            finish_test
        ]);
    #[cfg(not(feature = "offline-test"))]
    let builder = builder.invoke_handler(tauri::generate_handler![
        commands::bootstrap,
        commands::connect,
        commands::open_file,
        commands::poll,
        commands::action
    ]);
    builder
        .build(context)
        .expect("desktop runtime failed")
        .run(|app, event| match event {
            tauri::RunEvent::WindowEvent {
                event: tauri::WindowEvent::CloseRequested { api, .. },
                ..
            } => {
                if !close(app) {
                    api.prevent_close()
                }
            }
            tauri::RunEvent::ExitRequested { api, .. } if !close(app) => api.prevent_exit(),
            _ => {}
        });
}

#[cfg(feature = "offline-test")]
#[tauri::command]
fn finish_test(app: tauri::AppHandle, report: String, passed: bool) {
    println!("Offline webview: {report}");
    let result = app.state::<State>().lock().expect("offline test").close();
    if let Err(e) = &result {
        eprintln!("{}", e.message)
    }
    app.exit(if passed && result.is_ok() { 0 } else { 1 });
}

fn close(app: &tauri::AppHandle) -> bool {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    let state = app.state::<State>();
    let Ok(mut desktop) = state.lock() else {
        return false;
    };
    if (desktop.live.as_ref().is_some_and(|l| l.host.is_some()) || desktop.library.recording())
        && MessageDialog::new()
            .set_title("End this session?")
            .set_description(
                "Closing ends a hosted session for all clients and stops your recording.",
            )
            .set_buttons(MessageButtons::OkCancel)
            .show()
            != MessageDialogResult::Ok
    {
        return false;
    }
    if let Err(e) = desktop.close() {
        MessageDialog::new()
            .set_title("Shutdown failed")
            .set_description(&e.message)
            .show();
        return false;
    }
    true
}
