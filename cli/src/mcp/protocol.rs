use super::{Failure, SharedClient, tools};
use serde_json::{Value, json};

#[derive(Default, PartialEq)]
pub(super) enum Protocol {
    #[default]
    New,
    Negotiated,
    Ready,
}

fn error(id: &Value, code: i32, message: &str) -> Value {
    json!({"jsonrpc":"2.0","id":id,"error":{"code":code,"message":message}})
}

impl Protocol {
    pub(super) fn handle(
        &mut self,
        line: &[u8],
        client: &mut SharedClient,
        owner: bool,
    ) -> Option<Value> {
        let Ok(request) = serde_json::from_slice::<Value>(line) else {
            return Some(error(&Value::Null, -32700, "Parse error"));
        };
        let id = &request["id"];
        let Some(method) = request["method"].as_str().filter(|_| {
            request["jsonrpc"] == "2.0"
                && request.get("result").is_none()
                && request.get("error").is_none()
        }) else {
            return Some(error(&Value::Null, -32600, "Invalid Request"));
        };
        let params = request.get("params");
        if request.get("id").is_none() {
            // Never dispatch a tool from a notification, even with valid arguments.
            if method == "notifications/initialized"
                && *self == Self::Negotiated
                && params.is_none_or(Value::is_object)
            {
                *self = Self::Ready;
            }
            return None;
        }
        if !(id.is_string() || id.is_u64() || id.is_i64()) {
            return Some(error(&Value::Null, -32600, "Invalid Request"));
        }
        let invalid = || Some(error(id, -32602, "Invalid params"));
        if params.is_some_and(|p| !p.is_object()) {
            return invalid();
        }
        let empty = json!({});
        let p = params.unwrap_or(&empty);
        let result = match method {
            "ping" => json!({}),
            "initialize" if *self == Self::New => {
                if !p["protocolVersion"].is_string()
                    || !p["capabilities"].is_object()
                    || !p["clientInfo"]["name"].is_string()
                    || !p["clientInfo"]["version"].is_string()
                {
                    return invalid();
                }
                *self = Self::Negotiated;
                json!({
                    "protocolVersion":"2025-06-18",
                    "capabilities":{"tools":{}},
                    "serverInfo":{"name":"isds","version":env!("CARGO_PKG_VERSION")}
                })
            }
            "initialize" => return Some(error(id, -32600, "Already initialized")),
            _ if *self != Self::Ready => return Some(error(id, -32002, "Server not initialized")),
            "tools/list" => json!({"tools":tools::list()}),
            "tools/call" => {
                let Some(name) = p["name"].as_str().filter(|s| tools::known(s)) else {
                    return invalid();
                };
                let args = p.get("arguments").unwrap_or(&empty);
                if !args.is_object() {
                    return invalid();
                }
                let (value, failed) = match tools::call(name, args, client, owner) {
                    Ok(result) => (result, false),
                    Err(mut error) => {
                        if error.code == Failure::UNSUPPORTED_SETTINGS {
                            error.message = "call the capabilities tool for this session's channels, rates and sample limits".into();
                        }
                        (json!({"error":error}), true)
                    }
                };
                let mut reply =
                    json!({"content":[{"type":"text","text":value.to_string()}],"isError":failed});
                reply["structuredContent"] = value;
                reply
            }
            _ => return Some(error(id, -32601, "Method not found")),
        };
        let mut reply = json!({"jsonrpc":"2.0","id":id});
        reply["result"] = result;
        Some(reply)
    }
}
