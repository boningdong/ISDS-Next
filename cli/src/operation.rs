use crate::arguments::{Backend, Command, Request};
use crate::failure::Failure;
use crate::replay::Position;
use isds_acquisition::{Frame, Settings, Simulator, Source};
use isds_analysis::{Clipping, Measurement};
use isds_device::{Capabilities, CaptureSettings, Error, RawCapture};

pub struct Identity {
    pub model: Option<String>,
    pub channels: Vec<u8>,
    pub advertised_hz: Option<Vec<u32>>,
    pub capture_rates_hz: Vec<u32>,
    pub min_samples: usize,
    pub max_samples: usize,
}

#[derive(Clone, Copy)]
pub enum Selection {
    Replay(Position),
    Shared { revision: u64 },
}

pub enum Output {
    Session(isds_session::Snapshot, isds_session::Identity),
    Interactive,
    Help,
    Identity(Identity),
    Preview(CaptureSettings),
    Raw(RawCapture),
    Batch(Vec<RawCapture>),
    Capture(Frame, Option<Selection>),
    Measured(Frame, Measurement, Option<Selection>),
    Recorded(crate::record::Summary),
}

impl Output {
    pub fn live(frame: Frame) -> Self {
        Self::Capture(frame, None)
    }
}

pub fn execute(
    request: &Request,
    backend: Option<Backend>,
    identify: impl FnOnce() -> Result<Capabilities, Error>,
    capture: impl FnOnce(CaptureSettings) -> Result<RawCapture, Error>,
) -> Result<Output, Failure> {
    match backend {
        None => Ok(Output::Help),
        Some(Backend::Replay) => crate::replay::execute(request),
        Some(Backend::Device) => device(request, identify, capture),
        Some(Backend::Simulated) => simulated(request),
    }
}

fn device(
    request: &Request,
    identify: impl FnOnce() -> Result<Capabilities, Error>,
    capture: impl FnOnce(CaptureSettings) -> Result<RawCapture, Error>,
) -> Result<Output, Failure> {
    let preset = CaptureSettings::default();
    if request.command == Command::Identify {
        let scope = identify()?;
        let supported = scope.validate(&preset.channels, preset.rate_hz).is_ok();
        return Ok(Output::Identity(Identity {
            model: Some(scope.model),
            channels: (1..=scope.channels).collect(),
            advertised_hz: Some(scope.advertised_hz),
            capture_rates_hz: supported.then_some(preset.rate_hz).into_iter().collect(),
            min_samples: preset.samples_per_channel,
            max_samples: preset.samples_per_channel,
        }));
    }
    request.device_settings(&preset)?;
    let channel = request.selected(&preset.channels)?;
    match request.command {
        Command::Settings => Ok(Output::Preview(preset)),
        Command::Measure => {
            let session = session_id()?;
            let frame = convert(capture(preset)?, session)?;
            #[cfg(isds_qualification)]
            {
                let run = crate::qualification::run();
                crate::qualification::require(run.original(&frame))?;
                run.consume(&frame, "measure")?;
            }
            measure(frame, channel, None)
        }
        Command::Capture => Ok(Output::Raw(capture(preset)?)),
        _ => Err(Failure::usage()),
    }
}

pub fn convert(raw: RawCapture, session: u64) -> Result<Frame, Failure> {
    raw.into_frame(session, 1)
        .map_err(|err| Failure::new("invalid_frame", format!("check raw capture: {err:?}")))
}

pub fn session_id() -> Result<u64, Failure> {
    getrandom::u64()
        .map_err(|_| Failure::new("source_failed", "cannot allocate a random session ID"))
}

impl Request {
    pub fn initial(&self, backend: Backend) -> Result<Settings, Failure> {
        match backend {
            Backend::Device => self.device_settings(&CaptureSettings::default()),
            Backend::Simulated => {
                let settings = self.simulator_settings();
                Simulator::profile().validate(settings)?;
                Ok(settings)
            }
            Backend::Replay => Err(Failure::usage()),
        }
    }
    pub fn device_settings(&self, preset: &CaptureSettings) -> Result<Settings, Failure> {
        let settings = self.settings(preset.rate_hz, preset.samples_per_channel);
        if settings.rate_hz != preset.rate_hz
            || settings.samples_per_channel != preset.samples_per_channel
        {
            return Err(Failure::unsupported());
        }
        Ok(settings)
    }

    pub fn simulator_settings(&self) -> Settings {
        self.settings(1_000_000, 16_384)
    }

    pub fn settings(&self, rate: u32, samples: usize) -> Settings {
        Settings {
            rate_hz: self.rate.unwrap_or(rate),
            samples_per_channel: self.samples.unwrap_or(samples),
        }
    }

    pub fn selected(&self, channels: &[u8]) -> Result<u8, Failure> {
        self.channel
            .or_else(|| channels.first().copied())
            .filter(|id| channels.contains(id))
            .ok_or_else(Failure::unsupported)
    }
}

fn simulated(request: &Request) -> Result<Output, Failure> {
    let capabilities = Simulator::profile();
    if request.command == Command::Identify {
        return Ok(Output::Identity(Identity {
            model: Some("Simulator".into()),
            channels: capabilities.channels.to_vec(),
            advertised_hz: Some(capabilities.rates_hz.to_vec()),
            capture_rates_hz: capabilities.rates_hz.to_vec(),
            min_samples: 1,
            max_samples: capabilities.max_samples_per_channel,
        }));
    }
    let settings = request.simulator_settings();
    capabilities.validate(settings)?;
    let channel = request.selected(capabilities.channels)?;
    if request.command == Command::Settings {
        return Ok(Output::Preview(CaptureSettings {
            channels: capabilities.channels.to_vec(),
            rate_hz: settings.rate_hz,
            samples_per_channel: settings.samples_per_channel,
        }));
    }
    let frame = acquire(&mut Simulator::new(session_id()?), settings)?;
    if request.command == Command::Measure {
        measure(frame, channel, None)
    } else {
        Ok(Output::live(frame))
    }
}

pub fn acquire(source: &mut impl Source, settings: Settings) -> Result<Frame, Failure> {
    source.start(settings)?;
    match (source.pull(), source.stop()) {
        (Ok(frame), Ok(())) => Ok(frame),
        (Err(primary), Err(cleanup)) => Err(Failure::from(primary).with_cleanup(cleanup.into())),
        (Err(err), _) | (_, Err(err)) => Err(err.into()),
    }
}

pub fn measure(frame: Frame, channel: u8, position: Option<Selection>) -> Result<Output, Failure> {
    #[cfg(isds_offline_fixture)]
    std::fs::write("measured", []).map_err(|_| Failure::usage())?;
    let meta = frame.metadata();
    let count = meta.applied.unwrap_or(meta.requested).samples_per_channel;
    let measurement = isds_analysis::measure(&frame, channel, 0..count, Clipping::Unknown)
        .map_err(|err| {
            Failure::new(
                "measurement_failed",
                format!("cannot measure selected interval: {err:?}"),
            )
        })?;
    Ok(Output::Measured(frame, measurement, position))
}
