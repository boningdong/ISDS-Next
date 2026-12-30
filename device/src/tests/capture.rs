use crate::{CaptureSettings, Error, RawCapture, protocol, usb};
use std::collections::VecDeque;
use std::time::Duration;

enum Step {
    Out(Vec<u8>),
    In(Vec<u8>),
    Samples(Vec<u8>),
    Failure(Error),
    ShortWrite,
    WriteTimeout([u8; 8]),
}

use Step::*;

struct Script(VecDeque<Step>);

pub(crate) fn descriptor() -> Vec<u8> {
    let mut bytes = vec![0; 299];
    bytes[0] = 8;
    bytes[17..30].copy_from_slice(b"ISDS205C(1.1)");
    bytes[41] = 5;
    for (chunk, rate) in bytes[42..62].as_chunks_mut::<4>().0.iter_mut().zip([
        1_000_000u32,
        4_000_000,
        8_000_000,
        16_000_000,
        48_000_000,
    ]) {
        chunk.copy_from_slice(&rate.to_be_bytes());
    }
    bytes[72..77].copy_from_slice(&[2, 1, 9, 5, 46]);
    bytes[79] = 4;
    for (offset, code) in [
        (80, 110u16),
        (90, 110),
        (100, 211),
        (110, 210),
        (120, 512),
        (130, 510),
        (140, 1580),
        (150, 1580),
    ] {
        bytes[offset..offset + 2].copy_from_slice(&code.to_be_bytes());
    }
    bytes
}

fn pair(i: usize) -> [u8; 2] {
    match i {
        1027 | 17412 => [0, 0],
        1028 => [254, 1],
        17411 => [2, 253],
        _ => [i as u8, (i / 17) as u8],
    }
}

#[test]
fn each_wide_pull_binds_its_own_signed_channel_scales_or_stays_raw() {
    for (rate_hz, payload) in [
        (1_000_000, [0x40, 0x42, 0x0f, 0]),
        (4_000_000, [0, 9, 0x3d, 0]),
        (8_000_000, [0, 0x12, 0x7a, 0]),
        (16_000_000, [0, 0x24, 0xf4, 0]),
        (48_000_000, [0, 0x6c, 0xdc, 2]),
    ] {
        for n in 0..7 {
            let mut d = descriptor();
            d[36..39].copy_from_slice(&[2, 2, 2]);
            d[62] = 8;
            d[64..68].copy_from_slice(&(-410i32).to_be_bytes());
            d[68..72].copy_from_slice(&610i32.to_be_bytes());
            d[82..86].copy_from_slice(&1234i32.to_be_bytes());
            d[86..90].copy_from_slice(&(-15i32 - n).to_be_bytes());
            d[96..100].copy_from_slice(&(27i32 + n).to_be_bytes());
            match n {
                1 => d[80..160].rotate_left(20),
                2 => d[62] = 12,
                3 => d[36] = 0,
                4 => d[64..68].fill(0),
                5 => d[120..122].copy_from_slice(&211u16.to_be_bytes()),
                _ => {}
            }
            let mut script = Script::complete(4096);
            let Out(command) = &mut script.0[16] else {
                panic!()
            };
            command[7..].copy_from_slice(&payload);
            script.0.remove(5);
            for part in d.chunks(64).rev() {
                script.0.insert(5, In(part.to_vec()));
            }
            let raw = script
                .execute(
                    CaptureSettings {
                        rate_hz,
                        ..Default::default()
                    },
                    Ok(()),
                )
                .unwrap();
            assert_eq!(raw.settings.rate_hz, rate_hz);
            assert_eq!(
                raw.adc_codes,
                (1028..17412).flat_map(pair).collect::<Vec<_>>()
            );
            let frame = raw.into_frame(8, n as u64 + 1).unwrap();
            assert_eq!(frame.metadata().requested.rate_hz, rate_hz);
            assert_eq!(frame.metadata().applied, None);
            if (2..=5).contains(&n) {
                assert!(frame.scales().is_none());
                continue;
            }
            let scales = frame.scales().unwrap();
            for (scale, correction) in scales.into_iter().zip([-15 - n, 27 + n]) {
                for code in 0..=255u8 {
                    let mv = (-410 + 4 * i32::from(code)) * 1326 + 110 * correction;
                    for probe in [1., 10.] {
                        assert!(
                            (probe * scale.connector_v(code) - probe * f64::from(mv) / 110000.)
                                .abs()
                                < 1e-10
                        );
                    }
                }
            }
        }
    }
}

