use crate::arguments::Request;
use crate::failure::Failure;
use crate::operation::{Output, measure};
use std::{fs, num::NonZeroU64, path::Path};

#[derive(Clone, Copy)]
pub struct Position {
    pub ordinal: NonZeroU64,
    pub total: u64,
}

pub fn open(path: &Path) -> Result<fs::File, Failure> {
    isds_recording::validate_filename(path)?;
    // Check before opening so a named pipe cannot block waiting for a writer.
    if !fs::metadata(path).map_err(read_error)?.is_file() {
        return Err(Failure::new(
            "recording_io",
            "select a regular recording file",
        ));
    }
    fs::File::open(path).map_err(read_error)
}

pub fn execute(request: &Request) -> Result<Output, Failure> {
    let path = Path::new(request.input.as_deref().ok_or_else(Failure::usage)?);
    let ordinal = NonZeroU64::new(request.frame.unwrap_or(1))
        .ok_or_else(|| Failure::new("unsupported_settings", "frame positions start at 1"))?;
    let input = open(path)?;
    let selected = isds_recording::select(input, ordinal)?;
    let position = crate::operation::Selection::Replay(Position {
        ordinal,
        total: selected.total,
    });
    let frame = selected.frame.ok_or_else(|| {
        Failure::new(
            "unsupported_settings",
            format!("select a frame from 1 through {}", selected.total),
        )
    })?;
    if !request.measure {
        return Ok(Output::Capture(frame, Some(position)));
    }
    let channel = frame
        .channels()
        .iter()
        .find(|ch| request.channel.is_none_or(|id| id == ch.id))
        .ok_or_else(|| {
            Failure::new(
                "unsupported_settings",
                "choose a channel ID present in this frame",
            )
        })?
        .id;
    measure(frame, channel, Some(position))
}

fn read_error(error: std::io::Error) -> Failure {
    isds_recording::Error::Io(error).into()
}
