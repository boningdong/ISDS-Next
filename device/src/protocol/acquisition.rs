use super::timing::{Phase, Route, Timing};
use super::{Check, Exchange, Transport, deadline, handshake_with};
use crate::{CaptureSettings, Error, RawCapture, UnverifiedInputs, finish, profile};
use std::time::Duration;

pub trait SampleTransport: Transport {
    fn samples(&mut self, data: &mut [u8], timeout: Duration) -> Result<usize, Error>;
    fn phase(&self, _phase: &'static str) {}
    fn diagnostic(&self, _message: std::fmt::Arguments<'_>) {}
}

const DEVICE: u8 = 0xff;
const PACKET: usize = 512;
// Precaution from 205X FIFO observations; not a continuity guarantee on 205C.
const PREFIX: usize = 1028;
const PAIR_BYTES: usize = 2;

/// Identify and acquire on an exclusively claimed port. The caller owns release.
pub fn capture(
    port: &mut impl SampleTransport,
    settings: CaptureSettings,
) -> Result<RawCapture, Error> {
    capture_timed(port, settings, Timing::default())
}

pub(crate) fn capture_timed(
    port: &mut impl SampleTransport,
    settings: CaptureSettings,
    timing: Timing<'_>,
) -> Result<RawCapture, Error> {
    Qualified::open(port, settings)?.frame(timing)
}

/// Qualification is valid only for this exclusive borrow of the claimed port.
pub(crate) struct Qualified<'a, T> {
    scales: Option<[isds_acquisition::VoltageScale; 2]>,
    port: &'a mut T,
    settings: CaptureSettings,
}

impl<'a, T: SampleTransport> Qualified<'a, T> {
    pub(crate) fn progress(&self, index: usize, event: &str) {
        self.port
            .diagnostic(format_args!("batch frame={index} {event}"));
    }

    pub(crate) fn open(port: &'a mut T, settings: CaptureSettings) -> Result<Self, Error> {
        let (scope, preset, scales) = handshake_with(port, deadline(), |bytes| {
            let (scope, preset) = profile::decode(bytes)?;
            Ok((scope, preset, profile::wide_scales(bytes)))
        })?;
        scope.validate(&settings.channels, settings.rate_hz)?;
        if settings != profile::raw_settings() {
            return Err(Error::UnsupportedCapture);
        }

        port.diagnostic(format_args!("gain qualification={}", preset.is_some()));
        preset.ok_or(Error::GainLayout)?;
        Ok(Self {
            port,
            settings,
            scales,
        })
    }

    pub(crate) fn frame(&mut self, timing: Timing<'_>) -> Result<RawCapture, Error> {
        let settings = self.settings.clone();
        let (elapsed, adc_codes) = self.receive(
            timing,
            [Gains {
                coarse: profile::WIDE_GAIN,
                fine: profile::FINE_GAIN,
            }; 2],
        )?;
        Ok(RawCapture {
            scales: self.scales,
            settings,
            unverified_inputs: UnverifiedInputs {
                requested_gain: "wide",
                requested_coupling: "DC",
            },
            elapsed,
            adc_codes,
        })
    }

    fn receive(
        &mut self,
        timing: Timing<'_>,
        gains: [Gains; 2],
    ) -> Result<(Duration, Vec<u8>), Error> {
        let settings = &self.settings;
        let pairs = (PREFIX + settings.samples_per_channel).next_multiple_of(1024);
        let mut frame = Frame {
            bytes: vec![0; pairs * PAIR_BYTES + PACKET - 1],
            enabled: 0,
        };
        let start = timing.now();
        let mut exchange = Exchange {
            port: self.port,
            deadline: timing.now() + super::TRANSFER_WINDOW,
            timing,
            pending: 0,
        };
        let result = exchange.acquire(&mut frame, settings.rate_hz, pairs, gains);
        let elapsed = exchange.timing.now().duration_since(start);
        finish(result, exchange.shutdown(&mut frame))?;

        let retained = settings.samples_per_channel * PAIR_BYTES;
        frame
            .bytes
            .copy_within(PREFIX * PAIR_BYTES..PREFIX * PAIR_BYTES + retained, 0);
        frame.bytes.truncate(retained);
        Ok((elapsed, frame.bytes))
    }
}

#[derive(Clone, Copy)]
struct Gains {
    coarse: [u8; 2],
    fine: [u8; 2],
}

#[cfg(test)]
pub(crate) fn scripted_receipt(
    port: &mut impl SampleTransport,
    descriptor: &[u8],
    plan: [profile::transition::Input; 2],
) -> Result<(Duration, Vec<u8>), Error> {
    let current = super::handshake_with(port, deadline(), |bytes| {
        let inputs = profile::transition::resolve(bytes, plan.map(|p| p.request))
            .map_err(|_| Error::GainLayout)?;
        if bytes != descriptor || inputs != plan {
            return Err(Error::GainLayout);
        }
        Ok(inputs)
    })?;
    let gains = current.map(|p| Gains {
        coarse: p.coarse_word.to_be_bytes(),
        fine: p.fine_word.to_be_bytes(),
    });
    Qualified {
        scales: None,
        port,
        settings: profile::raw_settings(),
    }
    .receive(Timing::default(), gains)
}

struct Frame {
    bytes: Vec<u8>,
    // Enable commands can take effect even when the acknowledgement is lost.
    enabled: u8,
}

// Revision 08 scope commands use little-endian scalars, unlike the descriptor.
fn value(target: u8, command: u8, value: u32) -> [u8; 8] {
    let [a, b, c, d] = value.to_le_bytes();
    [2, target, command, a, b, c, d, 0]
}

fn gain(channel: u8, command: u8, [hi, lo]: [u8; 2]) -> [u8; 9] {
    [2, channel, command, 2, 0, 0, 0, lo, hi]
}

impl<T: SampleTransport> Exchange<'_, T> {
    fn command(&mut self, name: &'static str, bytes: &[u8]) -> Result<(), Error> {
        self.send(bytes)
            .and_then(|_| self.ack(name, bytes))
            .map_err(|e| Error::Phase(name, Box::new(e)))?;
        self.port.phase(name);
        Ok(())
    }

