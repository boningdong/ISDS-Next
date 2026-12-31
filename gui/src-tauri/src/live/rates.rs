//! Private packet corpus for the browser. No device factory or USB handles.
use super::*;
use crate::{Desktop, packet::Action};
use isds_device::{
    Error,
    protocol::{self, SampleTransport, Transport},
};
use isds_session::{attach_shared, fixture};
use serde_json::{Value, json};
use std::{fs, sync::mpsc, time::Duration};

mod window;

struct Wire {
    step: Option<usize>,
    reply: Vec<u8>,
    hz: u32,
    rate_sent: bool,
    captured: bool,
}

impl Transport for Wire {
    fn write(&mut self, b: &[u8], _: Duration) -> Result<usize, Error> {
        assert!(self.reply.is_empty());
        self.reply = match b {
            [255, 255, 255, 255, 255, 17, 34, 51, 68, 85] | [170] => b.to_vec(),
            [35, 81, 54, 26, 113] => vec![1, 2, 3, 4, 5],
            [35, 81, 54, 26, 113, 1, 2, 3, 4, 5] => {
                let mut d = vec![0; 299];
                d[0] = 8;
                d[17..30].copy_from_slice(b"ISDS205C(1.1)");
                d[36..39].fill(2);
                d[41] = 5;
                for (chunk, hz) in d[42..62].as_chunks_mut::<4>().0.iter_mut().zip([
                    1_000_000u32,
                    4_000_000,
                    8_000_000,
                    16_000_000,
                    48_000_000,
                ]) {
                    chunk.copy_from_slice(&hz.to_be_bytes());
                }
                d[62] = 8;
                d[64..68].copy_from_slice(&(-410i32).to_be_bytes());
                d[68..72].copy_from_slice(&610i32.to_be_bytes());
                d[72..77].copy_from_slice(&[2, 1, 9, 5, 46]);
                d[79] = 4;
                for (chunk, code) in d[80..160]
                    .as_chunks_mut::<10>()
                    .0
                    .iter_mut()
                    .zip([110u16, 110, 211, 210, 512, 510, 1580, 1580])
                {
                    chunk[..2].copy_from_slice(&code.to_be_bytes());
                }
                d[86..90].copy_from_slice(&(-15i32).to_be_bytes());
                d[96..100].copy_from_slice(&27i32.to_be_bytes());
                d
            }
            [2, 255, 8, 4, 0, 0, 0, hz @ ..] => {
                assert!(!self.rate_sent);
                assert_eq!(hz, self.hz.to_le_bytes());
                self.rate_sent = true;
                vec![2, 255, 8, 1]
            }
            [2, 255, 2, 0, 72, 0, 0, 0] if self.rate_sent => vec![],
            [2, ch, cmd @ (18 | 1 | 6 | 4 | 25 | 16), ..] => vec![2, *ch, *cmd, 1],
            _ => panic!("unexpected command {b:?}"),
        };
        Ok(b.len())
    }
    fn read(&mut self, b: &mut [u8], _: Duration) -> Result<usize, Error> {
        let n = b.len().min(self.reply.len()).min(64);
        assert_ne!(n, 0);
        b[..n].copy_from_slice(&self.reply[..n]);
        self.reply.drain(..n);
        Ok(n)
    }
}

impl SampleTransport for Wire {
    fn samples(&mut self, b: &mut [u8], _: Duration) -> Result<usize, Error> {
        assert!(self.rate_sent && !self.captured);
        self.captured = true;
        for (i, p) in b[..36864].as_chunks_mut::<2>().0.iter_mut().enumerate() {
            // Four cycles, rising at the centre of the retained frame.
            let high = self
                .step
                .map_or_else(|| (i + 4096 - 1028) % 4096 < 2048, |k| i >= 1028 + k);
            p.copy_from_slice(if high { &[150, 65] } else { &[60, 130] });
        }
        Ok(36864)
    }
}

fn save(name: &str, bytes: impl AsRef<[u8]>) {
    let path = std::env::home_dir().unwrap().join(name);
    assert!(!path.exists());
    fs::write(path, bytes).unwrap();
}

