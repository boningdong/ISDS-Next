use super::*;
use isds_acquisition::{
    Boundary, CaptureId, Channel, Continuity, Frame, Metadata, Origin, Samples, Settings,
};
use serde_json::{Value, json};

pub(super) fn check(response: Response, status: u8) -> Value {
    let mut out = Vec::new();
    let mut err = Vec::new();
    assert_eq!(report(response, &mut out, &mut err), ExitCode::from(status));
    assert!(err.is_empty());
    assert_eq!(out.last(), Some(&b'\n'));
    assert_eq!(out.iter().filter(|&&b| b == b'\n').count(), 1);
    let v: Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(v["version"], 1);
    assert_eq!(v["ok"], status == 0);
    assert_eq!(v.get("error").is_some(), status != 0);
    assert_eq!(v.get("result").is_some(), status == 0);
    assert!(!v.to_string().contains("PRIVATE!"));
    v
}

pub(super) fn args(line: &str) -> Vec<String> {
    line.split_ascii_whitespace().map(String::from).collect()
}

fn offline(line: &str, status: u8) -> Value {
    check(
        run(
            &args(line),
            || panic!("device identification"),
            |_| panic!("device capture"),
        ),
        status,
    )
}

#[test]
fn shared_raw_metadata_and_rejection_codes_survive_reporting() {
    let frame = operation::convert(raw(CaptureSettings::default()), u64::MAX).unwrap();
    let context = Context::inspect(&args("capture --json"));
    let v = check(
        Response {
            context,
            result: Ok(Output::Capture(
                frame,
                Some(operation::Selection::Shared { revision: u64::MAX }),
            )),
        },
        0,
    );
    let r = &v["result"];
    assert_eq!(r["revision"], "18446744073709551615");
    assert_eq!(r["capture_id"]["session"], "18446744073709551615");
    assert_eq!(r["within"], "unknown");
    assert_eq!(r["channels"][0]["unit"], "adc_code");
    assert_eq!(r.get("applied"), Some(&Value::Null));
    use isds_session::Rejection::*;
    for (reason, code) in [
        (StaleRevision, "stale_revision"),
        (StaleControl, "stale_control"),
        (Pending, "settings_pending"),
        (Failed, "session_failed"),
        (Unavailable, "capture_unavailable"),
    ] {
        let e = check(
            Response {
                context,
                result: Err(isds_session::SharedError::Rejected(reason).into()),
            },
            1,
        );
        assert_eq!(e["error"]["code"], code);
        println!("shared refusal {e}");
    }
}

#[test]
fn invalid_syntax_never_dispatches_even_with_json_last() {
    for line in [
        "configure --simulate --json",
        "inspect --rate 1000000 --json",
        "capture --capture-id simulated:1:1 --json",
        "measure --simulate --capture-id device:1:1 --json",
        "capture --simulate --capture-id simulated:1:0 --json",
        "capture --simulate --capture-id simulated:1:18446744073709551616 --json",
        "capture --simulate --capture-id simulated:1:1 --rate 1000000 --json",
        "measure --simulate --capture-id simulated:+1:1 --json",
        "measure --simulate --capture-id simulated:1 --json",
        "--json",
        "unknown --json",
        "capture --json --rate",
        "capture --rate --json",
        "identify --samples 1 --json",
        "capture extra --json",
        "capture --json --json",
        "settings --rate 1 --rate 1 --json",
        "capture --samples -1 --json",
        "measure --channel 256 --json",
        "settings --rate 4294967296 --json",
        "settings --samples 18446744073709551616 --json",
        "measure --channel x --json",
        "identify --simulate --simulate --json",
        "capture --channel 1 --json",
        "capture --other --json",
        "--json capture",
        "capture \u{fffd} --json",
    ] {
        assert_eq!(
            offline(line, 2)["error"]["code"],
            "invalid_arguments",
            "{line}"
        );
    }
}

#[test]
fn reject_unsupported_before_any_device_call() {
    for line in [
        "capture --rate 4000000 --json",
        "measure --channel 3 --json",
        "capture --samples 2 --json",
        "settings --samples 0 --json",
        "measure --simulate --channel 0 --json",
        "capture --simulate --samples 65537 --json",
        "settings --simulate --samples 0 --json",
        "measure --simulate --rate 10 --json",
    ] {
        assert_eq!(
            offline(line, 3)["error"]["code"],
            "unsupported_settings",
            "{line}"
        );
    }
}

#[test]
fn previews_do_not_change_subsequent_defaults() {
    for count in [1, 65536] {
        let v = offline(
            &format!("settings --simulate --samples {count} --rate 48000000 --json"),
            0,
        );
        assert_eq!(
            v["result"],
            json!({"channel_ids":[1,2],"requested":{"rate_hz":48000000,"samples_per_channel":count}})
        );
    }
    for line in ["settings --json", "settings --simulate --json"] {
        assert_eq!(
            offline(line, 0)["result"]["requested"],
            json!({"rate_hz":1000000,"samples_per_channel":16384})
        );
    }
    let sim = offline("identify --simulate --json", 0);
    assert_eq!(sim["result"]["max_samples"], 65536);
    assert_eq!(
        sim["result"]["capture_rates_hz"],
        json!([1000000, 4000000, 8000000, 16000000, 48000000])
    );
}