impl Script {
    fn handshake(bytes: Vec<u8>) -> Self {
        let sync = vec![255, 255, 255, 255, 255, 17, 34, 51, 68, 85];
        Self(VecDeque::from([
            Out(sync.clone()),
            In(sync),
            Out(vec![35, 81, 54, 26, 113]),
            In(vec![1, 2, 3, 4, 5]),
            Out(vec![35, 81, 54, 26, 113, 1, 2, 3, 4, 5]),
            In(bytes),
            Out(vec![170]),
            In(vec![170]),
        ]))
    }

    fn setup() -> Self {
        let mut script = Self::handshake(descriptor());
        script.0.extend([
            Out(vec![2, 255, 18, 0, 0, 0, 0, 0]),
            In(vec![0, 255, 254, 16]),
            Out(vec![0, 0, 254, 0, 0, 0, 2, 0]),
            In(vec![2, 255, 18, 1]),
            Out(vec![2, 1, 1, 0, 0, 0, 0, 0]),
            In(vec![2, 1, 1, 1]),
            Out(vec![2, 2, 1, 0, 0, 0, 0, 0]),
            In(vec![2, 2, 1, 1]),
            Out(vec![2, 255, 8, 4, 0, 0, 0, 64, 66, 15, 0]),
            In(vec![2, 255, 8, 1]),
            Out(vec![2, 1, 6, 2, 0, 0, 0, 46, 5]),
            In(vec![2, 1, 6, 1]),
            Out(vec![2, 2, 6, 2, 0, 0, 0, 46, 5]),
            In(vec![2, 2, 6, 1]),
            Out(vec![2, 1, 4, 2, 0, 0, 0, 110, 0]),
            In(vec![2, 1, 4, 1]),
            Out(vec![2, 2, 4, 2, 0, 0, 0, 110, 0]),
            In(vec![2, 2, 4, 1]),
            Out(vec![2, 1, 25, 0, 0, 0, 0, 0]),
            In(vec![2, 1, 25, 1]),
            Out(vec![2, 2, 25, 0, 0, 0, 0, 0]),
            In(vec![2, 2, 25, 1]),
            Out(vec![2, 255, 2, 0, 72, 0, 0, 0]),
        ]);
        script
    }

    fn stops(&mut self) {
        self.0.extend([
            Out(vec![2, 2, 16, 0, 0, 0, 0, 0]),
            In(vec![2, 2, 16, 1]),
            Out(vec![2, 1, 16, 0, 0, 0, 0, 0]),
            In(vec![2, 1, 16, 1]),
        ]);
    }

    fn complete(chunk: usize) -> Self {
        let mut script = Self::setup();
        let wire: Vec<_> = (0..18432).flat_map(pair).collect();
        script
            .0
            .extend(wire.chunks(chunk).map(|b| Samples(b.to_vec())));
        script.stops();
        script
    }

    fn execute(
        self,
        settings: CaptureSettings,
        release: Result<(), Error>,
    ) -> Result<RawCapture, Error> {
        let mut released = false;
        let result = usb::claimed(
            self,
            |port| protocol::capture(port, settings),
            |script| {
                assert!(script.0.is_empty(), "missing exchanges: {}", script.0.len());
                released = true;
                release
            },
        );
        assert!(released);
        result
    }

    fn next(&mut self, timeout: Duration) -> Step {
        assert!((1..=5000).contains(&timeout.as_millis()));
        self.0.pop_front().expect("unexpected exchange")
    }
}

