#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use isds_desktop::{State, commands};
use tauri::Manager;
#[cfg(all(feature = "offline-test", not(feature = "desktop-harness")))]
mod diagnostic;
#[cfg(feature = "desktop-harness")]
mod harness;

fn main() {
    let context = tauri::generate_context!();
    #[cfg(feature = "offline-test")]
    let context = {
        isds_desktop::live::authorize(isds_session::Source::Simulator)
            .expect("private offline home required");
        let mut private = context;
        private.config_mut().identifier.push_str(".fixture");
        private.config_mut().app.windows[0].incognito = !cfg!(feature = "desktop-harness");
        #[cfg(feature = "desktop-harness")]
        {
            private.config_mut().app.windows[0].drag_drop_enabled = false;
        }
        #[cfg(not(feature = "desktop-harness"))]
        if diagnostic::enabled() {
            private.config_mut().app.windows[0].background_throttling =
                Some(tauri::utils::config::BackgroundThrottlingPolicy::Disabled);
        }
        #[cfg(not(feature = "desktop-harness"))]
        diagnostic::start();
        private
    };
    let mut desktop = isds_desktop::Desktop::default();
    desktop.offline = std::env::args_os().skip(1).any(|arg| arg == "--offline");
    let builder = tauri::Builder::default()
        .manage(State::new(desktop))
        .setup(|app| {
            #[cfg(feature = "desktop-harness")]
            harness::start(app)?;
            #[cfg(feature = "offline-test")]
            eprintln!("stage: setup");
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
    #[cfg(feature = "desktop-harness")]
    let builder = builder
        .on_page_load(|_, event| {
            if event.event() == tauri::webview::PageLoadEvent::Finished
                && harness::bundled(event.url())
            {
                println!("bundled:ready");
            }
        })
        .plugin(
            tauri::plugin::Builder::<tauri::Wry>::new("offline-navigation")
                .on_navigation(|_, url| harness::bundled(url))
                .build(),
        )
        .invoke_handler(tauri::generate_handler![
            commands::bootstrap,
            commands::connect,
            commands::open_file,
            commands::poll,
            commands::action,
            harness::observation
        ]);
    #[cfg(all(feature = "offline-test", not(feature = "desktop-harness")))]
    let builder = builder
        .on_page_load(|webview, event| {
            eprintln!("stage: navigation {:?}", event.event());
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
            diagnostic::stage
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
                #[cfg(feature = "offline-test")]
                eprintln!("stage: window CloseRequested");
                if !close(app) {
                    api.prevent_close()
                }
            }
            tauri::RunEvent::ExitRequested { api, .. } => {
                #[cfg(feature = "offline-test")]
                eprintln!("stage: application ExitRequested");
                if !close(app) {
                    api.prevent_exit()
                }
            }
            _ => {}
        });
}

fn confirmed() -> bool {
    use rfd::{MessageButtons, MessageDialog, MessageDialogResult};
    #[cfg(all(feature = "offline-test", not(feature = "desktop-harness")))]
    if diagnostic::enabled() {
        return diagnostic::confirm();
    }
    MessageDialog::new()
        .set_title("End this session?")
        .set_description("Closing ends a hosted session for all clients and stops your recording.")
        .set_buttons(MessageButtons::OkCancel)
        .show()
        == MessageDialogResult::Ok
}
fn close(app: &tauri::AppHandle) -> bool {
    use rfd::MessageDialog;
    let state = app.state::<State>();
    let Ok(mut desktop) = state.lock() else {
        return false;
    };
    if (desktop.live.as_ref().is_some_and(|l| l.host.is_some()) || desktop.library.recording())
        && !confirmed()
    {
        return false;
    }
    if let Err(e) = desktop.close() {
        // Shutdown consumes the old owner even on error. Re-bootstrap the
        // retained window with the new generation before permitting retry.
        drop(desktop);
        let reload = app
            .get_webview_window("main")
            .is_some_and(|w| w.reload().is_ok());
        #[cfg(all(feature = "offline-test", not(feature = "desktop-harness")))]
        if diagnostic::enabled() {
            eprintln!("stage: shutdown failed reload={reload}: {}", e.message);
            return false;
        }
        if !reload {
            MessageDialog::new()
                .set_title("Shutdown failed")
                .set_description(&e.message)
                .show();
        }
        return false;
    }
    #[cfg(feature = "offline-test")]
    eprintln!("stage: shutdown complete");
    true
}
