use crate::arguments::{Backend, Command, Request};
use crate::failure::Failure;
use crate::operation::{self, Identity, Output, Selection};
use isds_acquisition::Settings;
use isds_session::{Role, SharedClient, Source, attach_shared, short_operation};

impl Backend {
    pub fn live(self) -> Result<Source, Failure> {
        match self {
            Self::Simulated => Ok(Source::Simulator),
            Self::Device => Ok(Source::Device),
            Self::Replay => Err(Failure::usage()),
        }
    }
}

impl Request {
    pub fn check_settings(&self, actual: Settings) -> Result<(), Failure> {
        if self.settings(actual.rate_hz, actual.samples_per_channel) != actual {
            return Err(Failure::new(
                "settings_conflict",
                "sampling flags differ from shared settings; inspect the session or omit the flags",
            ));
        }
        Ok(())
    }
}

pub fn execute(request: Request, backend: Option<Backend>) -> Result<Output, Failure> {
    if request.command == Command::Repeat {
        return crate::repeat::execute(request, |mut access, count, stop| {
            access.repeat(count, stop)
        });
    }
    if matches!(
        request.command,
        Command::Help | Command::Settings | Command::Replay
    ) {
        return operation::execute(
            &request,
            backend,
            || Err(isds_device::Error::Ownership),
            |_| Err(isds_device::Error::Ownership),
        );
    }
    let source = backend.ok_or_else(Failure::usage)?.live()?;
    if request.command == Command::Configure {
        let mut client = attach_shared(source, Role::Operator)?;
        let basis = client.inspect()?;
        let settings = request.settings(basis.rate_hz, basis.samples_per_channel);
        let accepted = client.configure(&basis, settings)?;
        return Ok(Output::Session(accepted, client.identity()));
    }
    if request.command == Command::Inspect || request.capture_id.is_some() {
        return read(&request, attach_shared(source, Role::Observer)?);
    }
    short_operation(
        source,
        |access| {
            // Either callback can borrow the same guard, but only one can be called.
            let access = std::cell::RefCell::new(access);
            operation::execute(
                &request,
                backend,
                || {
                    let identify = || {
                        access
                            .borrow_mut()
                            .as_mut()
                            .ok_or(isds_device::Error::Ownership)?
                            .identify()
                    };
                    #[cfg(isds_qualification)]
                    return crate::qualification::run().direct(identify, |_| None);
                    #[cfg(not(isds_qualification))]
                    identify()
                },
                |settings| {
                    let capture = || {
                        access
                            .borrow_mut()
                            .as_mut()
                            .ok_or(isds_device::Error::Ownership)?
                            .capture(settings)
                    };
                    #[cfg(isds_qualification)]
                    return crate::qualification::run().direct(capture, |raw| Some(raw));
                    #[cfg(not(isds_qualification))]
                    capture()
                },
            )
        },
        |client| read(&request, client),
    )?
}

fn read(request: &Request, mut client: SharedClient) -> Result<Output, Failure> {
    let id = client.identity();
    if request.command == Command::Inspect {
        return Ok(Output::Session(client.inspect()?, id));
    }
    if request.command == Command::Identify {
        let caps = client.inspect()?.capabilities;
        let simulated = id.source == Source::Simulator;
        return Ok(Output::Identity(Identity {
            model: simulated.then(|| "Simulator".into()),
            channels: caps.channels,
            advertised_hz: simulated.then(|| caps.rates_hz.clone()),
            capture_rates_hz: caps.rates_hz,
            min_samples: caps.min_samples,
            max_samples: caps.max_samples,
        }));
    }
    let capture = match request.capture_id {
        Some(target) => client.exact(target)?,
        None => client.latest()?,
    };
    request.check_settings(capture.frame.metadata().requested)?;
    shared_frame(capture, request.command, request.channel)
}

pub fn shared_frame(
    capture: isds_session::Capture,
    command: Command,
    selected: Option<u8>,
) -> Result<Output, Failure> {
    let isds_session::Capture { frame, revision } = capture;
    let selection = Some(Selection::Shared { revision });
    if command == Command::Measure {
        let channel = frame
            .channels()
            .iter()
            .find(|ch| selected.is_none_or(|id| id == ch.id))
            .ok_or_else(Failure::unsupported)?
            .id;
        operation::measure(frame, channel, selection)
    } else {
        Ok(Output::Capture(frame, selection))
    }
}
