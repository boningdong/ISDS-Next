mod arguments;
mod failure;
mod interrupt;
mod json;
mod live;
mod mcp;
mod operation;
#[cfg(isds_qualification)]
mod qualification;
mod record;
mod repeat;
mod replay;
mod scope;
mod text;

use arguments::{Backend, Context};
use failure::Failure;
#[cfg(test)]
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
        |request, source| operation::execute(&request, source, identify, capture),
        |_, _| panic!("unexpected recording"),
        |_, _| panic!("unexpected session"),
    )
}

fn dispatch(
    args: &[String],
    operation: impl FnOnce(arguments::Request, Option<Backend>) -> Result<Output, Failure>,
    record: impl FnOnce(arguments::Request, Backend) -> Result<Output, Failure>,
    starter: impl FnOnce(
        isds_session::Source,
        isds_acquisition::Settings,
    ) -> Result<scope::Session, Failure>,
) -> Response {
    let context = Context::inspect(args);
    let result = context
        .parse(args)
        .and_then(|request| match (request.command, context.source) {
            (arguments::Command::Scope, Some(source)) => {
                scope::execute(source, request.input, starter)
            }
            (arguments::Command::Record, Some(source)) => record(request, source),
            (arguments::Command::Mcp, Some(source)) => mcp::execute(request, source),
            _ => operation(request, context.source),
        })
        .and_then(|output| match output {
            Output::Raw(raw) if context.json => {
                let frame = operation::convert(raw, operation::session_id()?)?;
                #[cfg(isds_qualification)]
                qualification::require(qualification::run().original(&frame))?;
                Ok(Output::live(frame))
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
    #[cfg(isds_qualification)]
    if qualification::start(&args).is_none() {
        return ExitCode::FAILURE;
    }
    let response = dispatch(&args, live::execute, record::execute, |source, settings| {
        Ok(isds_session::start_shared_for_channels(
            source,
            settings,
            isds_session::Role::Operator,
            scope::CHANNELS,
        )?)
    });
    #[cfg(isds_qualification)]
    let response = {
        let mut response = response;
        if !qualification::run().ending(response.result.is_ok()) {
            qualification::run().log_denial();
            if response.result.is_ok() {
                response.result = Err(Failure::new("source_failed", "qualification incomplete"));
            }
        }
        response
    };
    #[cfg(isds_qualification)]
    let ready = response.result.is_ok();
    let status = report(response, std::io::stdout().lock(), std::io::stderr());
    #[cfg(isds_qualification)]
    if ready && (status != ExitCode::SUCCESS || !qualification::run().reported()) {
        qualification::run().output_failed();
        return if status == ExitCode::SUCCESS {
            ExitCode::FAILURE
        } else {
            status
        };
    }
    status
}

#[cfg(test)]
mod tests;
