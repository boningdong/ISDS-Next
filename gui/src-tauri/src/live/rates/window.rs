//! Drive the production viewport with individual, externally clocked test pulls.
use super::*;

struct Bench {
    desktop: Desktop,
    go: mpsc::Sender<Option<usize>>,
    next: mpsc::Receiver<u32>,
}

impl Bench {
    fn new() -> Self {
        authorize(Source::Simulator).unwrap();
        let home = std::env::home_dir().unwrap();
        assert!(!home.join(".isds").exists());
        let (go, permit) = mpsc::channel();
        let (entered, next) = mpsc::channel();
        let (host, client) = fixture::raw(initial(Source::Device), move |s| {
            entered.send(s.rate_hz).unwrap();
            let step = permit
                .recv_timeout(Duration::from_secs(60))
                .map_err(|_| Error::Timeout)?;
            let mut wire = Wire {
                reply: vec![],
                hz: s.rate_hz,
                rate_sent: false,
                captured: false,
                step,
            };
            protocol::capture(&mut wire, s)
        })
        .unwrap();
        assert!(host.is_some());
        let mut desktop = Desktop {
            live: Some(Live::from_session(host, client).unwrap()),
            ..Default::default()
        };
        desktop.library.directory = Some(home);
        assert_eq!(
            next.recv_timeout(Duration::from_secs(3)).unwrap(),
            1_000_000
        );
        Self { desktop, go, next }
    }
    fn step(&self, edge: Option<usize>) -> u32 {
        self.go.send(edge).unwrap();
        self.next.recv_timeout(Duration::from_secs(3)).unwrap()
    }
    fn inspect(&mut self, edge: Option<usize>, mode: u8, source: u8, falling: bool) -> Value {
        self.step(edge);
        let view = json!({"width":390,"time_us":200,"pan":0,"level":0.5,"source":source,"falling":falling,"mode":mode,"spectrum":false});
        let bytes = self
            .desktop
            .poll(serde_json::from_value(view).unwrap())
            .unwrap();
        let n = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let h: Value = serde_json::from_slice(&bytes[4..4 + n]).unwrap();
        let frame = self.desktop.live.as_ref().unwrap().frame.as_ref();
        println!(
            "edge={edge:?} mode={mode} channel={source} falling={falling} status={} shown={} first={:?} event={:?}",
            h["status"],
            h["frame"]["number"],
            frame.and_then(|s| s.first),
            frame.and_then(|s| s.event).map(|e| e.index)
        );
        h
    }
}

#[test]
#[ignore = "requires a fresh marked home"]
fn window_decisions() {
    let mut bench = Bench::new();
    for edge in [16384, 0] {
        let h = bench.inspect(Some(edge), 1, 1, false);
        assert_eq!(h["status"], "Waiting for trigger");
        assert!(h["frame"].is_null());
    }
    let miss = bench.inspect(Some(7000), 0, 1, true);
    assert_eq!(miss["frame"]["hit"], false);
    assert_eq!(miss["frame"]["captureStart"], -8192.);
    let history = poll(&mut bench.desktop, "", 1000000, false);
    let wait = bench.inspect(Some(7000), 2, 2, false);
    assert_eq!(wait["status"], "Waiting for trigger");
    assert_eq!(wait["frame"], miss["frame"]);
    assert_eq!(
        poll(&mut bench.desktop, "", 1000000, false)["frame"],
        history["frame"]
    );
    let single = bench.inspect(Some(7000), 2, 2, true);
    assert_eq!(single["status"], "Single");
    assert_eq!(single["frame"]["captureStart"], -7000.);
    let hit = poll(&mut bench.desktop, "", 1000000, false);
    let held = bench.inspect(Some(1), 0, 1, false);
    assert_eq!(single["frame"], held["frame"]);
    assert_eq!(
        poll(&mut bench.desktop, "", 1000000, false)["frame"],
        hit["frame"]
    );
    bench.desktop.action(Action::Resume).unwrap();
    let wait = bench.inspect(Some(0), 2, 1, false);
    assert_eq!(wait["frame"], held["frame"]);
    assert_eq!(wait["status"], "Waiting for trigger");
    let rearmed = bench.inspect(None, 2, 1, false);
    assert_eq!(rearmed["status"], "Single");
    let shown = bench.desktop.live.as_ref().unwrap().frame.as_ref().unwrap();
    assert_eq!(shown.first, Some(4096));
    assert_eq!(shown.event.unwrap().index, 8192);
    drop(bench.go);
    let _ = bench.desktop.close();
}

#[test]
#[ignore = "requires marked home and tests/window.mjs over pipes"]
fn window_bridge() {
    use std::io::{self, BufRead};
    let mut bench = Bench::new();
    for line in io::stdin().lock().lines() {
        let msg: Value = serde_json::from_str(&line.unwrap()).unwrap();
        let d = &mut bench.desktop;
        let reply = match msg["cmd"].as_str().unwrap() {
            "bootstrap" => d.bootstrap(),
            "step" => json!(bench.step(serde_json::from_value(msg["edge"].clone()).unwrap())),
            "action" => {
                d.action(serde_json::from_value(msg["action"].clone()).unwrap())
                    .unwrap();
                d.session()
            }
            "poll" => {
                let bytes = d
                    .poll(serde_json::from_value(msg["view"].clone()).unwrap())
                    .unwrap();
                let frame = match &d.player {
                    Some(player) => player.snapshot.as_ref(),
                    None => d.live.as_ref().unwrap().frame.as_ref(),
                };
                json!({"bytes":bytes,"first":frame.and_then(|s|s.first),"event":frame.and_then(|s|s.event).map(|e|e.index)})
            }
            _ => panic!("unexpected request"),
        };
        println!("reply {reply}");
    }
    drop(bench.go);
    let _ = bench.desktop.close();
}
