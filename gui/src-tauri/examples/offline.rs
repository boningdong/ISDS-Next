//! Test-only JSON lines adapter for the browser harness. No listener or device factory.
use isds_desktop::Desktop;
use isds_instrument::failure::Failure;
use serde_json::{Value, json};
use std::io::{self, BufRead};

fn exchange(app: &mut Desktop, input: Value) -> Result<Value, Failure> {
    let invalid = || Failure::new("invalid", "Invalid test request");
    if input["cmd"] == "bootstrap" {
        return Ok(app.bootstrap());
    }
    if let Some(token) = input.get("generation") {
        app.check(serde_json::from_value(token.clone()).map_err(|_| invalid())?)?;
    }
    match input["cmd"].as_str() {
        Some("connect") => app.connect(input["simulator"].as_bool().ok_or_else(invalid)?)?,
        Some("open_file") => {
            isds_desktop::live::authorize(isds_session::Source::Simulator)?;
            app.open(
                &std::env::home_dir()
                    .ok_or_else(invalid)?
                    .join("fixture.isds"),
            )?;
        }
        Some("poll") => {
            return app
                .poll(serde_json::from_value(input["view"].clone()).map_err(|_| invalid())?)
                .map(|v| json!(v));
        }
        Some("action") => {
            app.action(serde_json::from_value(input["action"].clone()).map_err(|_| invalid())?)?
        }
        _ => return Err(invalid()),
    }
    Ok(app.session())
}
fn main() {
    let mut app = Desktop::default();
    app.offline = std::env::args_os().skip(1).any(|arg| arg == "--offline");
    app.library.directory = std::env::home_dir().map(|p| p.join("captures"));
    for line in io::stdin().lock().lines().map_while(Result::ok) {
        let result = exchange(&mut app, serde_json::from_str(&line).unwrap_or_default());
        println!("{}", json!(result));
    }
    if let Err(e) = app.close() {
        eprintln!("{}", e.message);
        std::process::exit(1)
    }
}