    fn ack(&mut self, name: &'static str, request: &[u8]) -> Result<(), Error> {
        let header = &request[..3];
        loop {
            let mut packet = [0; 512];
            let count =
                self.transfer(Route::Read, |port, timeout| port.read(&mut packet, timeout))?;
            if count != 4 {
                self.port.diagnostic(format_args!(
                    "{name} expected={header:02x?} length={count} rejected"
                ));
                return Err(if count == 0 {
                    Error::ShortTransfer
                } else {
                    Error::Ack
                });
            }
            if packet[..4] == [0, 255, 254, 16] {
                #[cfg(isds_qualification)]
                crate::observations::event(format_args!("heartbeat"));
                self.send(&[0, 0, 254, 0, 0, 0, 2, 0])?;
                continue;
            }
            if header != &packet[..3] {
                for (i, field) in ["type", "target", "command"].iter().enumerate() {
                    if packet[i] != header[i] {
                        self.port.diagnostic(format_args!(
                            "{name} expected={header:02x?} length=4 mismatch={field} rejected"
                        ));
                    }
                }
                return Err(Error::Ack);
            }
            let status = packet[3];
            let (disposition, result) = match status {
                1 => ("ordinary", Ok(())),
                _ => ("rejected", Err(Error::Ack)),
            };
            self.port.diagnostic(format_args!(
                "{name} expected={header:02x?} length=4 matched status={status:02x} {disposition}"
            ));
            result?;
            return self.budget(Route::Read, Check::After).map(|_| ());
        }
    }

    fn acquire(
        &mut self,
        frame: &mut Frame,
        hz: u32,
        pairs: usize,
        gains: [Gains; 2],
    ) -> Result<(), Error> {
        self.command("scope start", &value(DEVICE, 0x12, 0))?;
        for channel in 1..=2 {
            frame.enabled = channel;
            self.command("channel enable", &value(channel, 1, 0))?;
        }
        let [a, b, c, d] = hz.to_le_bytes();
        self.command("sample rate", &[2, DEVICE, 8, 4, 0, 0, 0, a, b, c, d])?;
        for (channel, input) in (1..=2).zip(gains) {
            self.command("coarse gain", &gain(channel, 6, input.coarse))?;
        }
        for (channel, input) in (1..=2).zip(gains) {
            self.command("fine gain", &gain(channel, 4, input.fine))?;
        }
        for channel in 1..=2 {
            self.command("DC coupling", &value(channel, 0x19, 0))?;
        }
        // Allow the input relays to settle before requesting any data.
        std::thread::sleep(Duration::from_millis(5));
        self.pending = pairs * PAIR_BYTES;
        self.timing.phase = Phase::Request;
        self.send(&value(DEVICE, 2, pairs as u32))
            .map_err(|e| Error::Phase("capture request", Box::new(e)))?;
        self.port.phase("capture requested");
        self.timing.phase = Phase::Samples;
        self.read_frame(frame)
            .map_err(|e| Error::Phase("sample read", Box::new(e)))?;
        self.port.phase("sample transfer complete");
        Ok(())
    }

    fn read_frame(&mut self, frame: &mut Frame) -> Result<(), Error> {
        let mut offset = 0;
        while self.pending != 0 {
            // Request whole packets even if a fragment ended between channels.
            let end = offset + self.pending.next_multiple_of(PACKET);
            let count = self.transfer(Route::Samples, |port, timeout| {
                port.samples(&mut frame.bytes[offset..end], timeout)
            })?;
            offset += count;
            self.budget(Route::Samples, Check::After)?;
        }
        Ok(())
    }

