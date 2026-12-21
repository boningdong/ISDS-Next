use isds_device::{Capabilities, Error};
use std::process::ExitCode;

const HELP: &str =
    "Usage: isds identify\n  Identify the connected scope and list advertised capabilities.";

fn run(
    args: &[String],
    identify: impl FnOnce() -> Result<Capabilities, Error>,
) -> Result<String, String> {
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
            Ok(format!(
                "Model: {}\nChannels: {channels}\nAdvertised sample rates (Sa/s): {rates}",
                scope.model
            ))
        }
        [flag] if flag == "--help" || flag == "-h" => Ok(HELP.into()),
        _ => Err(HELP.into()),
    }
}

fn report(
    result: Result<String, String>,
    mut stdout: impl std::io::Write,
    mut stderr: impl std::io::Write,
) -> ExitCode {
    match result {
        Ok(text) => {
            if writeln!(stdout, "{text}").is_ok() {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            }
        }
        Err(message) => {
            let _ = writeln!(stderr, "isds: {message}");
            ExitCode::FAILURE
        }
    }
}

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        .map(|arg| arg.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    report(
        run(&args, isds_device::identify),
        std::io::stdout(),
        std::io::stderr(),
    )
}

#[cfg(test)]
mod tests;
