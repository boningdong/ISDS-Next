use super::*;
use isds_acquisition::{Stream, StreamError};
use std::{sync::mpsc, time::Instant};

const LIMIT: Duration = Duration::from_secs(3);

fn wait_until(mut ready: impl FnMut() -> bool) {
    let end = Instant::now() + LIMIT;
    while !ready() {
        assert!(
            Instant::now() < end,
            "stream did not reach the expected boundary"
        );
        std::thread::yield_now();
    }
}

#[test]
fn stream_retires_unread_and_in_flight_pulls_before_success_reply() {
    let (entered, events) = mpsc::channel();
    let (resume, gate) = mpsc::channel();
    let mut previous = 0;
    let source = Scripted::new(10, move |generation, number| {
        // Hold an old pull while staging B. Hold the first new pull until
        // the reader has inspected the slot after the command reply.
        if (generation == 1 && number == 2) || (generation > 1 && generation != previous) {
            entered.send((generation, number)).unwrap();
            gate.recv_timeout(LIMIT).unwrap();
        }
        previous = generation;
        match generation {
            1 => (capture([A, A]), Ok(())),
            2 => (capture([B, A]), Ok(())),
            3 => (capture([A, B]), Ok(())),
            4 => (capture([B, B]), Err(Error::Usb)),
            _ => panic!("unexpected generation"),
        }
    });
    let staging = source.staging.clone();
    let mut stream = Stream::new(source).unwrap();
    let staged =
        |pair, stream: &mut Stream| staging.submit(requests(pair), || stream.configure(preset()));
    assert_eq!(
        staged([B, B], &mut stream),
        Err(StreamError::Source(SourceError::Stopped))
    );
    assert!(staging.empty());
    let zero = Settings {
        rate_hz: 0,
        ..preset()
    };
    assert_eq!(
        staging.submit(requests([B, B]), || stream.start(zero)),
        Err(StreamError::Source(SourceError::UnsupportedRate))
    );
    assert!(staging.empty());
    staging
        .submit(requests([A, A]), || stream.start(preset()))
        .unwrap();
    assert_eq!(events.recv_timeout(LIMIT).unwrap(), (1, 2));
    assert!(stream.stats().pending);
    staging
        .submit(requests([B, A]), || {
            resume.send(()).unwrap();
            stream.configure(preset())
        })
        .unwrap();
    let (generation, first_b) = events.recv_timeout(LIMIT).unwrap();
    assert_eq!(generation, 2);
    assert!(first_b >= 3);
    assert!(stream.take().unwrap().is_none());
    assert_eq!(stream.stats().cleared, 1);
    assert!(stream.stats().overwritten >= 1);
    resume.send(()).unwrap();
    wait_until(|| stream.stats().pending);
    let mut invalid = requests([B, B]);
    invalid[1].divisor = 0;
    assert_eq!(
        staging.submit(invalid, || stream.configure(preset())),
        Err(StreamError::Source(SourceError::InvalidCount))
    );
    assert!(staging.empty());
    assert!(stream.stats().running);
    let delivery = stream.take().unwrap().unwrap();
    let number = delivery.frame.metadata().id.number;
    assert!(number >= first_b);
    assert_eq!(delivery.skipped, number - 1);
    check_frame(&delivery.frame, [B, A], 10, number);

    wait_until(|| stream.stats().pending);
    stream.stop().unwrap();
    assert_eq!(stream.stats().cleared, 2);
    assert!(stream.take().unwrap().is_none());
    staging
        .submit(requests([A, B]), || stream.start(preset()))
        .unwrap();
    let (generation, restart) = events.recv_timeout(LIMIT).unwrap();
    assert_eq!(generation, 3);
    assert!(restart > number);
    assert!(stream.take().unwrap().is_none());
    resume.send(()).unwrap();
    wait_until(|| stream.stats().pending);
    let frame = stream.take().unwrap().unwrap().frame;
    assert!(frame.metadata().id.number >= restart);
    check_frame(&frame, [A, B], 10, frame.metadata().id.number);

    wait_until(|| stream.stats().pending);
    staged([B, B], &mut stream).unwrap();
    let (generation, failed) = events.recv_timeout(LIMIT).unwrap();
    assert_eq!(generation, 4);
    assert!(stream.take().unwrap().is_none());
    resume.send(()).unwrap();
    wait_until(|| stream.stats().terminal.is_some());
    assert_eq!(stream.stats().produced, failed - 1);
    assert_eq!(
        stream.take().unwrap_err(),
        StreamError::Source(SourceError::CaptureFailed)
    );
    assert_eq!(
        staged([A, A], &mut stream),
        Err(StreamError::Source(SourceError::CaptureFailed))
    );
    assert!(staging.empty());
}

// A consistency check against an independent stimulus, never a verification
// of applied state. Two rounded endpoints give at most one code of span error.
pub(super) fn consistent(frame: &Frame, session: u64, number: u64, ranges: [Range; 2]) -> bool {
    frame.metadata().id.session == session
        && frame.metadata().id.number == number
        && frame.channels().iter().enumerate().all(|(i, ch)| {
            let Data::AdcCodes(codes) = &ch.samples else {
                return false;
            };
            let (low, high) = codes.split_at(8192);
            let coarse = if ranges[i] == B { 1326 } else { 265 };
            let fine = if ranges[i] == Fine {
                [200, 220]
            } else {
                [400, 440]
            };
            let span = i32::from(high[0]) - i32::from(low[0]);
            low.iter().all(|&x| x == low[0])
                && high.iter().all(|&x| x == high[0])
                && (span * coarse - 102 * fine[i]).abs() <= coarse
        })
}

#[test]
fn stale_relabelled_wrong_channel_and_unsettled_responses_never_verify_a_change() {
    for i in 0..2 {
        let mut target = [A, A];
        target[i] = B;
        let mut source = Scripted::new(11, move |_, n| {
            let mut script = capture(target);
            let mut offset = 0;
            for step in &mut script.0 {
                if let Samples(chunk) = step {
                    for byte in chunk {
                        let channel = offset % 2;
                        let pair = offset / 2;
                        offset += 1;
                        if !(1028..17412).contains(&pair) {
                            continue;
                        }
                        let plateau = usize::from(pair >= 9220);
                        match n {
                            2 => *byte = expected(A, channel).3[plateau],
                            3 => *byte = expected(Fine, channel).3[plateau],
                            4 => *byte = expected(target[1 - channel], 1 - channel).3[plateau],
                            5 if pair == 1028 => *byte = 0,
                            6 => *byte = 128,
                            _ => {}
                        }
                    }
                }
            }
            (script, Ok(()))
        });
        source.change(requests(target)).unwrap();
        for n in 1..=6 {
            let frame = source.pull().unwrap();
            assert_eq!(consistent(&frame, 11, n, target), n == 1);
            assert!(!consistent(&frame, 11, n + 1, target));
            assert!(!consistent(&frame, 12, n, target));
            assert!(frame.metadata().applied.is_none());
            for (index, ch) in frame.channels().iter().enumerate() {
                assert_eq!(
                    ch.requested.as_ref().unwrap().gain,
                    expected(target[index], index).2
                );
                assert!(ch.applied.is_none());
            }
        }
    }
}