fn poll(d: &mut Desktop, name: &str, time: u32, spectrum: bool) -> Value {
    let view = json!({"width":1280,"time_us":time,"pan":0,"level":0.5,"source":1,"falling":false,"mode":0,"spectrum":spectrum});
    let packet = d.poll(serde_json::from_value(view).unwrap()).unwrap();
    let n = u32::from_le_bytes(packet[..4].try_into().unwrap()) as usize;
    let h: Value = serde_json::from_slice(&packet[4..4 + n]).unwrap();
    if spectrum {
        // The overview precedes the first channel spectrum. The fixture has
        // four cycles per frame, so the largest non-DC component is bin four.
        let count = |pos| u32::from_le_bytes(packet[pos..pos + 4].try_into().unwrap()) as usize;
        let pos = 8 + n + 8 * count(4 + n);
        let bins = count(pos);
        let peak = (1..bins).max_by_key(|i| count(pos + 8 + i * 8)).unwrap();
        assert_eq!(peak, 4);
    }
    if !name.is_empty() {
        println!(
            "{name} {} {} {} {} {}",
            h["basis"], h["rate"], h["frame"]["number"], h["frame"]["rate"], h["skipped"]
        );
        save(&format!("{name}.bin"), packet);
    }
    h
}

fn action(d: &mut Desktop, name: &str, a: Value) {
    d.action(serde_json::from_value(a.clone()).unwrap())
        .unwrap();
    save(&format!("{name}.json"), a.to_string());
}

