mod arguments;
mod failure;
mod interrupt;
mod json;
mod operation;
mod record;
mod replay;
mod scope;
mod text;

use arguments::{Backend, Context};
use failure::Failure;
use isds_device::{Capabilities, CaptureSettings, Error, RawCapture};
use operation::Output;
use std::io::{self, Write};
use std::process::ExitCode;

struct Response {
    context: Context,
    result: Result<Output, Failure>,
}

#[cfg(test)]
fn run(
    args: &[String],
    identify: impl FnOnce() -> Result<Capabilities, Error>,
    capture: impl FnOnce(CaptureSettings) -> Result<RawCapture, Error>,
) -> Response {
    dispatch(
        args,
        identify,
        capture,
        |_, _| panic!("unexpected recording"),
        || panic!("unexpected device owner"),
    )
}

fn dispatch(
    args: &[String],
    identify: impl FnOnce() -> Result<Capabilities, Error>,
    capture: impl FnOnce(CaptureSettings) -> Result<RawCapture, Error>,
    record: impl FnOnce(arguments::Request, Backend) -> Result<Output, Failure>,
    owner: impl FnOnce() -> Result<scope::Capture, Error>,
) -> Response {
    let context = Context::inspect(args);
    let result = context
        .parse(args)
        .and_then(|request| match (request.command, context.source) {
            (arguments::Command::Scope, Some(source)) => {
                scope::execute(source, request.input, owner)
            }
            (arguments::Command::Record, Some(source)) => record(request, source),
            _ => operation::execute(request, context.source, identify, capture),
        })
        .and_then(|output| match output {
            Output::Raw(raw) if context.json => {
                operation::convert(raw, operation::session_id()?).map(Output::live)
            }
            other => Ok(other),
        });
    Response { context, result }
}

fn report(
    Response { context, result }: Response,
    stdout: impl Write,
    mut stderr: impl Write,
) -> ExitCode {
    let status = result.as_ref().err().map_or(0, Failure::status);
    let mut out = io::BufWriter::new(stdout);
    let written = if context.json {
        json::write(&mut out, context, &result)
    } else {
        match result {
            Ok(output) => text::write(
                output,
                &mut out,
                matches!(context.source, Some(Backend::Simulated)),
            ),
            Err(error) => {
                let _ = writeln!(stderr, "isds: {}", error.message);
                return ExitCode::from(status);
            }
        }
    };
    if let Err(error) = written.and_then(|_| out.flush()) {
        let _ = writeln!(stderr, "isds: output_failed: incomplete output: {error}");
        return ExitCode::from(4);
    }
    ExitCode::from(status)
}

fn main() -> ExitCode {
    let args = std::env::args_os()
        .skip(1)
        // An empty token fails parsing. Never redirect a non-UTF-8 path via replacement characters.
        .map(|arg| arg.into_string().unwrap_or_default())
        .collect::<Vec<_>>();
    report(
        dispatch(
            &args,
            isds_device::identify,
            isds_device::capture,
            record::execute,
            || {
                let mut owner = isds_device::CaptureOwner::acquire()?;
                Ok(Box::new(move |settings| owner.capture(settings)))
            },
        ),
        std::io::stdout().lock(),
        std::io::stderr(),
    )
}

#[cfg(test)]
mod tests;
