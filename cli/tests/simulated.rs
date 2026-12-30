use serde_json::{Value, json};
use std::process::Command;
mod support;

fn invoke(args: &[&str], status: i32) -> Value {
    let home = support::Home::new();
    let output = Command::new(env!("CARGO_BIN_EXE_isds"))
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home.0)
        .args(args)
        .args(["--simulate", "--json"])
        .env("ISDS_USB_TRACE", "1")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(status));
    assert!(output.stderr.is_empty());
    let v: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(v["version"], 1);
    assert_eq!(v["source"], "simulated");
    assert_eq!(v["command"], args[0]);
    assert_eq!(v["ok"], status == 0);
    v
}

#[test]
fn one_shot_capture_and_measurement_have_distinct_sessions() {
    let capture = invoke(&["capture", "--samples", "1600"], 0);
    let r = &capture["result"];
    assert_eq!(
        r["requested"],
        json!({"rate_hz":1000000,"samples_per_channel":1600})
    );
    assert_eq!(r["applied"], r["requested"]);
    assert_eq!(r["first_index"], 0);
    assert_eq!(r["preceding"], "first");
    assert_eq!(r["within"], "continuous");
    assert_eq!(r["capture_id"]["number"], "1");
    assert_eq!(r["capture_id"]["origin"], "simulated");
    let channels = r["channels"].as_array().unwrap();
    assert_eq!(channels.len(), 2);
    for (i, ch) in channels.iter().enumerate() {
        assert_eq!(ch["id"], i + 1);
        assert_eq!(ch["unit"], "V");
        assert_eq!(ch["samples"].as_array().unwrap().len(), 1600);
    }
    for i in 0usize..1600 {
        assert_eq!(
            channels[0]["samples"][i],
            if i % 400 < 160 { 3.3 } else { 0.0 }
        );
        let rc = channels[1]["samples"][i].as_f64().unwrap();
        assert!(0.0 < rc && rc < 3.3);
    }
    let measured = invoke(&["measure", "--samples", "1600"], 0);
    assert_ne!(
        r["capture_id"]["session"],
        measured["result"]["capture_id"]["session"]
    );
    let m = &measured["result"]["measurement"];
    assert_eq!(m["interval"], json!([0, 1600]));
    assert_eq!(m["statistics"]["unit"], "V");
    for (field, expected) in [
        (&m["statistics"]["mean"], 1.32),
        (&m["statistics"]["peak_to_peak"], 3.3),
        (&m["statistics"]["rms"], 3.3 * 0.4f64.sqrt()),
        (&m["pulse"]["frequency_hz"], 2500.0),
        (&m["pulse"]["period_seconds"], 0.0004),
        (&m["pulse"]["high_seconds"], 0.00016),
        (&m["pulse"]["duty"], 0.4),
    ] {
        assert!(
            (field.as_f64().unwrap() - expected).abs() < 1e-9,
            "{field} vs {expected}"
        );
    }
}

#[test]
fn unsupported_settings_keep_guidance_on_the_simulated_source() {
    let reply = invoke(&["measure", "--channel", "99"], 3);
    let error = &reply["error"];
    assert_eq!(error["code"], "unsupported_settings");
    let message = error["message"].as_str().unwrap();
    assert!(message.contains("capabilities"), "{message}");
    assert!(!message.contains("identify") && !message.contains("--device"));
}

#[test]
fn channel_two_short_input_and_rejected_requests() {
    let v = invoke(&["measure", "--channel", "2", "--samples", "1"], 0);
    assert_eq!(v["result"]["channel"]["id"], 2);
    assert_eq!(
        v["result"]["measurement"]["pulse"]["unavailable"],
        "insufficient_samples"
    );
    assert_eq!(
        invoke(&["measure", "--samples", "0"], 3)["error"]["code"],
        "unsupported_settings"
    );
    assert_eq!(
        invoke(&["capture", "--rate", "bad"], 2)["error"]["code"],
        "invalid_arguments"
    );
}
