use crate::{CaptureSettings, ConversionError, Error, RawCapture};
use isds_acquisition::{Capabilities, Frame, FrameError, Settings, Source, SourceError};
use std::sync::mpsc::{self, Receiver, Sender};

#[derive(Debug)]
pub enum CaptureFailure {
    Device(Error),
    Invalid(ConversionError),
}

/// Own one exclusive capture closure for the source lifetime.
/// A failed pull retires this instance. The receiver preserves the detailed
/// terminal cause (including nested shutdown errors) across Stream's Copy error.
pub struct DeviceSource<C> {
    capture: C,
    preset: CaptureSettings,
    session: u64,
    number: u64,
    running: bool,
    failure: Option<Sender<CaptureFailure>>,
}

impl<C: FnMut(CaptureSettings) -> Result<RawCapture, Error>> DeviceSource<C> {
    pub fn new(session: u64, capture: C) -> (Self, Receiver<CaptureFailure>) {
        let (tx, rx) = mpsc::channel();
        (
            Self {
                capture,
                preset: CaptureSettings::default(),
                session,
                number: 0,
                running: false,
                failure: Some(tx),
            },
            rx,
        )
    }

    pub fn settings(&self) -> Settings {
        Settings {
            rate_hz: self.preset.rate_hz,
            samples_per_channel: self.preset.samples_per_channel,
        }
    }

    fn select(&mut self, settings: Settings) -> Result<(), SourceError> {
        self.capabilities().validate(settings)?;
        if settings.samples_per_channel != self.preset.samples_per_channel {
            return Err(SourceError::InvalidCount);
        }
        self.preset.rate_hz = settings.rate_hz;
        Ok(())
    }
}

impl<C: FnMut(CaptureSettings) -> Result<RawCapture, Error>> Source for DeviceSource<C> {
    fn capabilities(&self) -> Capabilities<'_> {
        Capabilities {
            channels: &self.preset.channels,
            rates_hz: &crate::profile::RATES,
            max_samples_per_channel: self.preset.samples_per_channel,
        }
    }

    fn start(&mut self, settings: Settings) -> Result<(), SourceError> {
        if self.running {
            return Err(SourceError::AlreadyRunning);
        }
        if self.failure.is_none() {
            return Err(SourceError::Stopped);
        }
        self.select(settings)?;
        self.running = true;
        Ok(())
    }

    fn configure(&mut self, settings: Settings) -> Result<(), SourceError> {
        if !self.running {
            return Err(SourceError::Stopped);
        }
        self.select(settings)
    }

    fn pull(&mut self) -> Result<Frame, SourceError> {
        if !self.running {
            return Err(SourceError::Stopped);
        }
        let Some(number) = self.number.checked_add(1) else {
            self.running = false;
            self.failure.take();
            return Err(SourceError::CounterExhausted);
        };
        self.number = number;
        (self.capture)(self.preset.clone())
            .map_err(CaptureFailure::Device)
            .and_then(|raw| {
                if raw.settings != self.preset {
                    return Err(CaptureFailure::Invalid(
                        ConversionError::UnsupportedSettings,
                    ));
                }
                raw.into_frame(self.session, number)
                    .map_err(CaptureFailure::Invalid)
            })
            .map_err(|failure| {
                self.running = false;
                let cause = match &failure {
                    CaptureFailure::Device(Error::Timeout) => SourceError::Timeout,
                    CaptureFailure::Device(Error::Disconnected) => SourceError::Disconnected,
                    CaptureFailure::Device(_) => SourceError::CaptureFailed,
                    CaptureFailure::Invalid(ConversionError::InvalidFrame(e)) => {
                        SourceError::InvalidFrame(*e)
                    }
                    CaptureFailure::Invalid(ConversionError::LengthMismatch { .. }) => {
                        SourceError::InvalidFrame(FrameError::LengthMismatch)
                    }
                    CaptureFailure::Invalid(_) => SourceError::CaptureFailed,
                };
                if let Some(tx) = self.failure.take() {
                    let _ = tx.send(failure);
                }
                cause
            })
    }

    fn stop(&mut self) -> Result<(), SourceError> {
        // Each capture already attempted shutdown, even on a transfer failure.
        if !std::mem::take(&mut self.running) {
            return Err(SourceError::Stopped);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::UnverifiedInputs;

    #[test]
    fn exact_preset_and_counter_checked_before_capture() {
        let (mut source, _) = DeviceSource::new(1, |_| panic!("unexpected capture"));
        let preset = source.settings();
        assert_eq!(source.pull(), Err(SourceError::Stopped));
        assert_eq!(
            source.start(Settings {
                rate_hz: 2,
                ..preset
            }),
            Err(SourceError::UnsupportedRate)
        );
        for n in [0, 1, 16383, 16385] {
            assert_eq!(
                source.start(Settings {
                    samples_per_channel: n,
                    ..preset
                }),
                Err(SourceError::InvalidCount)
            );
        }
        source.start(preset).unwrap();
        assert_eq!(source.start(preset), Err(SourceError::AlreadyRunning));
        assert_eq!(
            source.configure(Settings {
                samples_per_channel: 3,
                ..preset
            }),
            Err(SourceError::InvalidCount)
        );
        source.number = u64::MAX;
        assert_eq!(source.pull(), Err(SourceError::CounterExhausted));
        assert_eq!(source.start(preset), Err(SourceError::Stopped));
    }

    #[test]
    fn malformed_capture_is_terminal_before_delivery() {
        for (len, channels, rate) in [
            (32767, vec![1, 2], 1_000_000),
            (32769, vec![1, 2], 1_000_000),
            (32768, vec![2, 1], 1_000_000),
            (32768, vec![1, 2], 4_000_000),
        ] {
            let (mut source, errors) = DeviceSource::new(1, |mut settings| {
                settings.channels.clone_from(&channels);
                settings.rate_hz = rate;
                Ok(RawCapture {
                    scales: None,
                    settings,
                    elapsed: Default::default(),
                    adc_codes: vec![0; len],
                    unverified_inputs: UnverifiedInputs {
                        requested_gain: "wide",
                        requested_coupling: "DC",
                    },
                })
            });
            source.start(source.settings()).unwrap();
            assert!(source.pull().is_err());
            assert!(matches!(errors.try_recv(), Ok(CaptureFailure::Invalid(_))));
            assert_eq!(source.pull(), Err(SourceError::Stopped));
            assert_eq!(source.start(source.settings()), Err(SourceError::Stopped));
        }
    }
}
