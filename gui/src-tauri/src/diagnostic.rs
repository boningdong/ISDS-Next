//! Compiled only in marked, device-disabled fixture builds.
use isds_desktop::{
    State,
    live::{DISCOVERY, FACTORY},
};
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering::SeqCst},
};
use tauri::Manager;
static CANCEL: AtomicBool = AtomicBool::new(false);
static PEER: Mutex<Option<isds_session::SharedClient>> = Mutex::new(None);
pub fn enabled() -> bool {
    std::env::var_os("ISDS_TEST_WINDOW").is_some()
}
pub fn start() {
    eprintln!("stage: private offline home verified");
    if enabled() {
        std::thread::spawn(|| {
            let seconds = if std::env::var_os("ISDS_TEST_MEASURE").is_some() {
                65
            } else {
                45
            };
            std::thread::sleep(std::time::Duration::from_secs(seconds));
            eprintln!(
                "watchdog: no exit after {seconds}s; factory={} discovery={}",
                FACTORY.load(SeqCst),
                DISCOVERY.load(SeqCst)
            );
        });
    }
}
pub fn confirm() -> bool {
    let accepted = !CANCEL.swap(false, SeqCst);
    eprintln!("stage: confirm={accepted}");
    accepted
}
#[tauri::command]
pub async fn stage(app: tauri::AppHandle, name: String) -> Result<bool, String> {
    if !enabled() {
        return Err("disabled".into());
    }
    let window = app.get_webview_window("main").ok_or("window gone")?;
    eprintln!(
        "stage: {name} factory={} discovery={}",
        FACTORY.load(SeqCst),
        DISCOVERY.load(SeqCst)
    );
    match name.as_str() {
        "begin" => return Ok(app.state::<State>().lock().map_err(|_| "state")?.offline),
        "virtual input" => {
            return Ok(cfg!(target_os = "linux") && std::env::var_os("ISDS_PRIVATE_XVFB").is_some());
        }
        "measure" => return Ok(std::env::var_os("ISDS_TEST_MEASURE").is_some()),
        "minimum size" => window
            .set_size(tauri::LogicalSize::new(360., 340.))
            .map_err(|e| e.to_string())?,
        "full size" => window
            .set_size(tauri::LogicalSize::new(1440., 900.))
            .map_err(|e| e.to_string())?,
        "failure test" => return Ok(std::env::var_os("ISDS_TEST_FAILURE").is_some()),
        "after failure" => {
            return Ok(app
                .state::<State>()
                .lock()
                .map_err(|_| "state")?
                .shutdown_error
                .is_some());
        }
        "fault" => {
            app.state::<State>()
                .lock()
                .map_err(|_| "state")?
                .library
                .failure = Some(isds_instrument::failure::Failure::new(
                "recording_incomplete",
                "fixture finalization error",
            ));
            window.close().map_err(|e| e.to_string())?;
        }
        "reloaded" => return Ok(PEER.lock().unwrap().is_some()),
        "claim" => {
            use isds_session::{Role, Source, attach_shared};
            let mut peer =
                attach_shared(Source::Simulator, Role::Ai).map_err(|_| "fixture attach")?;
            let basis = peer.inspect().map_err(|_| "fixture inspect")?;
            peer.claim(&basis).map_err(|_| "fixture claim")?;
            *PEER.lock().unwrap() = Some(peer);
        }
        "reclaimed" => {
            let mut peer = PEER.lock().unwrap();
            return Ok(peer
                .as_mut()
                .ok_or("missing peer")?
                .inspect()
                .map_err(|_| "fixture inspect")?
                .controller
                == 0);
        }
        "resize" => window
            .set_size(tauri::LogicalSize::new(760., 480.))
            .map_err(|e| e.to_string())?,
        "cancel" | "close" => {
            CANCEL.store(name == "cancel", SeqCst);
            window.close().map_err(|e| e.to_string())?
        }
        "cancelled" => return Ok(!CANCEL.load(SeqCst)),
        "quit" => app.exit(0),
        "failed" => app.exit(1),
        _ => {}
    }
    Ok(true)
}
