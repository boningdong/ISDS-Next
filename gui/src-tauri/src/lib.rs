//! Desktop command boundary for shared Rust instrument operations.
mod history;
pub mod live;
pub mod packet;

use isds_instrument::failure::Failure;
use isds_session::Source;
use std::sync::Mutex;

#[derive(Default)]
pub struct Desktop {
    generation: u32,
    pub shutdown_error: Option<String>,
    pub offline: bool,
    pub live: Option<live::Live>,
    pub player: Option<isds_instrument::playback::Player>,
    pub library: isds_instrument::recording::Library,
}

impl Desktop {
    pub fn session(&self) -> serde_json::Value {
        let source = self
            .live
            .as_ref()
            .map_or("", |l| match l.client.identity().source {
                Source::Simulator => "Simulated",
                Source::Device => "Device",
            });
        serde_json::json!({
            "generation":self.generation,"source":source,"player":self.player.is_some(),"offline":self.offline,
            "owner": self.live.as_ref().is_some_and(|l| l.host.is_some()),
            "recording": self.library.recording(),
            "trigger": self.live.as_ref().map(|l| packet::trigger(l.requested_trigger))
        })
    }
    pub fn bootstrap(&mut self) -> serde_json::Value {
        let first = self.generation == 0;
        self.generation += 1;
        let mut info = self.session();
        info["first"] = first.into();
        info["shutdownError"] = self.shutdown_error.clone().into();
        info
    }
    pub fn check(&self, generation: u32) -> Result<(), Failure> {
        if self.generation != generation || generation == 0 {
            return Err(Failure::new(
                "stale_session",
                "Source changed; refresh the window",
            ));
        }
        Ok(())
    }
    pub fn connect(&mut self, simulator: bool) -> Result<(), Failure> {
        if self.offline {
            return Err(Failure::new("offline", "Offline file mode"));
        }
        if self.live.is_some() || self.player.is_some() {
            return Err(Failure::new("connected", "Disconnect first"));
        }
        self.live = Some(live::Live::start(if simulator {
            Source::Simulator
        } else {
            Source::Device
        })?);
        self.shutdown_error = None;
        self.generation += 1;
        Ok(())
    }
    pub fn close(&mut self) -> Result<(), Failure> {
        self.generation += 1;
        self.player = None;
        let pending = self.library.close(true);
        let mut result = self.live.take().map_or(Ok(()), live::Live::stop);
        if let Err(e) = pending.and_then(|p| p.map_or(Ok(()), |file| file.finish(result.is_ok()))) {
            result = Err(match result {
                Ok(()) => e,
                Err(first) => first.with_cleanup(e),
            })
        }
        self.shutdown_error = result
            .as_ref()
            .err()
            .map(|e| format!("Shutdown failed: {}", e.message));
        result
    }
    pub fn open(&mut self, path: &std::path::Path) -> Result<(), Failure> {
        if self.library.recording() {
            return Err(Failure::new(
                "recording",
                "Stop recording before opening a file",
            ));
        }
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let mut player = isds_instrument::playback::Player::new(path, name, 50);
        if let Some(error) = player.error.take() {
            return Err(error);
        }
        self.player = Some(player);
        self.shutdown_error = None;
        self.generation += 1;
        Ok(())
    }
}

pub type State = Mutex<Desktop>;

pub mod commands {
    use super::*;
    use serde_json::Value;
    #[tauri::command]
    pub async fn bootstrap(state: tauri::State<'_, State>) -> Result<Value, Failure> {
        Ok(state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?
            .bootstrap())
    }
    #[tauri::command]
    pub async fn open_file(
        state: tauri::State<'_, State>,
        generation: u32,
    ) -> Result<Option<Value>, Failure> {
        state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?
            .check(generation)?;
        #[cfg(feature = "desktop-harness")]
        let path = {
            live::authorize(Source::Simulator)?;
            let home = std::env::home_dir().ok_or(isds_session::Error::UnsafePath)?;
            let choice = std::fs::read_to_string(home.join("picker")).unwrap_or_default();
            let _ = std::fs::remove_file(home.join("picker"));
            match choice.as_str() {
                "fixture" => Some(home.join("fixture.isds")),
                "invalid" => Some(home.join("invalid.isds")),
                _ => None,
            }
        };
        #[cfg(all(feature = "offline-test", not(feature = "desktop-harness")))]
        let path = std::env::home_dir().map(|p| p.join("fixture.isds"));
        #[cfg(not(feature = "offline-test"))]
        let path = rfd::AsyncFileDialog::new()
            .add_filter("ISDS recording", &["isds"])
            .pick_file()
            .await
            .map(|file| file.path().to_owned());
        if let Some(path) = path {
            let mut desktop = state
                .lock()
                .map_err(|_| Failure::new("worker", "Instrument stopped"))?;
            desktop.check(generation)?;
            desktop.open(&path)?;
            Ok(Some(desktop.session()))
        } else {
            Ok(None)
        }
    }
    #[tauri::command]
    pub async fn poll(
        state: tauri::State<'_, State>,
        view: packet::Viewport,
        generation: u32,
    ) -> Result<tauri::ipc::Response, Failure> {
        let mut desktop = state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?;
        desktop.check(generation)?;
        let result = desktop.poll(view);
        #[cfg(feature = "offline-test")]
        {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static COUNT: AtomicUsize = AtomicUsize::new(0);
            let i = COUNT.fetch_add(1, Ordering::Relaxed);
            if i < 3 || i.is_multiple_of(100) {
                eprintln!("stage: poll {i} bytes={:?}", result.as_ref().map(Vec::len));
            }
        }
        result.map(tauri::ipc::Response::new)
    }
    #[tauri::command]
    pub async fn action(
        state: tauri::State<'_, State>,
        action: packet::Action,
        generation: u32,
    ) -> Result<Value, Failure> {
        let mut desktop = state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?;
        desktop.check(generation)?;
        desktop.action(action)?;
        Ok(desktop.session())
    }
    #[tauri::command]
    pub async fn connect(
        state: tauri::State<'_, State>,
        simulator: bool,
        generation: u32,
    ) -> Result<Value, Failure> {
        let mut desktop = state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?;
        desktop.check(generation)?;
        desktop.connect(simulator)?;
        Ok(desktop.session())
    }
}