impl protocol::Transport for Script {
    fn write(&mut self, bytes: &[u8], timeout: Duration) -> Result<usize, Error> {
        match self.next(timeout) {
            Out(expected) => {
                assert_eq!(bytes, expected);
                if bytes.starts_with(&[2, 2, 16]) {
                    assert!(timeout.as_millis() <= 1250);
                }
                if bytes.starts_with(&[2, 1, 16]) {
                    assert!(timeout.as_millis() <= 2000);
                }
                Ok(bytes.len())
            }
            ShortWrite => Ok(bytes.len() - 1),
            WriteTimeout(expected) => {
                assert_eq!(bytes, expected);
                Err(Error::Timeout)
            }
            _ => panic!("unexpected control write"),
        }
    }
    fn read(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        match self.next(timeout) {
            In(data) => {
                bytes[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Failure(error) => Err(error),
            _ => panic!("unexpected control read"),
        }
    }
}

impl protocol::SampleTransport for Script {
    fn samples(&mut self, bytes: &mut [u8], timeout: Duration) -> Result<usize, Error> {
        assert_eq!(bytes.len() % 512, 0);
        match self.next(timeout) {
            Samples(data) => {
                bytes[..data.len()].copy_from_slice(&data);
                Ok(data.len())
            }
            Failure(error) => Err(error),
            _ => panic!("unexpected data read"),
        }
    }
}

#[test]
fn unsupported_gain_evidence_allows_identification_but_never_setup() {
    let check = |bytes: Vec<u8>| {
        let mut identification = Script::handshake(bytes.clone());
        assert_eq!(
            protocol::identify(&mut identification, protocol::deadline())
                .unwrap()
                .channels,
            2
        );
        assert!(identification.0.is_empty());
        assert_eq!(
            Script::handshake(bytes)
                .execute(Default::default(), Ok(()))
                .unwrap_err(),
            Error::GainLayout
        );
    };
    for (offset, code) in [
        (80, 111u16),
        (90, 109),
        (120, 0),
        (100, 110),
        (80, 0x6e00),
        (150, 110),
        (90, 119),
        (80, 118),
    ] {
        let mut data = descriptor();
        data[offset..offset + 2].copy_from_slice(&code.to_be_bytes());
        check(data);
    }
    let mut data = descriptor();
    data[90..92].copy_from_slice(&200u16.to_be_bytes());
    data[110..112].copy_from_slice(&110u16.to_be_bytes());
    check(data);
    let mut data = descriptor();
    data.copy_within(80..160, 81);
    check(data);
    let mut truncated = Script::handshake(descriptor()[..151].to_vec());
    truncated.0.truncate(6);
    truncated.0.push_back(In(vec![]));
    assert_eq!(
        truncated.execute(Default::default(), Ok(())).unwrap_err(),
        Error::ShortTransfer
    );
}

// Reply positions in the literal setup script, including the initial heartbeat.
const CHANGED_REPLIES: [(usize, &str, u8, u8); 5] = [
    (17, "sample rate", 255, 8),
    (19, "coarse gain", 1, 6),
    (21, "coarse gain", 2, 6),
    (23, "fine gain", 1, 4),
    (25, "fine gain", 2, 4),
];

#[test]
fn heartbeat_then_matching_success_preserves_raw_data_and_labels() {
    for (i, name, target, cmd) in CHANGED_REPLIES {
        let mut script = Script::complete(511);
        script.0.insert(i, In(vec![0, 255, 254, 16]));
        script.0.insert(i + 1, Out(vec![0, 0, 254, 0, 0, 0, 2, 0]));
        let frame = script.execute(Default::default(), Ok(())).unwrap();
        assert_eq!(frame.unverified_inputs.requested_gain, "wide");
        assert_eq!(frame.unverified_inputs.requested_coupling, "DC");
        assert_eq!(frame.adc_codes.len(), 32768);
        println!("{name} {target:02x}/{cmd:02x} heartbeat then 01 accepted");
        for (i, &bytes) in frame.adc_codes.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(bytes, pair(1028 + i));
        }
    }
}

#[test]
fn invalid_setup_reply_stops_both_channels_without_requesting_samples() {
    for (i, name, channel, cmd) in CHANGED_REPLIES {
        for reply in [
            vec![],
            vec![2, channel, cmd],
            vec![2, channel, cmd, 1, 0],
            vec![3, channel, cmd, 1],
            vec![2, if channel == 1 { 2 } else { 1 }, cmd, 1],
            vec![2, channel, 25, 1],
            vec![2, 2, 1, 1],
            vec![2, 1, 16, 1],
            vec![2, channel, cmd, 0],
            vec![2, channel, cmd, 16],
            vec![2, channel, cmd, 17],
            vec![0, 255, 254, 1],
            vec![0, 255, 254],
            vec![0, 255, 254, 16, 0],
        ] {
            let mut script = Script::setup();
            script.0.truncate(i);
            let cause = if reply.is_empty() {
                Error::ShortTransfer
            } else {
                Error::Ack
            };
            println!("{name} {channel:02x}/{cmd:02x} {reply:02x?} expect {cause:?}");
            script.0.push_back(In(reply));
            script.stops();
            assert_eq!(
                script.execute(Default::default(), Ok(())).unwrap_err(),
                Error::Phase(name, Box::new(cause))
            );
        }
    }
}

#[test]
fn unsupported_requests_and_unrecognized_descriptors_never_start() {
    for (channels, rate_hz, samples_per_channel) in [
        (vec![], 1_000_000, 16384),
        (vec![1, 1], 1_000_000, 16384),
        (vec![1], 1_000_000, 16384),
        (vec![2, 1], 4_000_000, 16384),
        (vec![1, 2], 0, 16384),
        (vec![1, 2], u32::MAX, 16384),
        (vec![1, 2], 2_000_000, 16384),
        (vec![1, 2], 1_000_000, usize::MAX),
    ] {
        let settings = CaptureSettings {
            channels,
            rate_hz,
            samples_per_channel,
        };
        assert!(matches!(
            Script(VecDeque::new()).execute(settings, Ok(())),
            Err(Error::Channels | Error::Rate | Error::UnsupportedCapture)
        ));
    }
    for offset in [0, 17, 41, 42, 73, 76, 79] {
        let mut data = descriptor();
        if offset == 42 {
            data[42..46].reverse();
        } else {
            data[offset] ^= 1;
        }
        let mut script = Script::handshake(data);
        script.0.truncate(6);
        assert!(matches!(
            script.execute(Default::default(), Ok(())),
            Err(Error::Revision | Error::Layout)
        ));
    }
    for step in [In(vec![]), Failure(Error::Timeout)] {
        let mut script = Script::handshake(descriptor()[..192].to_vec());
        script.0.truncate(6);
        script.0.push_back(step);
        assert!(matches!(
            script.execute(Default::default(), Ok(())),
            Err(Error::ShortTransfer | Error::Timeout)
        ));
    }
    let mut script = Script::handshake(descriptor());
    script.0[7] = In(vec![171]);
    assert!(matches!(
        script.execute(Default::default(), Ok(())),
        Err(Error::Echo)
    ));
}

#[test]
fn whole_packet_and_odd_splits_preserve_every_retained_pair() {
    for size in [36864, 512, 511, 1] {
        let frame = Script::complete(size)
            .execute(Default::default(), Ok(()))
            .unwrap();
        assert_eq!(frame.settings.channels, [1, 2]);
        assert_eq!(frame.settings.rate_hz, 1_000_000);
        assert_eq!(frame.settings.samples_per_channel, 16384);
        assert!(frame.elapsed > Duration::ZERO);
        assert_eq!(frame.adc_codes.len(), 32768);
        for (i, &bytes) in frame.adc_codes.as_chunks::<2>().0.iter().enumerate() {
            assert_eq!(bytes, pair(1028 + i));
        }
    }
}

#[test]
fn bad_setup_stops_possibly_enabled_channels() {
    for bad in [
        In(vec![1, 255, 8, 16]),
        In(vec![2, 1, 8, 16]),
        In(vec![2, 255, 9, 16]),
        In(vec![2, 255, 8, 16, 0]),
        In(vec![2, 255, 8, 17]),
        In(vec![2, 2, 8, 1]),
        In(vec![2, 255, 8]),
        In(vec![2, 255, 8, 0]),
        Failure(Error::Timeout),
    ] {
        let mut script = Script::setup();
        script.0.truncate(17);
        script.0.push_back(bad);
        script.stops();
        let error = script.execute(Default::default(), Ok(())).unwrap_err();
        assert!(error.to_string().starts_with("sample rate:"));
    }
    let mut script = Script::setup();
    script.0.truncate(12);
    script.0.extend([
        ShortWrite,
        Out(vec![2, 1, 16, 0, 0, 0, 0, 0]),
        In(vec![2, 1, 16, 1]),
    ]);
    assert!(
        script
            .execute(Default::default(), Ok(()))
            .unwrap_err()
            .to_string()
            .contains("incomplete")
    );
}

#[test]
fn status_10_is_rejected_on_every_setup_and_stop_command() {
    for i in [11, 13, 15, 17, 19, 21, 23, 25, 27, 29] {
        let mut script = Script::setup();
        script.0.truncate(i + 1);
        let In(reply) = &mut script.0[i] else {
            panic!("fixture expected ACK")
        };
        reply[3] = 16;
        if i == 13 {
            script
                .0
                .extend([Out(vec![2, 1, 16, 0, 0, 0, 0, 0]), In(vec![2, 1, 16, 1])]);
        } else if i > 13 {
            script.stops();
        }
        assert!(
            script
                .execute(Default::default(), Ok(()))
                .unwrap_err()
                .to_string()
                .contains("invalid command acknowledgement")
        );
    }
    for from_end in [3, 1] {
        let mut script = Script::complete(36864);
        let i = script.0.len() - from_end;
        let In(reply) = &mut script.0[i] else {
            panic!("fixture expected stop ACK")
        };
        reply[3] = 16;
        assert!(
            script
                .execute(Default::default(), Ok(()))
                .unwrap_err()
                .to_string()
                .contains("invalid command acknowledgement")
        );
    }
}

#[test]
fn trace_requires_explicit_opt_in() {
    assert!(!usb::trace_enabled(None));
    assert!(!usb::trace_enabled(Some("0".as_ref())));
    assert!(!usb::trace_enabled(Some("true".as_ref())));
    assert!(usb::trace_enabled(Some("1".as_ref())));
}

mod batch;
mod shutdown;
mod transitions;

#[test]
fn qualified_port_restarts_setup_after_both_stops_without_second_handshake() {
    let mut script = Script::complete(511);
    script.0.extend(Script::complete(512).0.into_iter().skip(8));
    let mut port = protocol::acquisition::Qualified::open(&mut script, Default::default()).unwrap();
    for _ in 0..2 {
        assert_eq!(
            port.frame(Default::default()).unwrap().adc_codes.len(),
            32768
        );
    }
    assert!(script.0.is_empty());
}

#[test]
fn partial_data_fails_even_when_drain_and_next_capture_succeed() {
    for step in [
        Samples(vec![]),
        Samples(vec![1; 36864]),
        Failure(Error::Interrupted),
        Failure(Error::Timeout),
        Failure(Error::Usb),
    ] {
        let mut script = Script::setup();
        script
            .0
            .extend([Samples(vec![1]), step, Samples(vec![0; 36863])]);
        script.stops();
        let error = script.execute(Default::default(), Ok(())).unwrap_err();
        assert!(error.to_string().starts_with("sample read:"));
        Script::complete(512)
            .execute(Default::default(), Ok(()))
            .unwrap();
    }
}

#[test]
fn failed_drain_stops_and_release_are_visible_alongside_primary_error() {
    let mut script = Script::setup();
    script
        .0
        .extend([Failure(Error::Disconnected), Failure(Error::Disconnected)]);
    script.stops();
    let n = script.0.len();
    script.0[n - 3] = Failure(Error::Timeout);
    script.0[n - 1] = Failure(Error::Interrupted);
    let message = script
        .execute(Default::default(), Err(Error::Usb))
        .unwrap_err()
        .to_string();
    for phase in [
        "sample read: scope disconnected",
        "drain:",
        "CH2 off:",
        "CH1 off:",
        "release interface:",
    ] {
        assert!(message.contains(phase), "{message}");
    }
    let mut script = Script::complete(36864);
    let n = script.0.len();
    script.0[n - 3] = In(vec![2, 1, 16, 1]);
    assert!(
        script
            .execute(Default::default(), Ok(()))
            .unwrap_err()
            .to_string()
            .contains("CH2 off")
    );
    assert!(
        Script::complete(36864)
            .execute(Default::default(), Err(Error::Usb))
            .unwrap_err()
            .to_string()
            .contains("release interface")
    );
}
