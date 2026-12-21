//! Offline slow-reader exercise. A failed invariant exits nonzero.
use isds_acquisition::{
    Boundary, Continuity, Delivery, Origin, Samples, Settings, Simulator, Stream, StreamStats,
};
use std::{
    env, thread,
    time::{Duration, Instant},
};

const SETTINGS: Settings = Settings {
    rate_hz: 1_000_000,
    samples_per_channel: 16_384,
};
const READER: Duration = Duration::from_millis(100);
const REPORT: Duration = Duration::from_secs(5);
const LIMIT: Duration = Duration::from_millis(500);

fn duration() -> Duration {
    let mut args = env::args().skip(1);
    let seconds = match (args.next().as_deref(), args.next(), args.next()) {
        (Some("--seconds"), Some(value), None) => value.parse::<u32>().ok(),
        _ => None,
    };
    let Some(seconds @ 1..) = seconds else {
        eprintln!("usage: stream_soak --seconds POSITIVE_INTEGER");
        std::process::exit(2);
    };
    Duration::from_secs(seconds.into())
}

fn check_frame(delivery: &Delivery, session: u64, previous: u64, run_base: u64) -> u64 {
    let frame = &delivery.frame;
    let meta = frame.metadata();
    let number = meta.id.number;
    assert_eq!(meta.id.origin, Origin::Simulated);
    assert_eq!(meta.id.session, session);
    assert!(number > previous && number > run_base);
    assert_eq!(delivery.skipped, number - previous - 1);
    assert_eq!(meta.requested, SETTINGS);
    assert_eq!(meta.applied, Some(SETTINGS));
    let offset = number - run_base - 1;
    assert_eq!(meta.first_index, Some(offset * 16_384));
    let expected = match (offset, run_base) {
        (0, 0) => Boundary::First,
        (0, _) => Boundary::Discontinuity,
        _ => Boundary::Continuous,
    };
    assert_eq!(meta.preceding, expected);
    assert_eq!(meta.within, Continuity::Continuous);
    assert_eq!(frame.channels().len(), 2);
    for (channel, id) in frame.channels().iter().zip([1, 2]) {
        assert_eq!(channel.id, id);
        let Samples::Volts(samples) = &channel.samples else {
            panic!("expected volts")
        };
        assert_eq!((samples.len(), samples.capacity()), (16_384, 16_384));
    }
    number
}

#[derive(Default)]
struct Reader {
    last: u64,
    taken: u64,
    skipped: u64,
    max_delay: Duration,
}

impl Reader {
    fn report(&self, label: &str, elapsed: Duration, stats: StreamStats) {
        println!(
            "{label} elapsed_s={:.6} last_id={} skipped={} max_reader_delay_us={} {stats:?}",
            elapsed.as_secs_f64(),
            self.last,
            self.skipped,
            self.max_delay.as_micros()
        );
        assert_eq!(stats.taken, self.taken);
        assert_eq!(
            stats.produced,
            stats.taken + stats.overwritten + stats.cleared + u64::from(stats.pending)
        );
        assert_eq!(
            self.skipped + (stats.produced - self.last),
            stats.overwritten + stats.cleared + u64::from(stats.pending)
        );
        assert_eq!((stats.boundary_gaps, stats.internal_breaks), (0, 0));
        assert_eq!((stats.unknown_boundaries, stats.unknown_interiors), (0, 0));
        assert_eq!((stats.timeouts, stats.other_errors), (0, 0));
        assert_eq!(stats.terminal, None);
    }
}

fn read_slowly(stream: &mut Stream, session: u64, start: Instant, length: Duration) -> Reader {
    let end = start + length;
    let mut reader = Reader::default();
    let mut previous = StreamStats::default();
    let mut report = start + REPORT;
    let mut next = start + READER;
    loop {
        thread::sleep(next.min(end).saturating_duration_since(Instant::now()));
        let now = Instant::now();
        if now >= end {
            break;
        }
        reader.max_delay = reader.max_delay.max(now.saturating_duration_since(next));
        if let Some(delivery) = stream.take().unwrap() {
            reader.last = check_frame(&delivery, session, reader.last, 0);
            reader.taken += 1;
            reader.skipped += delivery.skipped;
        }
        if now >= report {
            let stats = stream.stats();
            reader.report("progress", now - start, stats);
            assert!(stats.taken > previous.taken && stats.produced > previous.produced);
            previous = stats;
            report += REPORT;
        }
        next += READER;
        if next <= now {
            next = now + READER;
        }
    }
    assert!(reader.taken > previous.taken);
    reader
}

fn wait_pending(stream: &Stream) {
    let start = Instant::now();
    while !stream.stats().pending {
        assert!(start.elapsed() < LIMIT, "no frame: {:?}", stream.stats());
        thread::sleep(Duration::from_millis(1));
    }
}

fn main() {
    let length = duration();
    let session = u64::from(std::process::id());
    println!(
        "simulator pid/session={session} duration={length:?} channels=2 requested={SETTINGS:?} reader={READER:?}"
    );
    let mut stream = Stream::new(Simulator::new(session)).unwrap();
    stream.start(SETTINGS).unwrap();
    let start = Instant::now();
    let reader = read_slowly(&mut stream, session, start, length);
    wait_pending(&stream);
    let before = stream.stats();
    let stop = Instant::now();
    stream.stop().unwrap();
    let latency = stop.elapsed();
    let elapsed = stop - start;
    let after = stream.stats();
    reader.report("pre_stop", elapsed, before);
    reader.report("post_stop", elapsed, after);
    let fps = after.produced as f64 / elapsed.as_secs_f64();
    println!(
        "frames_s={fps:.4} produced_sa_s_ch={:.3} taken_sa_s_ch={:.3} stop_us={}",
        fps * 16_384.,
        after.taken as f64 * 16_384. / elapsed.as_secs_f64(),
        latency.as_micros()
    );
    assert!(elapsed >= length && latency < LIMIT);
    assert!(before.pending && before.running && !after.running && !after.pending);
    assert!(after.overwritten > 0 && after.cleared == 1);

    stream.start(SETTINGS).unwrap();
    wait_pending(&stream);
    let restart = stream.take().unwrap().unwrap();
    let id = check_frame(&restart, session, reader.last, after.produced);
    stream.stop().unwrap();
    println!(
        "restart={:?} final={:?}",
        restart.frame.metadata(),
        stream.stats()
    );
    assert_eq!(id, after.produced + 1);
    assert_eq!(stream.stats().boundary_gaps, 1);
}
