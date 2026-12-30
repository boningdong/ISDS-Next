use super::*;
use isds_acquisition::{Frame, Settings, Simulator, Source};

fn pulses(rate_hz: u32, n: usize) -> Snapshot {
    let mut source = Simulator::new(234);
    source
        .start(Settings {
            rate_hz: 1_000_000,
            samples_per_channel: n,
        })
        .unwrap();
    let frame = source.pull().unwrap();
    let mut meta = frame.metadata().clone();
    meta.applied = Some(Settings {
        rate_hz,
        samples_per_channel: n,
    });
    meta.id.number = 38;
    let mut channels = frame.channels().to_vec();
    channels.reverse();
    for ch in &mut channels {
        let mut values = vec![0.; n];
        values[n / 2 + usize::from(ch.id)] = 3.;
        ch.samples = Samples::Volts(values);
    }
    Snapshot::recorded(Frame::new(meta, channels).unwrap())
}

fn render(v: &View, snap: &Snapshot) -> Screen {
    let mut screen = Screen::new((120, 36));
    draw(&mut screen, v, snap, &Area::new(v, 84, 2, 34));
    screen
}

fn dots(s: &Screen, rows: Range<usize>, lane: usize) -> Vec<usize> {
    (12..=78)
        .filter(|x| {
            rows.clone().any(|y| {
                let cell = &s.buffer.content[y * s.w + x];
                cell.fg == crate::scope::cells::rgb(TRACE[lane])
                    && ('\u{2801}'..='\u{28ff}').contains(&cell.symbol().chars().next().unwrap())
            })
        })
        .collect()
}

#[test]
fn sparse_edges_follow_physical_sample_times_under_zoom_and_origin_changes() {
    let snap = pulses(5000, 101);
    let mut v = View::default();
    v.cursors.visible = true;
    for (time, origin, edges) in [
        (1, 50, [Some(56.2), Some(69.4)]),
        (1, 30, [Some(43.), Some(56.2)]),
        (1, 80, [Some(76.), None]),
        (0, 50, [Some(69.4), None]),
        (2, 50, [Some(49.6), Some(56.2)]),
    ] {
        v.time = time;
        v.percent = origin;
        let s = render(&v, &snap);
        for (lane, expected) in edges.into_iter().enumerate() {
            let y = [5, 20][lane];
            let actual = dots(&s, y..y + 1, lane);
            eprintln!(
                "time={} origin={origin} lane={lane} expected={expected:?} observed={actual:?}",
                v.time_us()
            );
            if let Some(x) = expected {
                assert!((actual[0] as f64 - (x + 2.)).abs() <= 1.);
            } else {
                assert!(actual.is_empty());
            }
        }
    }
    v.time = 1;
    v.cursors.percent = [30, 50];
    let d = window(&v, &snap).difference(&v, &snap).unwrap();
    assert_eq!((d.a, d.b), (49, 50));
}

#[test]
fn fractional_spans_keep_the_midpoint_and_leave_missing_margins_blank() {
    let snap = pulses(1000, 5);
    let mut v = View::default();
    v.cursors.visible = true;
    v.percent = 20;
    v.time = 0;
    let s = render(&v, &snap);
    for (lane, rows) in [4..18, 18..33].into_iter().enumerate() {
        assert_eq!(dots(&s, rows, lane), [25]);
    }
    v.percent = 50;
    v.time = 4;
    let s = render(&v, &snap);
    let visible = dots(&s, 4..18, 0);
    assert_eq!((visible[0], *visible.last().unwrap()), (32, 58));
    v.cursors.percent = [0, 100];
    assert!(window(&v, &snap).difference(&v, &snap).is_none());
}

fn raw_edges(n: usize, hz: u32) -> Frame {
    let snap = pulses(hz, n);
    let mut meta = snap.frame.metadata().clone();
    meta.requested = Settings {
        rate_hz: hz,
        samples_per_channel: n,
    };
    meta.applied = None;
    meta.id.origin = isds_acquisition::Origin::Device;
    meta.first_index = None;
    meta.within = isds_acquisition::Continuity::Unknown;
    let mut channels = snap.frame.channels().to_vec();
    for channel in &mut channels {
        let mut codes = vec![0; n];
        codes[n / 2 + usize::from(channel.id) * 10] = 255;
        channel.samples = Samples::AdcCodes(codes);
    }
    Frame::new(meta, channels).unwrap()
}

#[test]
fn raw_edges_and_cursors_use_indices_even_at_unrelated_requested_rates() {
    for (n, hz) in [
        (16_384, 1_000_000),
        (101, 1_000),
        (101, 48_000_000),
        (100, 5_000),
    ] {
        let mut v = View::default();
        v.cursors.visible = true;
        if n == 16_384 {
            v.device = true;
            v.accept(raw_edges(n, hz)).unwrap();
            v.accept(raw_edges(n, hz)).unwrap();
        } else {
            let path =
                std::env::temp_dir().join(format!("raw-axis-{:x}.isds", getrandom::u64().unwrap()));
            let mut writer =
                isds_recording::Writer::begin(std::fs::File::create_new(&path).unwrap()).unwrap();
            writer.append(&raw_edges(n, hz)).unwrap();
            writer.finish().unwrap();
            v.open_offline(path.display().to_string()).unwrap();
            while v.advance_playback().unwrap() {}
            std::fs::remove_file(path).unwrap();
        }
        for history in [false, true] {
            if history {
                if v.offline {
                    break;
                }
                v.browse(-1);
            }
            for (zoom, origin, x1, x2, step) in
                [(0, 50, 49, 56, 10), (0, 30, 36, 43, 10), (1, 30, 31, 33, 2)]
            {
                v.time = zoom;
                v.percent = origin;
                v.cursors.percent = [origin, origin + step];
                let snap = v.snapshot().unwrap();
                let screen = render(&v, snap);
                for (lane, (row, expected)) in [(4, x1), (19, x2)].into_iter().enumerate() {
                    let actual = dots(&screen, row..row + 1, lane);
                    eprintln!(
                        "n={n} Hz request={hz} history={history} zoom={zoom} origin={origin} CH{} expected={expected} observed={actual:?}",
                        lane + 1
                    );
                    assert!(actual[0].abs_diff(expected + 2) <= 1);
                }
                assert_eq!(
                    window(&v, snap).codes(&v, snap),
                    Some((n / 2, n / 2 + 10, 255))
                );
                if n <= 101 && zoom == 1 {
                    v.cursors.percent = [0, 100];
                    assert!(
                        window(&v, v.snapshot().unwrap())
                            .codes(&v, v.snapshot().unwrap())
                            .is_none()
                    );
                    let visible = dots(&screen, 4..18, 0);
                    assert!(*visible.first().unwrap() > 12 && *visible.last().unwrap() < 78);
                }
            }
        }
    }
}
