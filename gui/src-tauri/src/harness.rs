//! Fixed requests from the private controller. No caller-supplied JavaScript.
use isds_desktop::{State, live};
#[cfg(target_os = "linux")]
use std::io::BufRead;
use std::sync::atomic::Ordering;
#[cfg(target_os = "linux")]
use tauri::Manager;

#[tauri::command]
pub fn observation(snapshot: serde_json::Value, state: tauri::State<'_, State>) -> Result<(), ()> {
    let data = serde_json::json!({
        "ui":snapshot,
        "session":state.lock().map_err(|_| ())?.session(),
        "factory":live::FACTORY.load(Ordering::Relaxed),
        "discovery":live::DISCOVERY.load(Ordering::Relaxed),
    });
    let line = data.to_string();
    if line.len() > 262144 {
        return Err(());
    }
    println!("{line}");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
pub fn start(_: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    Err("Linux harness only".into())
}

#[cfg(target_os = "linux")]
pub fn start(app: &tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    use webkit2gtk::{WebContextExt, WebViewExt};
    if std::env::var("WEBKIT_FORCE_SANDBOX").as_deref() != Ok("1")
        || std::env::var_os("ISDS_TEST_WINDOW").is_some()
    {
        return Err("private sandbox required".into());
    }
    let window = app.get_webview_window("main").ok_or("missing main")?;
    window.with_webview(|view| {
        if !view
            .inner()
            .context()
            .is_some_and(|ctx| ctx.is_sandbox_enabled())
        {
            std::process::exit(78);
        }
        println!("sandbox:enabled");
    })?;
    let recovery = std::env::var("ISDS_HARNESS_RECOVERY").as_deref() == Ok("1");
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            match line.as_str() {
                "observe" => {
                    if window.eval(include_str!("observe.js")).is_err() {
                        break;
                    }
                }
                request if request.starts_with("hit ") => {
                    let Ok([x, y]) = serde_json::from_str::<[u32; 2]>(&request[4..]) else {
                        break;
                    };
                    let script =
                        include_str!("observe.js").replace("/*POINT*/ null", &format!("[{x},{y}]"));
                    if window.eval(&script).is_err() {
                        break;
                    }
                }
                "reload" if recovery => {
                    if window.reload().is_err() {
                        break;
                    }
                }
                "finalization" if recovery => {
                    if let Ok(desktop) = window.state::<State>().lock()
                        && let Some((capture, _)) = &desktop.library.active
                        && let Some(name) = std::path::Path::new(&capture.path).file_name()
                    {
                        println!("{}", name.to_string_lossy());
                    }
                }
                "verify_failure" if recovery => {
                    if let Ok(desktop) = window.state::<State>().lock()
                        && !desktop.library.recording()
                        && desktop.shutdown_error.as_deref()
                            == Some("Shutdown failed: choose a new recording path")
                    {
                        println!("publication failed");
                    }
                }
                _ => break,
            }
        }
    });
    Ok(())
}
