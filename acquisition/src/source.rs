use crate::{Frame, FrameError, Settings};

#[derive(Debug)]
pub struct Capabilities<'a> {
    pub channels: &'a [u8],
    pub rates_hz: &'a [u32],
    pub max_samples_per_channel: usize,
}

impl Capabilities<'_> {
    pub fn validate(&self, settings: Settings) -> Result<(), SourceError> {
        if !self.rates_hz.contains(&settings.rate_hz) {
            return Err(SourceError::UnsupportedRate);
        }
        if !(1..=self.max_samples_per_channel).contains(&settings.samples_per_channel) {
            return Err(SourceError::InvalidCount);
        }
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SourceError {
    AlreadyRunning,
    Stopped,
    UnsupportedRate,
    InvalidCount,
    CounterExhausted,
    /// Terminal acquisition failure with further detail supplied by the source.
    CaptureFailed,
    Disconnected,
    Timeout,
    ShortTransfer {
        expected_bytes: usize,
        actual_bytes: usize,
    },
    InvalidFrame(FrameError),
}

/// Synchronous acquisition of all advertised channels at one shared rate.
/// Configuration changes take effect on the next pull. Rejected requests
/// leave settings unchanged. A disconnect ends the run.
pub trait Source {
    fn capabilities(&self) -> Capabilities<'_>;
    fn start(&mut self, settings: Settings) -> Result<(), SourceError>;
    fn configure(&mut self, settings: Settings) -> Result<(), SourceError>;
    fn pull(&mut self) -> Result<Frame, SourceError>;
    fn stop(&mut self) -> Result<(), SourceError>;
}
