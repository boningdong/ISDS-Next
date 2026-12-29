//! Desktop command boundary for shared Rust instrument operations.
pub mod live;
pub mod packet;

use isds_instrument::failure::Failure;
use isds_session::Source;
use std::sync::Mutex;

#[derive(Default)]
pub struct Desktop {
    pub live: Option<live::Live>,
    pub player: Option<isds_instrument::playback::Player>,
    pub library: isds_instrument::recording::Library,
}

impl Desktop {
    pub fn connect(&mut self, simulator: bool) -> Result<(), Failure> {
        if self.live.is_some() {
            return Err(Failure::new("connected", "Disconnect first"));
        }
        self.live = Some(live::Live::start(if simulator {
            Source::Simulator
        } else {
            Source::Device
        })?);
        self.player = None;
        Ok(())
    }
    pub fn close(&mut self) -> Result<(), Failure> {
        self.player = None;
        let pending = self.library.close(true);
        let mut result = self.live.take().map_or(Ok(()), live::Live::stop);
        if let Err(e) = pending.and_then(|p| p.map_or(Ok(()), |file| file.finish(result.is_ok()))) {
            result = Err(match result {
                Ok(()) => e,
                Err(first) => first.with_cleanup(e),
            })
        }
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
        Ok(())
    }
}

pub type State = Mutex<Desktop>;

pub mod commands {
    use super::*;
    #[tauri::command]
    pub async fn open_file(state: tauri::State<'_, State>) -> Result<bool, Failure> {
        #[cfg(feature = "offline-test")]
        let path = std::env::home_dir().map(|p| p.join("fixture.isds"));
        #[cfg(not(feature = "offline-test"))]
        let path = rfd::AsyncFileDialog::new()
            .add_filter("ISDS recording", &["isds"])
            .pick_file()
            .await
            .map(|file| file.path().to_owned());
        if let Some(path) = path {
            state
                .lock()
                .map_err(|_| Failure::new("worker", "Instrument stopped"))?
                .open(&path)?;
            Ok(true)
        } else {
            Ok(false)
        }
    }
    #[tauri::command]
    pub async fn poll(
        state: tauri::State<'_, State>,
        view: packet::Viewport,
    ) -> Result<tauri::ipc::Response, Failure> {
        state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?
            .poll(view)
            .map(tauri::ipc::Response::new)
    }
    #[tauri::command]
    pub async fn action(
        state: tauri::State<'_, State>,
        action: packet::Action,
    ) -> Result<(), Failure> {
        state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?
            .action(action)
    }
    #[tauri::command]
    pub async fn connect(state: tauri::State<'_, State>, simulator: bool) -> Result<(), Failure> {
        state
            .lock()
            .map_err(|_| Failure::new("worker", "Instrument stopped"))?
            .connect(simulator)
    }
}
