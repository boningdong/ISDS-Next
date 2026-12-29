//! Desktop command boundary for shared Rust instrument operations.
pub mod live;
pub mod packet;

use isds_instrument::failure::Failure;
use isds_session::Source;
use std::sync::Mutex;

#[derive(Default)]
pub struct Desktop {
    pub live: Option<live::Live>,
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
        Ok(())
    }
    pub fn close(&mut self) -> Result<(), Failure> {
        self.live.take().map_or(Ok(()), live::Live::stop)
    }
}

pub type State = Mutex<Desktop>;

pub mod commands {
    use super::*;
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
