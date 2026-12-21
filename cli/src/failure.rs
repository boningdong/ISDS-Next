use isds_acquisition::SourceError;
use isds_device::Error;
use serde::Serialize;

#[derive(Debug, Serialize)]
pub struct Failure {
    pub code: &'static str,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    phases: Vec<&'static str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    cleanup: Vec<Failure>,
}

impl Failure {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            phases: vec![],
            cleanup: vec![],
        }
    }

    pub fn usage() -> Self {
        Self::new(
            "invalid_arguments",
            "invalid command or options; see isds --help",
        )
    }

    pub fn unsupported() -> Self {
        Self::new(
            "unsupported_settings",
            "check channel, rate and sample count with identify --json",
        )
    }

    pub fn status(&self) -> u8 {
        match self.code {
            "invalid_arguments" => 2,
            "unsupported_settings" => 3,
            _ => 1,
        }
    }

    pub fn with_cleanup(mut self, other: Self) -> Self {
        self.message
            .push_str(&format!("; cleanup: {}", other.message));
        self.cleanup.push(other);
        self
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let code = match error {
            Error::Phase(phase, cause) => {
                let mut failure = Self::from(*cause);
                failure.message = format!("{phase}: {}", failure.message);
                failure.phases.insert(0, phase);
                return failure;
            }
            Error::Cleanup(primary, cleanup) => {
                return Self::from(*primary).with_cleanup(Self::from(*cleanup));
            }
            Error::Ownership => "ownership_failed",
            Error::Busy => "device_busy",
            Error::Missing => "device_missing",
            Error::WrongMode => "wrong_mode",
            Error::Multiple => "multiple_devices",
            Error::Usb => "usb_failed",
            Error::Timeout => "timeout",
            Error::ShortTransfer => "short_transfer",
            Error::Echo => "invalid_echo",
            Error::Revision => "unsupported_revision",
            Error::Layout => "invalid_layout",
            Error::Channels | Error::Rate | Error::UnsupportedCapture => "unsupported_settings",
            Error::GainLayout => "unsupported_gain",
            Error::Ack => "invalid_ack",
            Error::Interrupted => "interrupted",
            Error::Disconnected => "disconnected",
        };
        Self::new(code, error.to_string())
    }
}

impl From<SourceError> for Failure {
    fn from(error: SourceError) -> Self {
        match error {
            SourceError::UnsupportedRate | SourceError::InvalidCount => Self::unsupported(),
            SourceError::Disconnected => {
                Self::new("disconnected", "source disconnected; reopen it")
            }
            SourceError::Timeout => Self::new("timeout", "source timed out; check its state"),
            SourceError::ShortTransfer { .. } => {
                Self::new("short_transfer", "incomplete source data; check the source")
            }
            SourceError::InvalidFrame(_) => {
                Self::new("invalid_frame", "source produced an invalid frame")
            }
            _ => Self::new("source_failed", format!("start a fresh source: {error:?}")),
        }
    }
}
