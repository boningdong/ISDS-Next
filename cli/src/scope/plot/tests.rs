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
    draw(&mut screen, v, snap, &Area::new(v, 82, 2, 34));
    screen
}

fn dots(s: &Screen, rows: Range<usize>, lane: usize) -> Vec<usize> {
    (10..=76)
        .filter(|x| {
            rows.clone().any(|y| {
                let cell = s.cells[y * s.w + x];
                cell.fg == TRACE[lane] && ('\u{2801}'..='\u{28ff}').contains(&cell.ch)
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
            let y = [5, 19][lane];
            let actual = dots(&s, y..y + 1, lane);
            eprintln!(
                "time={} origin={origin} lane={lane} expected={expected:?} observed={actual:?}",
                v.time_us()
            );
            if let Some(x) = expected {
                assert!((actual[0] as f64 - x).abs() <= 1.);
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
        assert_eq!(dots(&s, rows, lane), [23]);
    }
    v.percent = 50;
    v.time = 4;
    let s = render(&v, &snap);
    let visible = dots(&s, 4..18, 0);
    assert_eq!((visible[0], *visible.last().unwrap()), (30, 56));
    v.cursors.percent = [0, 100];
    assert!(window(&v, &snap).difference(&v, &snap).is_none());
}