#[test]
fn identification_reports_descriptor_separately_from_driver_limits() {
    let v = check(
        run(
            &args("identify --json"),
            || Script::new([descriptor()]).execute(),
            |_| panic!(),
        ),
        0,
    );
    assert_eq!(v["source"], "device");
    assert_eq!(
        v["result"]["advertised_hz"],
        json!([1000000, 4000000, 8000000, 16000000, 48000000])
    );
    assert_eq!(v["result"]["capture_rates_hz"], json!([1000000]));
    assert_eq!(v["result"]["min_samples"], 16384);
    assert_eq!(v["result"]["max_samples"], 16384);
    let v = check(
        run(
            &args("identify --json"),
            || {
                Ok(Capabilities {
                    model: "Fixture \"A\"\n".into(),
                    channels: 1,
                    advertised_hz: vec![250000],
                })
            },
            |_| panic!(),
        ),
        0,
    );
    assert_eq!(v["result"]["model"], "Fixture \"A\"\n");
    assert_eq!(v["result"]["channel_ids"], json!([1]));
    assert_eq!(v["result"]["advertised_hz"], json!([250000]));
    assert_eq!(v["result"]["capture_rates_hz"], json!([]));
}

pub(super) fn raw(settings: CaptureSettings) -> RawCapture {
    assert_eq!(settings.channels, [1, 2]);
    assert_eq!(settings.rate_hz, 1_000_000);
    assert_eq!(settings.samples_per_channel, 16384);
    RawCapture {
        scales: None,
        settings,
        unverified_inputs: isds_device::UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: Duration::from_micros(1234),
        adc_codes: [0, 7, 2, 7].repeat(8192),
    }
}

#[test]
fn injected_raw_capture_and_statistics_preserve_unknowns() {
    let invoke = |line| {
        check(
            run(&args(line), || panic!(), |settings| Ok(raw(settings))),
            0,
        )
    };
    let capture = invoke("capture --rate 1000000 --samples 16384 --json");
    let r = &capture["result"];
    assert_eq!(r["capture_id"]["origin"], "device");
    assert_eq!(
        r["requested"],
        json!({"rate_hz":1000000,"samples_per_channel":16384})
    );
    assert_eq!(r.get("applied"), Some(&Value::Null));
    assert_eq!(r.get("first_index"), Some(&Value::Null));
    assert_eq!(r["host_elapsed_us"], 1234);
    assert_eq!(r["within"], "unknown");
    assert_eq!(r["preceding"], "unknown");
    for i in 0..2 {
        let ch = &r["channels"][i];
        assert_eq!(ch["id"], i + 1);
        assert_eq!(ch["requested"], json!({"gain":"wide","coupling":"DC"}));
        assert_eq!(ch.get("applied"), Some(&Value::Null));
        assert_eq!(ch["unit"], "adc_code");
        assert_eq!(ch["samples"].as_array().unwrap().len(), 16384);
        for j in 0usize..16384 {
            assert_eq!(ch["samples"][j], if i == 0 { 2 * (j % 2) } else { 7 });
        }
    }
    let measured = invoke("measure --json");
    let m = &measured["result"]["measurement"];
    assert_eq!(
        m["quality"],
        json!({"clipping":"unknown","rail_hit":true,"clock_unconfirmed":true,"continuity_unknown":true})
    );
    assert_eq!(m["pulse"], json!({"unavailable":"raw_codes"}));
    assert_eq!(m["statistics"]["mean"], 1.0);
    assert_eq!(m["statistics"]["peak_to_peak"], 2.0);
    assert_eq!(m["statistics"]["unit"], "adc_code");
    assert!((m["statistics"]["rms"].as_f64().unwrap() - 2f64.sqrt()).abs() < 1e-9);
    assert_eq!(
        invoke("measure --channel 2 --json")["result"]["measurement"]["statistics"]["mean"],
        7.0
    );
    println!("injected device status=0 stderr=empty {measured}");
}

#[test]
fn supplied_frame_preserves_identity_and_rejects_known_gap() {
    let supplied = |within| {
        Frame::new(
            Metadata {
                id: CaptureId {
                    origin: Origin::Simulated,
                    session: u64::MAX,
                    number: 33,
                },
                requested: Settings {
                    rate_hz: 1000,
                    samples_per_channel: 2,
                },
                applied: None,
                host_elapsed: None,
                first_index: None,
                preceding: Boundary::Unknown,
                within,
            },
            vec![Channel {
                id: 5,
                label: "fixture".into(),
                requested: None,
                applied: None,
                samples: Samples::Volts(vec![0., 2.]),
            }],
        )
        .unwrap()
    };
    let response = |within| Response {
        context: Context::inspect(&args("measure --simulate --json")),
        result: operation::measure(supplied(within), 5, None),
    };
    let v = check(response(Continuity::Continuous), 0);
    assert_eq!(
        v["result"]["capture_id"],
        json!({"origin":"simulated","session":"18446744073709551615","number":"33"})
    );
    assert_eq!(v["result"]["channel"]["id"], 5);
    assert_eq!(
        v["result"]["measurement"]["pulse"]["unavailable"],
        "unconfirmed_clock"
    );
    assert_eq!(
        check(response(Continuity::Breaks(vec![1])), 1)["error"]["code"],
        "measurement_failed"
    );
}