    fn shutdown(&mut self, frame: &mut Frame) -> Result<(), Error> {
        #[cfg(isds_qualification)]
        use crate::observations::{Stage, enter};
        let end = self.timing.now() + Duration::from_secs(2);
        let mut result = Ok(());
        if self.pending > 0 {
            #[cfg(isds_qualification)]
            enter(Stage::Drain);
            self.timing.phase = Phase::Drain;
            self.deadline = end - Duration::from_millis(1500);
            result = self
                .read_frame(frame)
                .map_err(|e| Error::Phase("drain", Box::new(e)));
        }
        for channel in (1..=frame.enabled).rev() {
            #[cfg(isds_qualification)]
            enter(if channel == 2 {
                Stage::Stop2
            } else {
                Stage::Stop1
            });
            let (name, reserve) = if channel == 2 {
                self.timing.phase = Phase::Stop2;
                self.port.phase("attempt CH2 off");
                ("CH2 off", 750)
            } else {
                self.timing.phase = Phase::Stop1;
                self.port.phase("attempt CH1 off");
                ("CH1 off", 0)
            };
            self.deadline = end - Duration::from_millis(reserve);
            result = finish(result, self.command(name, &value(channel, 0x10, 0)));
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Instant;

    struct Reply(Vec<u8>, std::cell::RefCell<String>);

    impl Transport for Reply {
        fn read(&mut self, data: &mut [u8], _: Duration) -> Result<usize, Error> {
            data[..self.0.len()].copy_from_slice(&self.0);
            Ok(self.0.len())
        }
        fn write(&mut self, _: &[u8], _: Duration) -> Result<usize, Error> {
            panic!("unexpected write");
        }
    }

    impl SampleTransport for Reply {
        fn samples(&mut self, _: &mut [u8], _: Duration) -> Result<usize, Error> {
            panic!("unexpected samples");
        }
        fn diagnostic(&self, message: std::fmt::Arguments<'_>) {
            self.1.borrow_mut().push_str(&message.to_string());
        }
    }

    #[test]
    fn legacy_requests_and_single_field_reversals_never_allow_status_10() {
        for old in [
            &[2, 255, 8, 0, 0, 0, 4, 0, 15, 66, 64][..],
            &[2, 1, 6, 0, 0, 0, 2, 5, 46],
            &[2, 2, 6, 0, 0, 0, 2, 5, 46],
            &[2, 1, 4, 0, 0, 0, 2, 0, 110],
            &[2, 2, 4, 0, 0, 0, 2, 0, 110],
        ] {
            for range in [0..0, 3..7, 7..old.len()] {
                let mut request = old.to_vec();
                request[range].reverse();
                let mut port = Reply(vec![2, old[1], old[2], 16], Default::default());
                assert_eq!(
                    Exchange::new(&mut port, deadline()).ack("setup", &request),
                    Err(Error::Ack)
                );
            }
        }
    }

    #[test]
    fn rate_diagnostics_report_status_and_redact_malformed_replies() {
        let rate = [2, 255, 8, 4, 0, 0, 0, 64, 66, 15, 0];
        let check = |bytes: &[u8]| {
            let mut port = Reply(bytes.to_vec(), Default::default());
            let mut exchange = Exchange::new(&mut port, deadline());
            let result = exchange.ack("sample rate", &rate);
            let diagnostic = port.1.into_inner();
            println!("{diagnostic}");
            (result, diagnostic)
        };
        for (status, expected) in [(1, "ordinary"), (16, "rejected"), (17, "rejected")] {
            let (result, line) = check(&[2, 255, 8, status]);
            assert_eq!(result.is_ok(), status == 1);
            assert_eq!(
                line,
                format!(
                    "sample rate expected=[02, ff, 08] length=4 matched status={status:02x} {expected}"
                )
            );
        }
        for bytes in [&b"PRIVATE"[..], b"PRIV", b"P"] {
            let (result, line) = check(bytes);
            assert_eq!(result, Err(Error::Ack));
            assert!(line.contains(&format!("length={}", bytes.len())));
            assert!(!line.contains("PRIV") && !line.contains("50") && !line.contains("status="));
            if bytes.len() == 4 {
                for field in ["type", "target", "command"] {
                    assert!(line.contains(&format!("mismatch={field}")));
                }
            }
        }
    }

    struct Heartbeats(usize);

    impl Transport for Heartbeats {
        fn read(&mut self, data: &mut [u8], _: Duration) -> Result<usize, Error> {
            data[..4].copy_from_slice(&[0, 255, 254, 16]);
            Ok(4)
        }

        fn write(&mut self, data: &[u8], _: Duration) -> Result<usize, Error> {
            assert_eq!(data, [0, 0, 254, 0, 0, 0, 2, 0]);
            self.0 += 1;
            assert!(self.0 < 100);
            std::thread::sleep(Duration::from_millis(2));
            Ok(data.len())
        }
    }

    impl SampleTransport for Heartbeats {
        fn samples(&mut self, _: &mut [u8], _: Duration) -> Result<usize, Error> {
            panic!("unexpected samples")
        }
    }

    #[test]
    fn heartbeat_progress_does_not_extend_ack_deadline() {
        let mut port = Heartbeats(0);
        let mut exchange = Exchange::new(&mut port, Instant::now() + Duration::from_millis(25));
        assert_eq!(exchange.ack("start", &[2, 255, 18]), Err(Error::Timeout));
        assert!(port.0 > 0);
    }
}
