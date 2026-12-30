mod support;

use serde_json::Value;
use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn stdio_negotiates_before_calls_and_retires_on_eof() {
    let home = support::Home::new();
    let mut child = Command::new(env!("CARGO_BIN_EXE_isds"))
        .args(["mcp", "--simulate"])
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home.0)
        .current_dir(&home.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let input=br#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"clientInfo":{"name":"test","version":"1"},"protocolVersion":"2025-06-18","capabilities":{}}}
{"jsonrpc":"2.0","id":2,"method":"tools/list"}
{"jsonrpc":"2.0","method":"notifications/initialized"}
{"jsonrpc":"2.0","method":"tools/call","params":{"name":"status"}}
{"jsonrpc":"2.0","id":"inspect","method":"tools/call","params":{"name":"status"}}
{"jsonrpc":"2.0","id":3,"method":"tools/list"}
"#;
    child.stdin.take().unwrap().write_all(input).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success() && output.stderr.is_empty(),
        "{output:?}"
    );
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.ends_with('\n'));
    let replies: Vec<Value> = text
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0]["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(replies[1]["error"]["code"], -32002);
    assert_eq!(replies[2]["id"], "inspect");
    let status = &replies[2]["result"]["structuredContent"];
    assert_eq!(status["owner"], true);
    assert_eq!(status["controller"], "0");
    assert_eq!(replies[3]["result"]["tools"].as_array().unwrap().len(), 7);
    assert!(
        !home
            .0
            .join(if cfg!(windows) {
                ".isds/simulator.pipe"
            } else {
                ".isds/simulator"
            })
            .exists()
    );
}

#[cfg(windows)]
#[test]
fn stopped_reader_releases_owner() {
    use std::time::{Duration, Instant};
    let home = support::Home::new();
    let start = || {
        Command::new(env!("CARGO_BIN_EXE_isds"))
            .args(["mcp", "--simulate"])
            .env("USERPROFILE", &home.0)
            .current_dir(&home.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap()
    };
    let mut child = start();
    let mut input = child.stdin.take().unwrap();
    let feeder = std::thread::spawn(move || {
        while writeln!(
            input,
            "{{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}}"
        )
        .is_ok()
        {}
    });
    let deadline = Instant::now() + Duration::from_secs(12);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("blocked MCP exit");
        }
        std::thread::sleep(Duration::from_millis(25));
    }
    feeder.join().unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(String::from_utf8_lossy(&output.stderr).contains("timed out"));
    assert!(!home.0.join(".isds/simulator.pipe").exists());
    assert!(start().wait_with_output().unwrap().status.success());
}
