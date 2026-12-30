mod recording;
mod support;

use isds_acquisition::{Samples, Settings};
use isds_session::{Role, Source, attach_shared, start_shared};
use serde_json::{Value, json};
use std::{
    fs,
    process::Command,
    thread,
    time::{Duration, Instant},
};

fn isolated(test: &str) -> bool {
    if std::env::var("ISDS_TEST_CASE").as_deref() == Ok(test) {
        assert_eq!(
            std::env::home_dir().unwrap(),
            std::env::current_dir().unwrap().parent().unwrap()
        );
        return false;
    }
    let home = support::Home::new();
    let output = home.0.join("output");
    fs::create_dir(&output).unwrap();
    let status = Command::new(std::env::current_exe().unwrap())
        .args(["--exact", test, "--nocapture"])
        .env("ISDS_TEST_CASE", test)
        .env(if cfg!(windows) { "USERPROFILE" } else { "HOME" }, &home.0)
        .current_dir(output)
        .status()
        .unwrap();
    assert!(status.success());
    true
}

fn cli(line: &str) -> Command {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_isds"));
    cmd.args(line.split_whitespace());
    if !line.starts_with("replay ") {
        cmd.arg("--simulate");
    }
    cmd.arg("--json");
    cmd
}

fn invoke(line: &str, status: i32) -> Value {
    let out = cli(line).output().unwrap();
    assert!(out.stderr.is_empty());
    assert_eq!(out.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
    let v: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(out.status.code(), Some(status), "{line} {v}");
    assert_eq!(v["ok"], status == 0);
    let result = &v[if status == 0 { "result" } else { "error" }];
    if result.get("channels").is_none() {
        println!("{line} exit={status} {result}");
    } else {
        println!(
            "{line} exit={status} id={} revision={}",
            result["capture_id"], result["revision"]
        );
    }
    result.clone()
}

fn until(mut ready: impl FnMut() -> bool) {
    let start = Instant::now();
    while !ready() {
        assert!(start.elapsed() < Duration::from_secs(5));
        thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn short_reads_respect_exclusion_and_saturation() {
    if isolated("short_reads_respect_exclusion_and_saturation") {
        return;
    }
    let source = Source::Simulator;
    let mut direct = 0;
    isds_session::short_operation(
        source,
        |access| {
            direct += 1;
            assert!(access.is_none());
            thread::scope(|scope| {
                let short = scope.spawn(|| invoke("capture", 1));
                let host = scope.spawn(|| invoke("record --frames 1 --output blocked", 1));
                assert_eq!(short.join().unwrap()["code"], "session_busy");
                assert_eq!(host.join().unwrap()["code"], "session_busy");
            });
        },
        |_| panic!("unexpected attachment"),
    )
    .unwrap();
    let (host, mut observer) = start_shared(
        source,
        Settings {
            rate_hz: 1_000_000,
            samples_per_channel: 800,
        },
        Role::Observer,
    )
    .unwrap();
    let host = host.unwrap();
    let peers: Vec<_> = (0..7)
        .map(|_| attach_shared(source, Role::Observer).unwrap())
        .collect();
    assert!(matches!(
        invoke("measure", 1)["code"].as_str(),
        Some("session_lost" | "session_io")
    ));
    assert!(isds_session::short_operation(source, |_| direct += 1, |_| panic!()).is_err());
    assert_eq!(direct, 1);
    drop(peers);
    until(|| observer.inspect().unwrap().latest > 2);
    let attached = isds_session::short_operation(
        source,
        |_| panic!("unexpected direct access"),
        |client| client.identity(),
    )
    .unwrap();
    assert_eq!(attached, host.identity());
    println!("direct calls={direct} attached={attached:?}");
    host.shutdown().unwrap();
    assert_eq!(fs::read_dir(".").unwrap().count(), 0);
}

#[test]
fn exact_identity_and_guarded_changes() {
    if isolated("exact_identity_and_guarded_changes") {
        return;
    }
    assert_eq!(
        invoke("capture --capture-id simulated:18446744073709551615:1", 1)["code"],
        "session_unavailable"
    );
    assert_eq!(
        invoke("configure --samples 12", 1)["code"],
        "session_unavailable"
    );
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1600,
    };
    let (host, mut operator) = start_shared(Source::Simulator, settings, Role::Operator).unwrap();
    let host = host.unwrap();
    let mut ai = attach_shared(Source::Simulator, Role::Ai).unwrap();
    until(|| operator.inspect().unwrap().latest > 0);
    let basis = ai.inspect().unwrap();
    let grant = ai.claim(&basis).unwrap();
    let state = invoke("inspect", 0);
    assert_eq!(state["controller"], grant.peer.to_string());
    assert_eq!(invoke("configure --samples 2", 1)["code"], "control_denied");
    assert_eq!(invoke("identify", 0)["max_samples"], 65536);
    assert_eq!(invoke("capture --samples 1600", 0)["revision"], "1");
    assert_eq!(
        invoke("measure --samples 99", 1)["code"],
        "settings_conflict"
    );
    assert_eq!(operator.inspect().unwrap().revision, 1);
    let old = operator.inspect().unwrap();
    operator.reclaim(&old).unwrap();
    assert!(ai.configure(&grant, settings).is_err());
    let basis = operator.inspect().unwrap();
    let changed = invoke("configure --rate 4000000", 0);
    assert_eq!(changed["revision"], "2");
    assert_eq!(changed["pending"], true);
    assert_eq!(changed["accepted"]["samples_per_channel"], 1600);
    assert_eq!(
        operator.configure(&basis, settings).unwrap_err(),
        isds_session::SharedError::Rejected(isds_session::Rejection::StaleRevision)
    );
    until(|| operator.inspect().unwrap().latest_revision == 2);
    assert_eq!(
        invoke("configure --samples 0", 3)["code"],
        "unsupported_settings"
    );
    assert_eq!(invoke("measure", 0)["revision"], "2");
    let number = state["latest"].as_str().unwrap().parse().unwrap();
    let id = host.identity().capture_id(number);
    let key = format!("simulated:{}:{number}", id.session);
    let reference = operator.exact(id).unwrap();
    let capture = invoke(&format!("capture --capture-id {key}"), 0);
    assert_eq!(capture["capture_id"], state["capture_id"]);
    assert_eq!(capture["revision"], reference.revision.to_string());
    assert_eq!(capture["requested"]["rate_hz"], 1000000);
    let mut file = isds_recording::Destination::begin("original").unwrap();
    file.append(&reference.frame).unwrap();
    file.finish().unwrap();
    let replay = invoke("replay --input original", 0);
    for field in [
        "capture_id",
        "channels",
        "requested",
        "applied",
        "first_index",
        "preceding",
        "within",
    ] {
        assert_eq!(capture[field], replay[field]);
    }
    for (i, ch) in reference.frame.channels().iter().enumerate() {
        let Samples::Volts(values) = &ch.samples else {
            panic!()
        };
        let actual = capture["channels"][i]["samples"].as_array().unwrap();
        assert_eq!(actual.len(), values.len());
        assert!(
            actual
                .iter()
                .zip(values)
                .all(|(a, b)| (a.as_f64().unwrap() - b).abs() < 1e-12)
        );
        let measured = invoke(
            &format!("measure --capture-id {key} --channel {}", ch.id),
            0,
        );
        assert_eq!(measured["capture_id"], state["capture_id"]);
        assert_eq!(measured["revision"], "1");
        let m = &measured["measurement"];
        assert_eq!(
            m,
            &invoke(
                &format!("replay --input original --measure --channel {}", ch.id),
                0
            )["measurement"]
        );
        assert_eq!(m["interval"], json!([0, 1600]));
        if i == 0 {
            for (actual, expected) in [
                (&m["pulse"]["frequency_hz"], 2500.),
                (&m["pulse"]["duty"], 0.4),
                (&m["statistics"]["peak_to_peak"], 3.3),
            ] {
                assert!((actual.as_f64().unwrap() - expected).abs() < 1e-9);
            }
        }
    }
    assert_eq!(
        invoke(
            &format!(
                "capture --capture-id simulated:{}:18446744073709551615",
                id.session
            ),
            1
        )["code"],
        "capture_unavailable"
    );
    until(|| operator.inspect().unwrap().oldest > number);
    assert_eq!(
        invoke(&format!("capture --capture-id {key}"), 1)["code"],
        "capture_expired"
    );
    host.shutdown().unwrap();
    let (next, _) = start_shared(Source::Simulator, settings, Role::Observer).unwrap();
    assert_eq!(
        invoke(&format!("measure --capture-id {key}"), 1)["code"],
        "capture_foreign"
    );
    next.unwrap().shutdown().unwrap();
    let discovery = std::env::home_dir().unwrap().join(if cfg!(windows) {
        ".isds/simulator.pipe"
    } else {
        ".isds/simulator"
    });
    fs::write(&discovery, b"foreign").unwrap();
    #[cfg(unix)]
    use std::os::unix::fs::PermissionsExt;
    #[cfg(unix)]
    fs::set_permissions(&discovery, fs::Permissions::from_mode(0o600)).unwrap();
    assert_eq!(invoke("capture", 1)["code"], "session_conflict");
    let help = Command::new(env!("CARGO_BIN_EXE_isds"))
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--capture-id")
    );
    invoke("replay --input original --measure", 0);
    invoke("settings", 0);
    assert_eq!(fs::read(discovery).unwrap(), b"foreign");
    assert_eq!(fs::read_dir(".").unwrap().count(), 1);
}
