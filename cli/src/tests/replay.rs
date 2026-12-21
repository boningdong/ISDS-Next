use super::structured::{args, check};
use super::*;
use isds_acquisition::{
    Boundary, CaptureId, Channel, Continuity, Frame, Metadata, Origin, Samples, Settings,
};
use serde_json::json;
use std::fs;

fn fixture(number: u64, within: Continuity, elapsed: Option<Duration>, timed: bool) -> Frame {
    let settings = Settings {
        rate_hz: 2000,
        samples_per_channel: 4,
    };
    Frame::new(
        Metadata {
            id: CaptureId {
                origin: Origin::Device,
                session: u64::MAX,
                number,
            },
            requested: settings,
            applied: timed.then_some(settings),
            first_index: Some(12),
            host_elapsed: elapsed,
            preceding: Boundary::Discontinuity,
            within,
        },
        vec![
            Channel {
                id: 9,
                label: "\x1b[31m\n".into(),
                requested: None,
                applied: None,
                samples: Samples::AdcCodes(vec![0, 2, 0, 2]),
            },
            Channel {
                id: 4,
                label: "µ".into(),
                requested: None,
                applied: None,
                samples: Samples::Volts(vec![2.; 4]),
            },
        ],
    )
    .unwrap()
}

#[test]
fn device_origin_replay_never_acquires_and_preserves_quality_and_exact_time() {
    let path = std::env::temp_dir().join(format!("isds-replay-{:x}", getrandom::u64().unwrap()));
    let frames = [
        fixture(
            41,
            Continuity::Unknown,
            Some(Duration::from_nanos(999)),
            false,
        ),
        fixture(42, Continuity::Continuous, Some(Duration::MAX), true),
        fixture(43, Continuity::Breaks(vec![2]), None, true),
        fixture(44, Continuity::Continuous, None, false),
    ];
    let expected =
        isds_analysis::measure(&frames[1], 4, 0..4, isds_analysis::Clipping::Unknown).unwrap();
    let mut writer = isds_recording::Writer::begin(fs::File::create_new(&path).unwrap()).unwrap();
    for frame in &frames {
        writer.append(frame).unwrap();
    }
    drop(writer.finish().unwrap());
    let invoke = |options: &str| {
        let mut tokens = args("replay --input");
        tokens.push(path.to_str().unwrap().to_owned());
        tokens.extend(args(options));
        run(&tokens, || panic!("identify"), |_| panic!("capture"))
    };
    let inspect = |options: &str, status| {
        let v = check(invoke(&format!("{options} --json")), status);
        assert_eq!(v["command"], "replay");
        assert_eq!(v["source"], "replay");
        println!("replay {options} status={status} stderr=empty {v}");
        v
    };
    check_capture(&inspect("", 0)["result"]);
    check_adc(&inspect("--measure", 0)["result"]);
    let options = "--channel 4 --measure --frame 2 --json";
    match invoke(options).result.unwrap() {
        Output::Measured(frame, actual, _) => {
            assert_eq!(actual, expected);
            assert_eq!(frame, frames[1]);
        }
        _ => panic!("expected a measurement"),
    }
    check_flat(&check(invoke(options), 0)["result"]);
    for (n, reason) in [(1, "unknown_continuity"), (4, "unconfirmed_clock")] {
        let v = inspect(&format!("--measure --channel 4 --frame {n}"), 0);
        assert_eq!(v["result"]["measurement"]["pulse"]["unavailable"], reason);
    }
    let v = inspect("--frame 3", 0);
    assert_eq!(v["result"]["within"], json!({"breaks":[2]}));
    assert_eq!(
        v["result"].get("host_elapsed"),
        Some(&serde_json::Value::Null)
    );
    assert_eq!(
        inspect("--frame 3 --measure", 1)["error"]["code"],
        "measurement_failed"
    );
    assert_eq!(
        inspect("--simulate", 2)["error"]["code"],
        "invalid_arguments"
    );
    assert_eq!(
        inspect("--measure --channel 1", 3)["error"]["code"],
        "unsupported_settings"
    );
    let mut plain = Vec::new();
    assert_eq!(
        report(invoke(""), &mut plain, Vec::new()),
        ExitCode::SUCCESS
    );
    let text = String::from_utf8(plain).unwrap();
    assert!(text.contains("replay frame=1/4 origin=Device"));
    assert!(text.contains("index,CH9_adc_code,CH4_V\n0,0,2\n"));
    assert!(!text.contains('\x1b'));
    super::recovery::check_output_failures(|| invoke("--json"));
    fs::remove_file(path).unwrap();
}

fn check_capture(r: &serde_json::Value) {
    assert_eq!(
        r["capture_id"],
        json!({"origin":"device","session":"18446744073709551615","number":"41"})
    );
    assert_eq!(r["frame"], "1");
    assert_eq!(r["frames"], "4");
    assert_eq!(r["format_version"], 1);
    assert_eq!(r["first_index"], 12);
    assert_eq!(r["host_elapsed"], json!({"seconds":"0","nanoseconds":999}));
    assert_eq!(r["host_elapsed_us"], 0);
    assert_eq!(r["preceding"], "discontinuity");
    assert_eq!(r["within"], "unknown");
    assert_eq!(r["channels"][0]["samples"], json!([0, 2, 0, 2]));
    assert_eq!(r["channels"][0]["label"], "\x1b[31m\n");
    assert_eq!(r["channels"][1]["label"], "µ");
}

fn check_adc(r: &serde_json::Value) {
    assert_eq!(r["channel"]["id"], 9);
    let m = &r["measurement"];
    assert_eq!(m["statistics"]["mean"], 1.);
    assert_eq!(m["statistics"]["unit"], "adc_code");
    assert_eq!(m["statistics"]["peak_to_peak"], 2.);
    assert!((m["statistics"]["rms"].as_f64().unwrap() - 2f64.sqrt()).abs() < 1e-9);
    assert_eq!(m["pulse"]["unavailable"], "raw_codes");
    assert_eq!(
        m["quality"],
        json!({"continuity_unknown":true,"clock_unconfirmed":true,"clipping":"unknown","rail_hit":true})
    );
}

fn check_flat(r: &serde_json::Value) {
    assert_eq!(
        r["host_elapsed"],
        json!({"seconds":"18446744073709551615","nanoseconds":999999999})
    );
    assert_eq!(r.get("host_elapsed_us"), Some(&serde_json::Value::Null));
    assert_eq!(r["measurement"]["pulse"]["unavailable"], "flat");
}
