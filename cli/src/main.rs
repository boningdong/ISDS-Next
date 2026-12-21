use isds_device::{Capabilities, CaptureSettings, Error, RawCapture};
use std::io::{self, Write};
use std::process::ExitCode;

const HELP: &str = "Usage: isds identify\n  Identify the connected scope and list advertised capabilities.\n       isds capture\n  Print one raw capture as indexed ADC codes.";

enum Output {
    Text(String),
    Frame(RawCapture),
}

fn run(
    args: &[String],
    identify: impl FnOnce() -> Result<Capabilities, Error>,
    capture: impl FnOnce(CaptureSettings) -> Result<RawCapture, Error>,
) -> Result<Output, String> {
    match args {
        [command] if command == "identify" => {
            let scope = identify().map_err(|err| err.to_string())?;
            let channels = (1..=scope.channels)
                .map(|n| format!("CH{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let rates = scope
                .advertised_hz
                .iter()
                .map(|hz| hz.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            Ok(Output::Text(format!(
                "Model: {}\nChannels: {channels}\nAdvertised sample rates (Sa/s): {rates}",
                scope.model
            )))
        }
        [command] if command == "capture" => capture(CaptureSettings::default())
            .map(Output::Frame)
            .map_err(|err| err.to_string()),
        [flag] if flag == "--help" || flag == "-h" => Ok(Output::Text(HELP.into())),
        _ => Err(HELP.into()),
    }
}

fn write_frame(frame: RawCapture, out: impl Write) -> io::Result<()> {
    let mut out = io::BufWriter::new(out);
    let settings = frame.settings;
    if settings.channels.is_empty()
        || settings
            .samples_per_channel
            .checked_mul(settings.channels.len())
            != Some(frame.adc_codes.len())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid raw frame length",
        ));
    }
    writeln!(
        out,
        "# requested_rate_sa_s={} samples_per_channel={} host_elapsed_us={} continuity=unknown requested_gain={} gain=unverified requested_coupling={} coupling=unverified",
        settings.rate_hz,
        settings.samples_per_channel,
        frame.elapsed.as_micros(),
        frame.unverified_inputs.requested_gain,
        frame.unverified_inputs.requested_coupling
    )?;
    write!(out, "index")?;
    for channel in &settings.channels {
        write!(out, ",CH{channel}_adc")?;
    }
    writeln!(out)?;
    for (i, row) in frame.adc_codes.chunks(settings.channels.len()).enumerate() {
        write!(out, "{i}")?;
        for code in row {
            write!(out, ",{code}")?;
        }
        writeln!(out)?;
    }
    out.flush()
}

fn report(
    result: Result<Output, String>,
    mut stdout: impl std::io::Write,
    mut stderr: impl std::io::Write,
) -> ExitCode {
    let written = match result {
        Ok(Output::Text(text)) => writeln!(stdout, "{text}"),
        Ok(Output::Frame(frame)) => write_frame(frame, stdout),
        Err(message) => {
            let _ = writeln!(stderr, "isds: {message}");
            return ExitCode::FAILURE;
        }
    };
    if let Err(error) = written {
        let _ = writeln!(stderr, "isds: incomplete output: {error}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    report(
        run(&args, isds_device::identify, isds_device::capture),
        std::io::stdout().lock(),
        std::io::stderr(),
    )
}

#[cfg(test)]
mod tests;
