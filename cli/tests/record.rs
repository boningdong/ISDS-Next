use isds_acquisition::Origin;
#[cfg(unix)]
use isds_recording::Error;
use isds_recording::Reader;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};
#[cfg(unix)]
use std::{
    process::Stdio,
    time::{Duration, Instant},
};

mod support;
struct Sandbox(PathBuf, support::Home);

impl Sandbox {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("isds-command-{:x}", getrandom::u64().unwrap()));
        fs::create_dir(&path).unwrap();
        Self(path, support::Home::new())
    }
    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_isds"));
        cmd.current_dir(&self.0)
            .env(
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                &self.1.0,
            )
            .env("ISDS_USB_TRACE", "1")
            .args(args)
            .arg("--simulate");
        cmd
    }
    fn invoke(&self, args: &[&str], status: i32) -> Value {
        let output = self.command(args).arg("--json").output().unwrap();
        assert_eq!(output.status.code(), Some(status));
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout.last(), Some(&b'\n'));
        assert_eq!(output.stdout.iter().filter(|&&v| v == b'\n').count(), 1);
        let value: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["source"], "simulated");
        assert_eq!(value["command"], args[0]);
        assert_eq!(value["ok"], status == 0);
        println!(
            "{args:?} --simulate --json exit={status} stderr=empty {}",
            if args[0] == "capture" {
                "samples omitted".into()
            } else {
                value.to_string()
            }
        );
        value
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn verify(path: &Path, frames: u64, rate: u32, samples: usize) {
    let mut reader = Reader::open(fs::File::open(path).unwrap()).unwrap();
    for n in 1..=frames {
        let frame = reader.next_frame().unwrap().unwrap();
        let m = frame.metadata();
        assert_eq!(m.id.origin, Origin::Simulated);
        assert_eq!(m.id.number, n);
        assert_eq!(m.requested.rate_hz, rate);
        assert_eq!(m.requested.samples_per_channel, samples);
        assert_eq!(m.applied, Some(m.requested));
        assert_eq!(
            frame.channels().iter().map(|ch| ch.id).collect::<Vec<_>>(),
            [1, 2]
        );
    }
    assert!(reader.next_frame().unwrap().is_none());
    println!(
        "verified {:?} simulated 1..={frames} {rate} Sa/s {samples} samples/channel",
        path.file_name()
    );
}

#[test]
fn opt_in_bounded_json_and_plain_commands() {
    let dir = Sandbox::new();
    let help = Command::new(env!("CARGO_BIN_EXE_isds"))
        .current_dir(&dir.0)
        .arg("--help")
        .output()
        .unwrap();
    assert!(help.status.success());
    assert!(
        String::from_utf8(help.stdout)
            .unwrap()
            .contains("--output PATH")
    );
    dir.invoke(&["identify"], 0);
    for command in ["settings", "capture"] {
        dir.invoke(&[command, "--rate", "4000000", "--samples", "800"], 0);
    }
    dir.invoke(&["measure", "--samples", "1600", "--channel", "1"], 0);
    assert_eq!(dir.0.read_dir().unwrap().count(), 0);
    println!("before record directory empty");
    for (count, rate, samples, settings) in [
        (1, 1_000_000, 16384, &[][..]),
        (
            3,
            4_000_000,
            800,
            &["--rate", "4000000", "--samples", "800"][..],
        ),
    ] {
        for plain in [false, true] {
            let path = format!("new {count}-{plain}.isds");
            let n = count.to_string();
            let mut args = vec!["record", "--output", &path, "--frames", &n];
            args.extend_from_slice(settings);
            if plain {
                let output = dir.command(&args).output().unwrap();
                assert!(output.status.success());
                assert!(output.stderr.is_empty());
                let text = String::from_utf8(output.stdout).unwrap();
                println!("{args:?} --simulate exit=0 stderr=empty {text}");
                assert!(text.contains(&format!("{count} frames")));
                assert!(text.contains("stop=limit"));
            } else {
                let v = dir.invoke(&args, 0);
                assert_eq!(
                    v["result"],
                    json!({"path":path,"frames":n,"format_version":1,"stop_reason":"limit","channel_ids":[1,2],
                    "requested":{"rate_hz":rate,"samples_per_channel":samples}})
                );
            }
            verify(&dir.0.join(&path), count, rate, samples);
            assert_eq!(dir.invoke(&args, 1)["error"]["code"], "recording_exists");
        }
    }
    assert_eq!(dir.0.read_dir().unwrap().count(), 4);
}

