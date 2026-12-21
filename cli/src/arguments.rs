use crate::failure::Failure;
use serde::Serialize;

pub const HELP: &str = "\
Usage: isds COMMAND [--simulate] [--json] [OPTIONS]
  identify  Identify the source and list advertised rates (JSON includes capture limits)
  settings  Preview a supported request without opening or changing a device
  capture   Acquire all channels once (device: raw ADC codes; simulator: volts)
  measure   Acquire once and measure one channel (--channel ID, default first)
  record    Save all frames to a new file: --output PATH [--frames N]
            Positive u64 frame limit or Ctrl-C to finish; without a limit disk can fill.
  -h, --help  Show this help
For settings, capture, measure and record: --rate HZ (default 1000000 Sa/s)
  and --samples COUNT (default 16384 per channel), for this invocation only.
Device is the default; close other scope apps before physical use.
Device timing and scaling are unverified. Use --simulate for offline operation.
--json writes one v1 result or error. See README for fields and exit codes.";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Help,
    Identify,
    Settings,
    Capture,
    Measure,
    Record,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Device,
    Simulated,
}

#[derive(Clone, Copy, Serialize)]
pub struct Context {
    pub command: Option<Command>,
    pub source: Option<Backend>,
    #[serde(skip)]
    pub json: bool,
}

pub struct Request {
    pub command: Command,
    pub rate: Option<u32>,
    pub samples: Option<usize>,
    pub channel: Option<u8>,
    pub output: Option<String>,
    pub frames: Option<u64>,
}

impl Context {
    // Determine output mode before validation, including on malformed requests.
    pub fn inspect(args: &[String]) -> Self {
        let command = match args.first().map(String::as_str) {
            Some("-h" | "--help") => Some(Command::Help),
            Some("identify") => Some(Command::Identify),
            Some("settings") => Some(Command::Settings),
            Some("capture") => Some(Command::Capture),
            Some("measure") => Some(Command::Measure),
            Some("record") => Some(Command::Record),
            _ => None,
        };
        let source = match command {
            Some(Command::Help) | None => None,
            _ if args.iter().any(|s| s == "--simulate") => Some(Backend::Simulated),
            _ => Some(Backend::Device),
        };
        Self {
            command,
            source,
            json: args.iter().any(|s| s == "--json"),
        }
    }

    pub fn parse(self, args: &[String]) -> Result<Request, Failure> {
        let command = self.command.ok_or_else(Failure::usage)?;
        let mut request = Request {
            command,
            rate: None,
            samples: None,
            channel: None,
            output: None,
            frames: None,
        };
        let configurable = matches!(
            command,
            Command::Settings | Command::Capture | Command::Measure | Command::Record
        );
        let mut json = false;
        let mut simulated = false;
        let mut tokens = args.iter().skip(1);
        while let Some(flag) = tokens.next() {
            match flag.as_str() {
                "--json" if !json => json = true,
                "--simulate" if !simulated && command != Command::Help => simulated = true,
                "--rate" if configurable => number(&mut request.rate, tokens.next())?,
                "--samples" if configurable => number(&mut request.samples, tokens.next())?,
                "--frames" if command == Command::Record => {
                    number(&mut request.frames, tokens.next())?
                }
                "--output" if command == Command::Record && request.output.is_none() => {
                    let path = tokens
                        .next()
                        .filter(|p| !p.is_empty() && !p.starts_with('-'))
                        .ok_or_else(Failure::usage)?;
                    request.output = Some(path.clone());
                }
                "--channel" if command == Command::Measure => {
                    number(&mut request.channel, tokens.next())?
                }
                _ => return Err(Failure::usage()),
            }
        }
        if command == Command::Record && request.output.is_none() {
            return Err(Failure::usage());
        }
        if request.frames == Some(0) {
            return Err(Failure::unsupported());
        }
        Ok(request)
    }
}

fn number<T: std::str::FromStr>(
    field: &mut Option<T>,
    token: Option<&String>,
) -> Result<(), Failure> {
    let value = token.ok_or_else(Failure::usage)?;
    if field.is_some() || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(Failure::usage());
    }
    *field = Some(value.parse().map_err(|_| Failure::usage())?);
    Ok(())
}
