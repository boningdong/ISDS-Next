#![cfg(feature = "offline-test")]
use isds_desktop::{
    Desktop,
    packet::{Action, Viewport},
};
use isds_session::{Role, Source, attach_shared};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

fn view(mode: u8, level: f64, spectrum: bool) -> Viewport {
    serde_json::from_value(json!({"width":1440,"time_us":200,"level":level,"source":1,"falling":false,"mode":mode,"spectrum":spectrum,"pan":0})).unwrap()
}
fn header(packet: &[u8]) -> Value {
    let size = u32::from_le_bytes(packet[..4].try_into().unwrap()) as usize;
    serde_json::from_slice(&packet[4..4 + size]).unwrap()
}
fn poll_until(d: &mut Desktop, mode: u8, level: f64, condition: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let data = header(&d.poll(view(mode, level, false)).unwrap());
        if condition(&data) {
            return data;
        }
        assert!(Instant::now() < deadline, "last state: {data}");
        std::thread::sleep(Duration::from_millis(10))
    }
}
fn desktop() -> Desktop {
    let mut app = Desktop::default();
    app.library.directory = Some(std::env::home_dir().unwrap().join("captures"));
    assert_eq!(app.connect(false).unwrap_err().code, "device_missing");
    app.connect(true).unwrap();
    app
}
#[test]
#[ignore = "requires private marked fixture home"]
fn shared_control_trigger_record_reopen() {
    let mut owner = desktop();
    assert_eq!(owner.session()["trigger"]["level"], 0.5);
    let mut attached = desktop();
    let initial = poll_until(&mut owner, 0, 0.5, |h| !h["frame"].is_null());
    assert_eq!(initial["owner"], true);
    let second = poll_until(&mut owner, 0, 0.5, |h| {
        h["frame"]["number"] != initial["frame"]["number"]
    });
    let received = |h: &Value| h["received"].as_str().unwrap().parse::<u64>().unwrap();
    assert!(received(&second) > received(&initial));
    assert_eq!(initial["frame"]["values"][0][0], 3.3);
    assert_eq!(initial["frame"]["values"][0][1], 2500.);
    let before = initial["basis"].as_str().unwrap().to_owned();
    assert!(
        owner
            .action(Action::Rate {
                basis: before.clone(),
                rate: 123
            })
            .is_err()
    );
    assert_eq!(
        header(&attached.poll(view(0, 0.5, false)).unwrap())["owner"],
        false
    );
    let mut ai = attach_shared(Source::Simulator, Role::Ai).unwrap();
    let basis = ai.inspect().unwrap();
    let grant = ai.claim(&basis).unwrap();
    let previous = owner.session()["generation"].as_u64().unwrap() as u32;
    assert_eq!(owner.bootstrap()["source"], "Simulated");
    assert_eq!(owner.check(previous).unwrap_err().code, "stale_session");
    assert!(
        owner
            .action(Action::Rate {
                basis: before,
                rate: 4_000_000
            })
            .is_err()
    );
    let current = header(&owner.poll(view(0, 0.5, false)).unwrap());
    assert_ne!(current["ai"], "0");
    owner
        .action(Action::Reclaim {
            basis: current["basis"].as_str().unwrap().into(),
        })
        .unwrap();
    assert!(ai.configure(&grant, grant.settings()).is_err());
    attached.close().unwrap();
    poll_until(&mut owner, 1, 8., |h| h["status"] == "Waiting for trigger");
    poll_until(&mut owner, 2, 10., |h| h["status"] == "Waiting for trigger");
    assert_eq!(
        owner.bootstrap()["trigger"],
        json!({"mode":2,"source":1,"level":10.,"falling":false})
    );
    let held = poll_until(&mut owner, 2, 0.5, |h| h["status"] == "Single");
    owner.action(Action::Record).unwrap();
    let edited = header(&owner.poll(view(0, 3., false)).unwrap());
    assert_eq!(edited["frame"]["trigger"]["mode"], 2);
    assert_eq!(owner.session()["trigger"]["mode"], 0);
    assert_eq!(owner.session()["recording"], true);
    assert_eq!(owner.bootstrap()["source"], "Simulated");
    assert!(owner.library.recording());
    std::thread::sleep(Duration::from_millis(250));
    let spectrum = header(&owner.poll(view(2, 0.5, true)).unwrap());
    assert_eq!(spectrum["frame"]["number"], held["frame"]["number"]);
    assert_eq!(received(&spectrum), received(&held));
    assert_eq!(spectrum["frame"]["frequency"], 20_000.);
    owner.action(Action::Record).unwrap();
    poll_until(&mut owner, 2, 0.5, |h| h["recording"] == false);
    let saved = &owner.library.saved[0];
    assert!(saved.frames > 1);
    let file = saved.capture.path.clone();
    let frames = saved.frames;
    owner.open(std::path::Path::new(&file)).unwrap();
    owner.action(Action::Live).unwrap();
    let restored = header(&owner.poll(view(2, 0.5, false)).unwrap());
    assert_eq!(restored["status"], "Single");
    assert_eq!(restored["frame"]["number"], held["frame"]["number"]);
    owner.close().unwrap();
    drop(ai);
    let mut offline = Desktop::default();
    offline.offline = true;
    assert_eq!(offline.connect(true).unwrap_err().code, "offline");
    assert_eq!(offline.connect(false).unwrap_err().code, "offline");
    offline.open(std::path::Path::new(&file)).unwrap();
    assert_eq!(offline.bootstrap()["player"], true);
    let first = poll_until(&mut offline, 0, 0.5, |h| h["player"]["index"] == 1);
    assert_eq!(first["frame"]["values"], initial["frame"]["values"]);
    offline.action(Action::Seek { number: frames }).unwrap();
    let last = poll_until(&mut offline, 0, 0.5, |h| h["player"]["index"] == frames);
    let number = |h: &Value| {
        h["frame"]["number"]
            .as_str()
            .unwrap()
            .parse::<u64>()
            .unwrap()
    };
    assert_eq!(number(&last) - number(&first) + 1, frames);
    assert!(offline.live.is_none());
    offline.close().unwrap();
    let truncated = std::env::home_dir().unwrap().join("truncated.isds");
    let mut bytes = std::fs::read(&file).unwrap();
    bytes.pop();
    std::fs::write(&truncated, bytes).unwrap();
    offline.open(&truncated).unwrap();
    let failed = poll_until(&mut offline, 0, 0.5, |h| h["failure"].is_string());
    assert_eq!(failed["status"], "Playback failed");
    assert!(failed["frame"].is_null());
    assert_eq!(failed["rate"], 0);
    assert!(offline.action(Action::Play).is_err());
    assert!(offline.action(Action::Seek { number: 1 }).is_err());
    offline.close().unwrap();
    desktop().close().unwrap();
    println!(
        "Host, attach, denied write, reclaim, Normal, Single, FFT, {frames} consecutive saved frames, standalone replay and reopen"
    );
}

