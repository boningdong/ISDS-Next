use super::{
    Failure,
    view::{Tab, View},
};
pub use isds_instrument::playback::{Player, Transport};
use std::path::Path;
impl View {
    pub fn open_offline(&mut self, path: String) -> Result<(), Failure> {
        self.offline = true;
        let path = Path::new(&path);
        let name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .chars()
            .take(512)
            .flat_map(char::escape_default)
            .collect();
        let mut player = Player::new(path, name, self.percent);
        if let Some(error) = player.error.take() {
            return Err(error);
        }
        self.player = Some(player);
        Ok(())
    }

    pub fn open_saved(&mut self, number: u64) {
        if self.offline || self.library.recording() {
            return;
        }
        let Some((index, saved)) = self
            .library
            .saved
            .iter()
            .rev()
            .enumerate()
            .find(|(_, s)| s.capture.number == number)
        else {
            return;
        };
        self.library.selected = index;
        let live = self
            .player
            .as_ref()
            .map_or(self.percent, |p| p.live_percent);
        self.player = Some(Player::new(
            Path::new(&saved.capture.path),
            format!("Capture {number:02}"),
            live,
        ));
        self.percent = 50;
        self.spectra.take();
        self.tab = Tab::Scope;
    }

    pub fn return_live(&mut self) {
        if !self.offline
            && let Some(p) = self.player.take()
        {
            self.percent = p.live_percent;
            self.spectra.take();
            self.tab = Tab::Scope;
            self.resume();
        }
    }

    pub fn advance_playback(&mut self) -> Result<bool, Failure> {
        let Some(p) = self.player.as_mut() else {
            return Ok(false);
        };
        let previous = p.transport.shown;
        match p.advance() {
            Ok(busy) => {
                if previous != p.transport.shown {
                    self.spectra.take();
                }
                Ok(busy)
            }
            Err(error) if self.offline => Err(error),
            Err(error) => {
                p.error = Some(error);
                p.transport = Transport::default();
                p.snapshot = None;
                p.file = None;
                self.spectra.take();
                if let Some(palette) = &mut self.palette {
                    palette.failed = true;
                }
                Ok(false)
            }
        }
    }
}
