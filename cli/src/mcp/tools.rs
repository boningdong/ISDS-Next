use super::{Failure, SharedClient};
use crate::{Output, arguments::Command, json::payload, live};
use isds_acquisition::{CaptureId, Origin, Settings};
use isds_session::{Rejection, SharedError};
use serde_json::{Value, json};

struct Tool {
    name: &'static str,
    description: &'static str,
    fields: &'static [&'static str],
}

const TOOLS: &[Tool] = &[
    Tool {
        name: "status",
        description: "Read session, peer, controller, accepted settings, revisions, fault and latest capture_id.",
        fields: &[],
    },
    Tool {
        name: "capabilities",
        description: "Read available channel IDs, rates in Hz and sample limits per channel.",
        fields: &[],
    },
    Tool {
        name: "capture",
        description: "Read all original samples of one retained capture_id from status.",
        fields: &["capture_id"],
    },
    Tool {
        name: "measure",
        description: "Measure a channel ID over the entire retained capture_id.",
        fields: &["capture_id", "channel"],
    },
    Tool {
        name: "claim",
        description: "Claim exclusive AI settings control using session and epoch from status. Expires after 30 seconds of inactivity.",
        fields: &["session", "epoch"],
    },
    Tool {
        name: "release",
        description: "Release your current control grant using its session and epoch.",
        fields: &["session", "epoch"],
    },
    Tool {
        name: "configure",
        description: "As controller, change rate in Hz and samples per channel at the observed revision. Check latest_revision for application.",
        fields: &[
            "session",
            "epoch",
            "revision",
            "rate_hz",
            "samples_per_channel",
        ],
    },
];

fn schema(fields: &[&str]) -> Value {
    let mut props = json!({});
    for &field in fields {
        props[field] = match field {
            "capture_id" => schema(&["origin", "session", "number"]),
            "origin" => json!({"type":"string","enum":["device","simulated"]}),
            "channel" => json!({"type":"integer","minimum":0,"maximum":255}),
            "rate_hz" | "samples_per_channel" => {
                json!({"type":"integer","minimum":1,"maximum":u32::MAX})
            }
            "number" => json!({"type":"string","pattern":"^[1-9][0-9]{0,19}$"}),
            _ => json!({"type":"string","pattern":"^(0|[1-9][0-9]{0,19})$"}),
        };
    }
    json!({"type":"object","properties":props,"required":fields,"additionalProperties":false})
}

pub(super) fn list() -> Value {
    let definitions = TOOLS.iter().map(|tool| {
        json!({
            "name":tool.name,
            "description":tool.description,
            "inputSchema":schema(tool.fields)
        })
    });
    Value::Array(definitions.collect())
}

fn invalid() -> Failure {
    Failure::new("invalid_arguments", "check arguments against tools/list")
}

fn check(args: &Value, fields: &[&str]) -> Result<(), Failure> {
    if args
        .as_object()
        .is_some_and(|a| a.len() == fields.len() && fields.iter().all(|&k| a.contains_key(k)))
    {
        Ok(())
    } else {
        Err(invalid())
    }
}

fn decimal(v: &Value) -> Result<u64, Failure> {
    let s = v.as_str().ok_or_else(invalid)?;
    let n = s.parse::<u64>().map_err(|_| invalid())?;
    if s != n.to_string() {
        return Err(invalid());
    }
    Ok(n)
}

fn positive(v: &Value) -> Result<u32, Failure> {
    v.as_u64()
        .and_then(|n| u32::try_from(n).ok())
        .filter(|&n| n > 0)
        .ok_or_else(invalid)
}

fn capture_id(v: &Value) -> Result<CaptureId, Failure> {
    check(v, &["origin", "session", "number"])?;
    let origin = match v["origin"].as_str() {
        Some("simulated") => Origin::Simulated,
        Some("device") => Origin::Device,
        _ => return Err(invalid()),
    };
    let number = decimal(&v["number"])?;
    if number == 0 {
        return Err(invalid());
    }
    Ok(CaptureId {
        origin,
        session: decimal(&v["session"])?,
        number,
    })
}

fn result(output: Output) -> Result<Value, Failure> {
    payload(&output)
        .and_then(|p| serde_json::to_value(p).map_err(Into::into))
        .map_err(|e| Failure::new("invalid_frame", e.to_string()))
}

pub(super) fn known(name: &str) -> bool {
    TOOLS.iter().any(|t| t.name == name)
}

pub(super) fn call(
    name: &str,
    args: &Value,
    client: &mut SharedClient,
    owner: bool,
) -> Result<Value, Failure> {
    let tool = TOOLS.iter().find(|t| t.name == name).ok_or_else(invalid)?;
    check(args, tool.fields)?;
    if matches!(name, "capture" | "measure") {
        let (command, channel) = if name == "measure" {
            let id = args["channel"]
                .as_u64()
                .and_then(|v| u8::try_from(v).ok())
                .ok_or_else(invalid)?;
            (Command::Measure, Some(id))
        } else {
            (Command::Capture, None)
        };
        let frame = client.exact(capture_id(&args["capture_id"])?)?;
        return result(live::shared_frame(frame, command, channel)?);
    }
    let mut state = client.inspect()?;
    if name == "capabilities" {
        return Ok(json!(state.capabilities));
    }
    if name != "status" {
        if decimal(&args["session"])? != state.instance || decimal(&args["epoch"])? != state.epoch {
            return Err(SharedError::Rejected(Rejection::StaleControl).into());
        }
        state = match name {
            "claim" => client.claim(&state)?,
            "release" => client.release(&state)?,
            "configure" => {
                if decimal(&args["revision"])? != state.revision {
                    return Err(SharedError::Rejected(Rejection::StaleRevision).into());
                }
                client.configure(
                    &state,
                    Settings {
                        rate_hz: positive(&args["rate_hz"])?,
                        samples_per_channel: positive(&args["samples_per_channel"])? as usize,
                    },
                )?
            }
            _ => return Err(invalid()),
        };
    }
    let peer = state.peer;
    let mut view = result(Output::Session(state, client.identity()))?;
    view["peer"] = json!(peer.to_string());
    view["owner"] = json!(owner);
    Ok(view)
}
