use crate::failure::Failure;
use isds_acquisition::{CaptureId, Origin};
use serde::Serialize;

pub const HELP: &str = "\
Usage: isds COMMAND [--simulate] [--json] [OPTIONS]
  identify  Identify the source and list advertised rates (JSON includes capture limits)
  settings  Preview a supported request without opening or changing a device
  inspect   Show an existing session, controller, settings and retained IDs
  configure Change an existing session: --rate HZ and/or --samples COUNT
  mcp       Local MCP stdio server: isds mcp (--simulate | --device)
            Starts or joins immediately. --device opens hardware; testing suspended.
            No --json. Close stdin to disconnect or end the hosted session.
  capture   Read all channels (latest shared frame or a new standalone capture)
  repeat    Standalone only: isds repeat --device --frames N (1–100, CSV only)
            Opens hardware once. Ctrl-C cancels after the current frame.
  measure   Measure one channel (--channel ID, default first) from the same sources
            For capture or measure: --capture-id ORIGIN:SESSION:NUMBER instead of
            sampling flags. Use simulated with --simulate, otherwise device.
            Exact reads require the original running session.
  scope     Interactive terminal: isds scope (--simulate | --input PATH | --device)
            Live scopes host or join. Ctrl-G reclaims control; owners confirm exit.
            --device can open hardware. Shutdown can time out; physical tests suspended.
            Offline playback starts paused. ? for keys, q to quit.
  record    Save all frames to a new file: --output PATH [--frames N]
            Host a session or attach at the next frame. Supplied flags must
            match throughout; missing frames abort the recording.
            Positive u64 frame limit or Ctrl-C to finish; without a limit disk can fill.
  replay    Offline: --input PATH [--frame N] [--measure [--channel ID]]
            Frame positions start at 1 (default); measure defaults to the first channel.
            No --simulate or live settings. The entire recording is checked first.
  -h, --help  Show this help
For settings, capture, measure and record: --rate HZ (default 1000000 Sa/s)
  and --samples COUNT (default 16384 per channel). Attached reads check supplied
  fields against the frame without changing settings.
Except scope, mcp and repeat, live commands default to the device; close other scope apps before physical use.
Device timing and scaling are unverified. Use --simulate for simulated input.
--json writes one v1 result or error. See README for fields and exit codes.";

#[derive(Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Command {
    Help,
    Identify,
    Inspect,
    Configure,
    Settings,
    Capture,
    Repeat,
    Measure,
    Record,
    Replay,
    Scope,
    Mcp,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Backend {
    Device,
    Simulated,
    Replay,
}

#[derive(Clone, Copy, Serialize)]
pub struct Context {
    pub command: Option<Command>,
    pub source: Option<Backend>,
    #[serde(skip)]
    pub json: bool,
}

pub struct Request {
    pub capture_id: Option<CaptureId>,
    pub command: Command,
    pub rate: Option<u32>,
    pub samples: Option<usize>,
    pub channel: Option<u8>,
    pub output: Option<String>,
    pub frames: Option<u64>,
    pub input: Option<String>,
    pub frame: Option<u64>,
    pub measure: bool,
}

impl Context {
    // Determine output mode before validation, including on malformed requests.
    pub fn inspect(args: &[String]) -> Self {
        let command = match args.first().map(String::as_str) {
            Some("-h" | "--help") => Some(Command::Help),
            Some("identify") => Some(Command::Identify),
            Some("inspect") => Some(Command::Inspect),
            Some("configure") => Some(Command::Configure),
            Some("settings") => Some(Command::Settings),
            Some("capture") => Some(Command::Capture),
            Some("repeat") => Some(Command::Repeat),
            Some("measure") => Some(Command::Measure),
            Some("record") => Some(Command::Record),
            Some("replay") => Some(Command::Replay),
            Some("scope") => Some(Command::Scope),
            Some("mcp") => Some(Command::Mcp),
            _ => None,
        };
        let source = match command {
            Some(Command::Help) | None => None,
            Some(Command::Replay) => Some(Backend::Replay),
            Some(Command::Scope) if args.get(1).is_some_and(|a| a == "--input") => {
                Some(Backend::Replay)
            }
            _ if args.iter().any(|s| s == "--simulate") => Some(Backend::Simulated),
            Some(Command::Scope | Command::Mcp) if args.get(1).is_some_and(|a| a == "--device") => {
                Some(Backend::Device)
            }
            Some(Command::Scope | Command::Mcp) => None,
            _ => Some(Backend::Device),
        };
        Self {
            command,
            source,
            json: !matches!(command, Some(Command::Mcp | Command::Repeat))
                && args.iter().any(|s| s == "--json"),
        }
    }

