use serde_json::Value;
use std::{collections::BTreeMap, ffi::OsString, fs, path::PathBuf, process::Command};

mod support;
struct Sandbox(PathBuf, support::Home);

impl Sandbox {
    fn new() -> Self {
        let dir =
            std::env::temp_dir().join(format!("isds-offline-{:x}", getrandom::u64().unwrap()));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("sentinel"), b"preserve").unwrap();
        Self(dir, support::Home::new())
    }

    fn snapshot(&self) -> BTreeMap<OsString, Vec<u8>> {
        self.0
            .read_dir()
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                (entry.file_name(), fs::read(entry.path()).unwrap())
            })
            .collect()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_isds"));
        cmd.current_dir(&self.0)
            .env(
                if cfg!(windows) { "USERPROFILE" } else { "HOME" },
                &self.1.0,
            )
            .env("ISDS_USB_TRACE", "1")
            .args(args);
        if args[0] != "replay" {
            cmd.arg("--simulate");
        }
        cmd
    }

    fn json(&self, args: &[&str], status: i32) -> Value {
        let output = self.command(args).arg("--json").output().unwrap();
        assert_eq!(output.status.code(), Some(status), "{args:?}");
        assert!(output.stderr.is_empty());
        assert_eq!(output.stdout.last(), Some(&b'\n'));
        assert_eq!(output.stdout.iter().filter(|&&b| b == b'\n').count(), 1);
        let v: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(v["command"], args[0]);
        assert_eq!(
            v["source"],
            if args[0] == "replay" {
                "replay"
            } else {
                "simulated"
            }
        );
        assert_eq!(v["version"], 1);
        assert_eq!(v["ok"], status == 0);
        assert_eq!(v.get("error").is_some(), status != 0);
        assert_eq!(v.get("result").is_some(), status == 0);
        if v["result"].get("channels").is_none() {
            println!("{args:?} --json status={status} stderr=empty {v}");
        }
        v
    }

    fn record(&self, name: &str) -> String {
        let v = self.json(
            &[
                "record",
                "--output",
                name,
                "--frames",
                "3",
                "--samples",
                "1600",
            ],
            0,
        );
        assert_eq!(v["result"]["path"], name);
        v["result"]["path"].as_str().unwrap().to_owned()
    }

    fn reject(&self, args: &[&str], status: i32, code: &str) {
        assert_eq!(self.json(args, status)["error"]["code"], code);
        let plain = self.command(args).output().unwrap();
        assert_eq!(plain.status.code(), Some(status));
        assert!(plain.stdout.is_empty() && !plain.stderr.is_empty());
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn replay_matches_both_live_measurements_and_selects_original_samples() {
    let dir = Sandbox::new();
    dir.record("trace");
    let before = dir.snapshot();
    let live = dir.json(&["capture", "--samples", "1600"], 0);
    let first = dir.json(&["replay", "--input", "trace"], 0);
    assert_eq!(first["result"]["channels"], live["result"]["channels"]);
    for id in ["1", "2"] {
        let live = dir.json(&["measure", "--samples", "1600", "--channel", id], 0);
        let replay = dir.json(
            &["replay", "--input", "trace", "--measure", "--channel", id],
            0,
        );
        for key in [
            "channel",
            "measurement",
            "requested",
            "applied",
            "first_index",
            "within",
            "preceding",
        ] {
            assert_eq!(replay["result"][key], live["result"][key]);
        }
        if id == "1" {
            let m = &replay["result"]["measurement"];
            for (value, expected) in [
                (&m["pulse"]["frequency_hz"], 2500.),
                (&m["pulse"]["duty"], 0.4),
                (&m["statistics"]["peak_to_peak"], 3.3),
            ] {
                assert!((value.as_f64().unwrap() - expected).abs() < 1e-9);
            }
        }
    }
    let second = dir.json(&["replay", "--input", "trace", "--frame", "2"], 0);
    let r = &second["result"];
    assert_eq!(
        r["capture_id"]["session"],
        first["result"]["capture_id"]["session"]
    );
    assert_eq!(r["capture_id"]["origin"], "simulated");
    assert_eq!(r["capture_id"]["number"], "2");
    assert_eq!(r["frame"], "2");
    assert_eq!(r["frames"], "3");
    assert_eq!(r["first_index"], 1600);
    assert_eq!(r["preceding"], "continuous");
    let plain = dir
        .command(&["replay", "--input", "trace", "--measure"])
        .output()
        .unwrap();
    assert!(plain.status.success() && plain.stderr.is_empty());
    let text = String::from_utf8(plain.stdout).unwrap();
    assert!(
        text.contains("replay frame=1/3 origin=Simulated")
            && text.contains("CH1 samples 0..1600 (V)")
    );
    assert_eq!(dir.snapshot(), before);
}

#[test]
fn replay_requires_literal_published_names_and_preserves_files() {
    let dir = Sandbox::new();
    for name in [
        "./-ok",
        "µ.isds",
        "plain.partial",
        ".isds-123.partial",
        "././literal.",
    ] {
        let reported = dir.record(name);
        let before = dir.snapshot();
        dir.json(&["replay", "--input", &reported], 0);
        assert_eq!(dir.snapshot(), before);
    }
    for name in [
        ".isds-0123456789abcdef.partial",
        ".ISDS-0123456789ABCDEF.PARTIAL",
    ] {
        let staging = dir.0.join(name);
        fs::copy(dir.0.join("plain.partial"), &staging).unwrap();
        let before = dir.snapshot();
        dir.reject(&["replay", "--input", name], 2, "invalid_arguments");
        assert_eq!(dir.snapshot(), before);
        fs::remove_file(staging).unwrap();
    }
    let before = dir.snapshot();
    for name in ["plain.partial/", "plain.partial/.", "plain.partial/.."] {
        dir.reject(&["replay", "--input", name], 2, "invalid_arguments");
    }
    assert_eq!(dir.snapshot(), before);
}

#[test]
fn invalid_options_and_selections_do_not_change_the_recording() {
    let dir = Sandbox::new();
    dir.record("trace");
    let before = dir.snapshot();
    dir.reject(&["replay"], 2, "invalid_arguments");
    dir.reject(&["replay", "--input", "missing"], 1, "recording_io");
    for extra in [
        "--simulate",
        "--rate 1",
        "--samples 1",
        "--frames 1",
        "--output x",
        "--channel 1",
        "--frame",
        "--frame -1",
        "--frame 18446744073709551616",
        "--frame 1 --frame 2",
        "--input x",
        "--measure --measure",
        "--measure --channel 256",
    ] {
        let mut tokens = vec!["replay", "--input", "trace"];
        tokens.extend(extra.split_whitespace());
        dir.reject(&tokens, 2, "invalid_arguments");
    }
    for n in ["0", "4", "18446744073709551615"] {
        dir.reject(
            &["replay", "--input", "trace", "--frame", n],
            3,
            "unsupported_settings",
        );
    }
    dir.reject(
        &["replay", "--input", "trace", "--measure", "--channel", "3"],
        3,
        "unsupported_settings",
    );
    dir.json(&["replay", "--input", "trace"], 0);
    assert_eq!(dir.snapshot(), before);
}

#[test]
fn damaged_tail_takes_precedence_over_selection_and_allows_good_retry() {
    let dir = Sandbox::new();
    dir.record("trace");
    let valid = fs::read(dir.0.join("trace")).unwrap();
    let mut version = valid.clone();
    version[8] = 2;
    let mut magic = valid.clone();
    magic[0] ^= 1;
    let mut limit = valid.clone();
    limit[11..15].fill(255);
    let mut crc = valid.clone();
    crc[valid.len() - 18] ^= 1;
    let mut trailing = valid.clone();
    trailing.push(0);
    // Keep valid checksums: pair one record with a three-frame footer or repeat the first record.
    let end = valid.len() - 17;
    let next = 19 + u32::from_le_bytes(valid[11..15].try_into().unwrap()) as usize;
    let sequence = [&valid[..next], &valid[10..]].concat();
    let count = [&valid[..next], &valid[end..]].concat();
    for (name, bytes, code) in [
        ("version", version, "recording_unsupported_version"),
        ("magic", magic, "recording_invalid"),
        ("limit", limit, "recording_limit"),
        ("crc", crc, "recording_invalid"),
        ("count", count, "recording_invalid"),
        ("sequence", sequence, "recording_invalid"),
        ("header", valid[..5].to_vec(), "recording_incomplete"),
        ("frame", valid[..end - 5].to_vec(), "recording_incomplete"),
        ("footer", valid[..end + 6].to_vec(), "recording_incomplete"),
        ("trailing", trailing, "recording_invalid"),
    ] {
        fs::write(dir.0.join(name), bytes).unwrap();
        let before = dir.snapshot();
        for n in ["1", "5"] {
            dir.reject(&["replay", "--input", name, "--frame", n], 1, code);
        }
        dir.json(&["replay", "--input", "trace", "--frame", "3"], 0);
        assert_eq!(dir.snapshot(), before);
    }
}