#[test]
fn reject_directory_only_and_staging_operands_and_reopen_literal_results() {
    let dir = Sandbox::new();
    for path in [
        "plain/.",
        "slash/",
        "empty/..",
        "./.isds-0123456789abcdef.partial",
        ".ISDS-0123456789ABCDEF.PARTIAL",
    ] {
        let v = dir.invoke(&["record", "--frames", "1", "--output", path], 2);
        assert_eq!(v["error"]["code"], "invalid_arguments");
        assert_eq!(dir.0.read_dir().unwrap().count(), 0);
    }
    for path in [
        "./-ok",
        "µ.isds",
        "plain.partial",
        ".isds-123.partial",
        "././literal.",
    ] {
        let v = dir.invoke(&["record", "--frames", "1", "--output", path], 0);
        let reported = v["result"]["path"].as_str().unwrap();
        assert_eq!(reported, path);
        verify(&dir.0.join(reported), 1, 1_000_000, 16384);
    }
}

#[test]
fn malformed_or_unsupported_requests_create_nothing() {
    let dir = Sandbox::new();
    for args in [
        &["record"][..],
        &["record", "--output"],
        &["record", "--output", ""],
        &["record", "--output", "--json"],
        &["record", "--output", "-x"],
        &["record", "--output", "x", "--output", "y"],
        &["record", "--output", "x", "--frames", "1", "--frames", "2"],
        &[
            "record",
            "--output",
            "x",
            "--frames",
            "18446744073709551616",
        ],
        &["record", "--output", "x", "--channel", "1"],
        &["capture", "--output", "x"],
    ] {
        assert_eq!(dir.invoke(args, 2)["error"]["code"], "invalid_arguments");
    }
    for flag in ["--frames", "--rate", "--samples"] {
        assert_eq!(
            dir.invoke(&["record", "--output", "x", flag, "0"], 3)["error"]["code"],
            "unsupported_settings"
        );
    }
    let args = ["record", "--output", "absent/file", "--frames", "1"];
    assert_eq!(dir.invoke(&args, 1)["error"]["code"], "recording_io");
    let output = dir.command(&args).output().unwrap();
    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty() && !output.stderr.is_empty());
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        let output = dir
            .command(&["record", "--frames", "1"])
            .arg("--output")
            .arg(std::ffi::OsStr::from_bytes(b"bad\xff"))
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2));
    }
    assert_eq!(dir.0.read_dir().unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn sigint_finishes_and_kill_leaves_only_incomplete_staging() {
    for graceful in [true, false] {
        let dir = Sandbox::new();
        let mut child = dir
            .command(&["record", "--output", "trace", "--json"])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let start = Instant::now();
        let partial = loop {
            if let Some(path) = dir
                .0
                .read_dir()
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| {
                    p.extension().is_some_and(|e| e == "partial")
                        && p.metadata().is_ok_and(|m| m.len() > 262200)
                })
            {
                break path;
            }
            if start.elapsed() > Duration::from_secs(5) || child.try_wait().unwrap().is_some() {
                let _ = child.kill();
                let _ = child.wait();
                panic!("no frame progress");
            }
            std::thread::sleep(Duration::from_millis(1));
        };
        let stop = Instant::now();
        if graceful {
            let signal = Command::new("/bin/kill")
                .arg("-INT")
                .arg(child.id().to_string())
                .status();
            if !signal.is_ok_and(|s| s.success()) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("SIGINT failed");
            }
        } else {
            child.kill().unwrap();
        }
        while child.try_wait().unwrap().is_none() {
            if stop.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("stop timeout");
            }
            std::thread::sleep(Duration::from_millis(1));
        }
        let output = child.wait_with_output().unwrap();
        println!(
            "graceful={graceful} elapsed={:?} status={} stdout={}",
            stop.elapsed(),
            output.status,
            String::from_utf8_lossy(&output.stdout)
        );
        assert!(output.stderr.is_empty());
        let path = dir.0.join("trace");
        assert_eq!(dir.0.read_dir().unwrap().count(), 1);
        if graceful {
            assert!(output.status.success());
            let value: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(value["result"]["stop_reason"], "user");
            let frames = value["result"]["frames"].as_str().unwrap().parse().unwrap();
            assert!(frames > 0);
            assert!(!partial.exists());
            verify(&path, frames, 1_000_000, 16384);
        } else {
            assert!(!path.exists());
            assert!(!output.status.success());
            assert!(matches!(
                Reader::open(fs::File::open(&partial).unwrap())
                    .unwrap()
                    .validate(),
                Err(Error::Incomplete)
            ));
            println!("destination absent; partial incomplete");
        }
        dir.invoke(&["record", "--output", "retry", "--frames", "1"], 0);
    }
}