fn require_recording(app: &mut Desktop, slow: bool, elapsed_ms: usize) {
    let packet = header(&app.poll(view(0, 0.5, false)).unwrap());
    assert_eq!(
        packet["recording"], true,
        "slow={slow} scheduled_ms={elapsed_ms} before stop: failure={:?} packet={packet}",
        app.library.failure
    );
}

#[test]
#[ignore = "requires marked fixture home; writes two ten-second recordings"]
fn sustained_hold() {
    for slow in [false, true] {
        let mut app = desktop();
        poll_until(&mut app, 0, 0.5, |h| h["frame"]["rate"] == 1_000_000.);
        app.action(Action::Pause).unwrap();
        app.action(Action::Record).unwrap();
        for tick in 1..=40 {
            std::thread::sleep(Duration::from_millis(250));
            if slow {
                require_recording(&mut app, slow, tick * 250);
            }
        }
        require_recording(&mut app, slow, 10_000);
        app.action(Action::Record).unwrap();
        let stopped = poll_until(&mut app, 0, 0.5, |h| h["recording"] == false);
        assert!(
            app.library.failure.is_none(),
            "slow={slow} after stop: failure={:?} packet={stopped}",
            app.library.failure
        );
        app.close().unwrap();
        let saved = &app.library.saved[0];
        let mut reader =
            isds_recording::Reader::open(std::fs::File::open(&saved.capture.path).unwrap())
                .unwrap();
        let mut count = 0;
        let mut last = None;
        while let Some(frame) = reader.next_frame().unwrap() {
            let id = frame.metadata().id;
            if let Some((session, n)) = last {
                assert_eq!((id.session, id.number), (session, n + 1));
            }
            last = Some((id.session, id.number));
            let isds_acquisition::Samples::Volts(samples) = &frame.channels()[0].samples else {
                panic!("expected simulator volts")
            };
            assert_eq!(samples.len(), 16000);
            assert!(
                samples
                    .iter()
                    .enumerate()
                    .all(|(i, v)| *v == if i % 400 < 160 { 3.3 } else { 0. })
            );
            count += 1;
        }
        assert_eq!(count, saved.frames);
        assert!(count > 1);
        println!("slow={slow} decoded {count} consecutive frames; every PWM sample verified");
    }
}

#[test]
#[ignore = "release workload in a private fixture home"]
fn matched_display() {
    for pass in 1..=2 {
        for mode in ["reader", "display", "record-stall"] {
            let mut app = desktop();
            let first = poll_until(&mut app, 0, 0.5, |h| !h["frame"].is_null());
            let first = first["frame"]["number"]
                .as_str()
                .unwrap()
                .parse::<u64>()
                .unwrap();
            let stall = mode == "record-stall";
            if stall {
                app.action(Action::Record).unwrap()
            }
            let mut latency = vec![];
            let mut bytes = 0;
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(30) {
                let tick = Instant::now();
                if mode == "reader" {
                    let live = app.live.as_mut().unwrap();
                    live.client.inspect().unwrap();
                    live.client.display(None).unwrap();
                } else {
                    let packet = app.poll(view(0, 0.5, false)).unwrap();
                    assert!(packet.len() < 600000);
                    bytes += packet.len();
                }
                latency.push(tick.elapsed().as_micros());
                let period = if stall && (10..15).contains(&start.elapsed().as_secs()) {
                    250
                } else {
                    33
                };
                std::thread::sleep(Duration::from_millis(period).saturating_sub(tick.elapsed()))
            }
            let state = app.live.as_mut().unwrap().client.inspect().unwrap();
            assert!(state.latest - state.oldest < 32);
            assert!(state.latest - app.live.as_ref().unwrap().last < 10 || mode == "reader");
            if stall {
                app.action(Action::Record).unwrap();
                poll_until(&mut app, 0, 0.5, |h| h["recording"] == false);
                assert_eq!(app.library.saved.len(), 1)
            }
            latency.sort_unstable();
            let end = Instant::now();
            app.close().unwrap();
            println!(
                "pass={pass} mode={mode} frames={} deliveries={} bytes={bytes} latency_us_median={} p95={} max={} shutdown_ms={} saved={}",
                state.latest - first,
                latency.len(),
                latency[latency.len() / 2],
                latency[latency.len() * 95 / 100],
                latency.last().unwrap(),
                end.elapsed().as_millis(),
                app.library.saved.first().map_or(0, |s| s.frames)
            )
        }
    }
}