    pub fn parse(self, args: &[String]) -> Result<Request, Failure> {
        let command = self.command.ok_or_else(Failure::usage)?;
        if command == Command::Mcp
            && !matches!(args, [_, flag] if flag == "--simulate" || flag == "--device")
        {
            return Err(Failure::new(
                "invalid_arguments",
                "choose exactly one MCP source and no other flags; use mcp --simulate for offline work",
            ));
        }
        if command == Command::Scope
            && !matches!(args, [_, flag] if flag == "--simulate" || flag == "--device")
            && !matches!(args, [_, flag, _] if flag == "--input")
        {
            return Err(Failure::new(
                "invalid_arguments",
                "choose exactly one scope source; use --simulate or --input PATH for offline work",
            ));
        }
        let mut request = Request {
            capture_id: None,
            command,
            rate: None,
            samples: None,
            channel: None,
            output: None,
            frames: None,
            input: None,
            frame: None,
            measure: false,
        };
        if command == Command::Repeat {
            let [_, device, frames, count] = args else {
                return Err(Failure::usage());
            };
            number(&mut request.frames, Some(count))?;
            if device != "--device"
                || frames != "--frames"
                || !matches!(request.frames, Some(1..=isds_device::MAX_FRAMES))
            {
                return Err(Failure::usage());
            }
            return Ok(request);
        }
        let configurable = matches!(
            command,
            Command::Settings
                | Command::Capture
                | Command::Measure
                | Command::Record
                | Command::Configure
        );
        let mut json = false;
        let mut simulated = false;
        let mut tokens = args.iter().skip(1);
        while let Some(flag) = tokens.next() {
            match flag.as_str() {
                "--json" if !json => json = true,
                "--device" if matches!(command, Command::Scope | Command::Mcp) => {}
                "--simulate"
                    if !simulated && !matches!(command, Command::Help | Command::Replay) =>
                {
                    simulated = true
                }
                "--rate" if configurable => number(&mut request.rate, tokens.next())?,
                "--capture-id"
                    if matches!(command, Command::Capture | Command::Measure)
                        && request.capture_id.is_none() =>
                {
                    request.capture_id = Some(parse_id(
                        tokens.next().ok_or_else(Failure::usage)?,
                        self.source,
                    )?);
                }
                "--samples" if configurable => number(&mut request.samples, tokens.next())?,
                "--frames" if command == Command::Record => {
                    number(&mut request.frames, tokens.next())?
                }
                "--output" if command == Command::Record && request.output.is_none() => {
                    request.output = Some(path(tokens.next())?);
                }
                "--input"
                    if matches!(command, Command::Replay | Command::Scope)
                        && request.input.is_none() =>
                {
                    request.input = Some(path(tokens.next())?);
                }
                "--frame" if command == Command::Replay => {
                    number(&mut request.frame, tokens.next())?
                }
                "--measure" if command == Command::Replay && !request.measure => {
                    request.measure = true
                }
                "--channel" if matches!(command, Command::Measure | Command::Replay) => {
                    number(&mut request.channel, tokens.next())?
                }
                _ => return Err(Failure::usage()),
            }
        }
        let sampling = request.rate.is_some() || request.samples.is_some();
        if (command == Command::Configure && !sampling)
            || (request.capture_id.is_some() && sampling)
            || (command == Command::Record && request.output.is_none())
        {
            return Err(Failure::usage());
        }
        if command == Command::Replay
            && (request.input.is_none() || request.channel.is_some() && !request.measure)
        {
            return Err(Failure::usage());
        }
        if request.frames == Some(0) {
            return Err(Failure::unsupported());
        }
        Ok(request)
    }
}

fn parse_id(value: &str, backend: Option<Backend>) -> Result<CaptureId, Failure> {
    let mut parts = value.split(':');
    let origin = match (parts.next(), backend) {
        (Some("simulated"), Some(Backend::Simulated)) => Origin::Simulated,
        (Some("device"), Some(Backend::Device)) => Origin::Device,
        _ => return Err(Failure::usage()),
    };
    let mut decimal = || {
        parts
            .next()
            .filter(|s| s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(Failure::usage)
    };
    let session = decimal()?;
    let number = decimal()?;
    if number == 0 || parts.next().is_some() {
        return Err(Failure::usage());
    }
    Ok(CaptureId {
        origin,
        session,
        number,
    })
}

fn path(token: Option<&String>) -> Result<String, Failure> {
    token
        .filter(|p| !p.is_empty() && !p.starts_with('-'))
        .cloned()
        .ok_or_else(Failure::usage)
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
