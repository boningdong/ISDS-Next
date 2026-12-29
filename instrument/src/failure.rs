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
    pub const UNSUPPORTED_SETTINGS: &'static str = "unsupported_settings";

    pub fn stage(mut self, stage: &'static str) -> Self {
        self.phases.insert(0, stage);
        self.message = format!("{stage}: {}", self.message);
        self
    }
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
            Self::UNSUPPORTED_SETTINGS,
            "check channel, rate and sample count against the current source's capabilities; frame limit must be positive",
        )
    }

    pub fn status(&self) -> u8 {
        match self.code {
            "invalid_arguments" => 2,
            Self::UNSUPPORTED_SETTINGS => 3,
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

impl From<isds_recording::Error> for Failure {
    fn from(error: isds_recording::Error) -> Self {
        use isds_recording::Error;
        match error {
            Error::Io(e) => Self::new(
                "recording_io",
                format!("check recording path, permissions and available storage: {e}"),
            ),
            Error::Limit => Self::new("recording_limit", "frame exceeds recording limits"),
            Error::UnsupportedVersion(version) => Self::new(
                "recording_unsupported_version",
                format!(
                    "cannot read version {version}; expected version {}",
                    isds_recording::VERSION
                ),
            ),
            Error::Incomplete => Self::new(
                "recording_incomplete",
                "unexpected end of recording; choose a complete file",
            ),
            Error::Invalid | Error::Failed => Self::new(
                "recording_invalid",
                "invalid recording data or sequence; check the recording",
            ),
        }
    }
}

impl From<isds_recording::FileError> for Failure {
    fn from(error: isds_recording::FileError) -> Self {
        use isds_recording::FileError;
        match error {
            FileError::InvalidPath(reason) => Self::new("invalid_arguments", reason),
            FileError::Exists => Self::new("recording_exists", "choose a new recording path"),
            FileError::Write(e) => e.into(),
            FileError::Cleanup {
                primary,
                staging,
                committed,
                error,
            } => {
                let mut message = format!("could not remove {staging:?}: {error}");
                if let Some(path) = committed {
                    message.push_str(&format!("; recording already committed to {path:?}"));
                }
                let cleanup = Self::new("recording_io", message);
                match primary {
                    Some(e) => Self::from(*e).with_cleanup(cleanup),
                    None => cleanup,
                }
            }
        }
    }
}

impl From<Error> for Failure {
    fn from(error: Error) -> Self {
        let code = match error {
            Error::Phase(phase, cause) => return Self::from(*cause).stage(phase),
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
            Error::Channels | Error::Rate | Error::UnsupportedCapture => Self::UNSUPPORTED_SETTINGS,
            Error::GainLayout => "unsupported_gain",
            Error::Ack => "invalid_ack",
            Error::Interrupted => "interrupted",
            Error::Disconnected => "disconnected",
        };
        Self::new(code, error.to_string())
    }
}

impl From<isds_session::Error> for Failure {
    fn from(error: isds_session::Error) -> Self {
        use isds_session::Error::*;
        let code = match error {
            Busy => "session_busy",
            Unavailable => "session_unavailable",
            UnsafePath => "session_unsafe_path",
            Conflict => "session_conflict",
            Access => "session_access",
            Malformed => "session_malformed",
            Incompatible => "session_incompatible",
            Timeout => "session_timeout",
            Lost => "session_lost",
            Ending => "session_ending",
            UnsupportedSettings => return Self::unsupported(),
            Io => "session_io",
        };
        Self::new(
            code,
            format!(
                "{code}: check local session and runtime directory; inspect before retrying a change"
            ),
        )
    }
}

impl From<isds_session::SharedError> for Failure {
    fn from(error: isds_session::SharedError) -> Self {
        use isds_session::{Rejection::*, SharedError};
        let reason = match error {
            SharedError::Transport(e) => return e.into(),
            SharedError::Rejected(reason) => reason,
        };
        let code = match reason {
            Unavailable => "capture_unavailable",
            Expired => "capture_expired",
            Foreign => "capture_foreign",
            Denied => "control_denied",
            StaleControl => "stale_control",
            StaleRevision => "stale_revision",
            Pending => "settings_pending",
            UnsupportedSettings => return Self::unsupported(),
            Failed => "session_failed",
            Exhausted => "session_exhausted",
        };
        Self::new(
            code,
            format!("{code}: inspect the session for control, settings and retained IDs"),
        )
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