#[test]
#[ignore = "requires an unused marked private test home"]
fn physical_rate_packets() {
    authorize(Source::Simulator).unwrap();
    let home = std::env::home_dir().unwrap();
    assert!(!home.join(".isds").exists());
    let (go, permit) = mpsc::channel();
    let (entered, next) = mpsc::channel();
    let (host, client) = fixture::raw(initial(Source::Device), move |s| {
        entered.send(s.rate_hz).unwrap();
        if permit.recv_timeout(Duration::from_secs(5)) != Ok(true) {
            return Err(Error::Timeout);
        }
        let mut wire = Wire {
            step: None,
            reply: vec![],
            hz: s.rate_hz,
            rate_sent: false,
            captured: false,
        };
        let raw = protocol::capture(&mut wire, s)?;
        assert!(wire.captured && wire.reply.is_empty());
        Ok(raw)
    })
    .unwrap();
    assert!(host.is_some());
    let mut d = Desktop {
        live: Some(Live::from_session(host, client).unwrap()),
        ..Default::default()
    };
    d.library.directory = Some(home.clone());
    save("bootstrap.json", d.bootstrap().to_string());
    let wait = |mhz| {
        assert_eq!(
            next.recv_timeout(Duration::from_secs(3)).unwrap(),
            mhz * 1_000_000u32
        )
    };
    wait(1);
    let step = |mhz| {
        go.send(true).unwrap();
        wait(mhz)
    };
    step(1);
    let mut h = poll(&mut d, "start", 200, false);
    assert_eq!(
        h["rates"],
        json!([1000000, 4000000, 8000000, 16000000, 48000000])
    );
    let first = h["basis"].clone();
    assert!(
        serde_json::from_value::<Action>(json!({"op":"rate","basis":first,"rate":4294967296u64}))
            .is_err()
    );
    assert!(
        d.action(Action::Rate {
            basis: first.as_str().unwrap().into(),
            rate: 2_000_000
        })
        .is_err()
    );
    d.action(Action::Record).unwrap();
    assert!(d.library.recording());
    for (i, mhz) in [4, 8, 16, 48, 1, 48, 1].into_iter().enumerate() {
        if i >= 5 {
            action(&mut d, &format!("pause{i}"), json!({"op":"pause"}));
            poll(&mut d, &format!("paused{i}"), 200, false);
        }
        let hz = mhz * 1_000_000u32;
        action(
            &mut d,
            &format!("rate{i}"),
            json!({"op":"rate","basis":h["basis"],"rate":hz}),
        );
        let pending = poll(&mut d, &format!("pending{i}"), 200, false);
        assert_eq!(pending["pending"], true);
        assert!(
            d.action(Action::Rate {
                basis: pending["basis"].as_str().unwrap().into(),
                rate: hz
            })
            .is_err()
        );
        assert!(
            d.action(Action::Rate {
                basis: first.as_str().unwrap().into(),
                rate: hz
            })
            .is_err()
        );
        step(mhz);
        let old = poll(&mut d, &format!("old{i}"), 200, false);
        assert_eq!(old["pending"], false);
        assert_eq!(old["awaiting"], true);
        assert_eq!(old["frame"]["number"], h["frame"]["number"]);
        step(mhz);
        if i >= 5 {
            let held = poll(&mut d, &format!("held{i}"), 200, false);
            assert_eq!(held["frame"]["rate"], h["frame"]["rate"]);
            assert_eq!(held["previous"], true);
            assert_eq!(held["awaiting"], false);
            action(&mut d, &format!("resume{i}"), json!({"op":"resume"}));
        }
        h = poll(&mut d, &format!("shown{i}"), 200, false);
        let f = &h["frame"];
        assert_eq!(f["rate"].as_f64(), Some(f64::from(hz)));
        assert_eq!(f["continuity"], "Unknown");
        assert_eq!(f["unknown"], true);
        assert_eq!(f["estimated"], true);
        assert_eq!(f["hit"], true);
        let shown = d.live.as_ref().unwrap().frame.as_ref().unwrap();
        assert_eq!(shown.event.unwrap().index, 8192);
        assert_eq!(shown.frame.metadata().applied, None);
        assert_eq!(shown.frame.metadata().first_index, None);
        assert!((f["values"][0][1].as_f64().unwrap() - f64::from(hz) / 4096.).abs() < 1e-6);
        let fft = poll(&mut d, "", 200, true);
        let bin = f64::from(hz) / 16384.;
        assert_eq!(
            fft["frame"]["frequency"].as_f64(),
            Some((20000. / bin).floor() * bin)
        );
        for time in [20, 50, 100, 500, 1000, 2000, 1000000] {
            let frame = &poll(&mut d, &format!("shown{i}-{time}"), time, false)["frame"];
            assert!((frame["span"].as_f64().unwrap() - f64::from(time) * 10.).abs() < 1e-8);
            if time >= 2000 {
                assert_eq!(frame["history"]["receipt"], true);
                assert!(
                    (frame["history"]["duration"].as_f64().unwrap() - 16384. / f64::from(mhz))
                        .abs()
                        < 1e-6
                );
            }
        }
    }
    assert_eq!(h["skipped"], "2");
    d.action(Action::Record).unwrap();
    let start = Instant::now();
    while d.library.recording() {
        poll(&mut d, "", 200, false);
        assert!(start.elapsed() < Duration::from_secs(3));
        std::thread::yield_now();
    }
    let file = d.library.saved[0].capture.path.clone();
    let mut reader = isds_recording::Reader::open(fs::File::open(&file).unwrap()).unwrap();
    let mut ids = vec![];
    while let Some(frame) = reader.next_frame().unwrap() {
        let id = frame.metadata().id;
        assert_eq!(
            frame,
            d.live.as_mut().unwrap().client.exact(id).unwrap().frame
        );
        ids.push(frame.metadata().requested.rate_hz);
    }
    println!("recorded {ids:?}");
    let mut ai = attach_shared(Source::Device, Role::Ai).unwrap();
    let basis = ai.inspect().unwrap();
    ai.claim(&basis).unwrap();
    d.action(Action::Pause).unwrap();
    let crowded = poll(&mut d, "crowded", 200, false);
    action(
        &mut d,
        "reclaim",
        json!({"op":"reclaim","basis":crowded["basis"]}),
    );
    poll(&mut d, "reclaimed", 200, false);
    drop(ai);
    d.open(std::path::Path::new(&file)).unwrap();
    poll(&mut d, "", 200, false);
    for mhz in [48, 1] {
        let number = ids.iter().position(|r| *r == mhz * 1_000_000u32).unwrap() + 1;
        d.action(Action::Seek {
            number: number as u64,
        })
        .unwrap();
        let replay = poll(&mut d, &format!("replay{mhz}"), 200, false);
        assert_eq!(replay["rate"], mhz * 1_000_000u32);
        assert_eq!(replay["frame"]["raw"], json!([true, true]));
    }
    d.action(Action::Live).unwrap();
    let live = d.live.as_mut().unwrap();
    let basis = live.basis();
    live.change(&basis, Some(1_000_000)).unwrap();
    d.action(Action::Record).unwrap();
    assert!(!d.library.recording());
    assert_eq!(
        d.library.failure.as_ref().unwrap().code,
        "recording_incomplete"
    );
    step(1);
    let same = poll(&mut d, "", 200, false);
    assert_eq!(same["previous"], true);
    assert_eq!(same["awaiting"], true);
    step(1);
    d.action(Action::Resume).unwrap();
    let same = poll(&mut d, "", 200, false);
    assert_eq!(same["previous"], false);
    assert_eq!(same["awaiting"], false);
    d.action(Action::Record).unwrap();
    step(1);
    go.send(false).unwrap();
    let start = Instant::now();
    while d.live.as_mut().unwrap().client.inspect().unwrap().fault == isds_session::Fault::Running {
        assert!(start.elapsed() < Duration::from_secs(3));
    }
    assert!(d.live.as_mut().unwrap().refresh(TRIGGER, false).is_err());
    assert!(d.close().is_err());
    assert_eq!(d.library.saved.len(), 1);
    let (host, client) =
        fixture::raw(initial(Source::Device), |_| Err(Error::Disconnected)).unwrap();
    assert_eq!(client.identity().source, Source::Device);
    drop(client);
    host.unwrap().shutdown().unwrap();
}
