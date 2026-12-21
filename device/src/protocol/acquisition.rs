use super::{Exchange, Transport, deadline, identify};
use crate::{Capabilities, CaptureSettings, Error, RawCapture, finish, profile};
use std::time::{Duration, Instant};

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
    let scope = identify(port, deadline())?;
    scope.validate(&settings.channels, settings.rate_hz)?;
    if settings != profile::raw_settings() {
        return Err(Error::UnsupportedCapture);
    }

    let pairs = (PREFIX + settings.samples_per_channel).next_multiple_of(1024);
    let mut frame = Frame {
        bytes: vec![0; pairs * PAIR_BYTES + PACKET - 1],
        pending: 0,
        enabled: 0,
    };
    let start = Instant::now();
    let mut exchange = Exchange {
        port,
        deadline: deadline(),
    };
    let result = exchange.acquire(&scope, &mut frame, settings.rate_hz, pairs);
    let elapsed = start.elapsed();
    finish(result, exchange.shutdown(&mut frame))?;

    let retained = settings.samples_per_channel * PAIR_BYTES;
    frame
        .bytes
        .copy_within(PREFIX * PAIR_BYTES..PREFIX * PAIR_BYTES + retained, 0);
    frame.bytes.truncate(retained);
    Ok(RawCapture {
        settings,
        elapsed,
        adc_codes: frame.bytes,
    })
}

struct Frame {
    bytes: Vec<u8>,
    pending: usize,
    // Enable commands can take effect even when the acknowledgement is lost.
    enabled: u8,
}

fn value(target: u8, command: u8, value: u32) -> [u8; 8] {
    let [a, b, c, d] = value.to_be_bytes();
    [2, target, command, a, b, c, d, 0]
}

impl<T: SampleTransport> Exchange<'_, T> {
    fn command(&mut self, name: &'static str, bytes: &[u8]) -> Result<(), Error> {
        self.checked_command(name, bytes, None)
    }

    fn checked_command(
        &mut self,
        name: &'static str,
        bytes: &[u8],
        rate_scope: Option<&Capabilities>,
    ) -> Result<(), Error> {
        self.send(bytes)
            .and_then(|_| self.ack(name, bytes, rate_scope))
            .map_err(|e| Error::Phase(name, Box::new(e)))?;
        self.port.phase(name);
        Ok(())
    }

    fn ack(
        &mut self,
        name: &'static str,
        request: &[u8],
        rate_scope: Option<&Capabilities>,
    ) -> Result<(), Error> {
        let header = &request[..3];
        loop {
            let mut packet = [0; 512];
            let count = self.port.read(&mut packet, self.remaining()?)?;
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
            // Observed only for this exact 1 MSa/s request. It does not confirm the effective rate.
            let (disposition, result) = match status {
                1 => ("ordinary", Ok(())),
                0x10 if rate_scope.is_some_and(profile::observed_rate_reply)
                    && request == [2, 255, 8, 0, 0, 0, 4, 0, 15, 66, 64] =>
                {
                    ("provisional", Ok(()))
                }
                _ => ("rejected", Err(Error::Ack)),
            };
            self.port.diagnostic(format_args!(
                "{name} expected={header:02x?} length=4 matched status={status:02x} {disposition}"
            ));
            result?;
            return self.remaining().map(|_| ());
        }
    }

    fn acquire(
        &mut self,
        scope: &Capabilities,
        frame: &mut Frame,
        hz: u32,
        pairs: usize,
    ) -> Result<(), Error> {
        self.command("scope start", &value(DEVICE, 0x12, 0))?;
        for channel in 1..=2 {
            frame.enabled = channel;
            self.command("channel enable", &value(channel, 1, 0))?;
        }
        let [a, b, c, d] = hz.to_be_bytes();
        self.checked_command(
            "sample rate",
            &[2, DEVICE, 8, 0, 0, 0, 4, a, b, c, d],
            Some(scope),
        )?;
        for (command, [hi, lo]) in [(6, profile::WIDE_GAIN), (4, profile::FINE_GAIN)] {
            for channel in 1..=2 {
                self.command("input gain", &[2, channel, command, 0, 0, 0, 2, hi, lo])?;
            }
        }
        for channel in 1..=2 {
            self.command("DC coupling", &value(channel, 0x19, 0))?;
        }
        // Allow the input relays to settle before requesting any data.
        std::thread::sleep(Duration::from_millis(5));
        frame.pending = pairs * PAIR_BYTES;
        self.send(&value(DEVICE, 2, pairs as u32))
            .map_err(|e| Error::Phase("capture request", Box::new(e)))?;
        self.port.phase("capture requested");
        self.read_frame(frame)
            .map_err(|e| Error::Phase("sample read", Box::new(e)))?;
        self.port.phase("sample transfer complete");
        Ok(())
    }

    fn read_frame(&mut self, frame: &mut Frame) -> Result<(), Error> {
        let mut offset = 0;
        while frame.pending != 0 {
            // Request whole packets even if a fragment ended between channels.
            let end = offset + frame.pending.next_multiple_of(PACKET);
            let count = self
                .port
                .samples(&mut frame.bytes[offset..end], self.remaining()?)?;
            if count == 0 || count > frame.pending {
                return Err(Error::ShortTransfer);
            }
            offset += count;
            frame.pending -= count;
            self.remaining()?;
        }
        Ok(())
    }

    fn shutdown(&mut self, frame: &mut Frame) -> Result<(), Error> {
        let end = Instant::now() + Duration::from_secs(2);
        let mut result = Ok(());
        if frame.pending > 0 {
            self.deadline = end - Duration::from_millis(1500);
            result = self
                .read_frame(frame)
                .map_err(|e| Error::Phase("drain", Box::new(e)));
        }
        for channel in (1..=frame.enabled).rev() {
            let (name, reserve) = if channel == 2 {
                self.port.phase("attempt CH2 off");
                ("CH2 off", 750)
            } else {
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
    fn only_exact_rate_request_and_profile_admit_observed_status() {
        let mut scope = Capabilities {
            model: "ISDS205C(1.1)".into(),
            channels: 2,
            advertised_hz: vec![1_000_000],
        };
        let rate = [2, 255, 8, 0, 0, 0, 4, 0, 15, 66, 64];
        let check = |request: &[u8], scope: &Capabilities, bytes: &[u8]| {
            let mut port = Reply(bytes.to_vec(), Default::default());
            let mut exchange = Exchange {
                port: &mut port,
                deadline: deadline(),
            };
            let result = exchange.ack("sample rate", request, Some(scope));
            let diagnostic = port.1.into_inner();
            println!("{diagnostic}");
            (result, diagnostic)
        };
        for (status, expected) in [(1, "ordinary"), (16, "provisional"), (17, "rejected")] {
            let (result, line) = check(&rate, &scope, &[2, 255, 8, status]);
            assert_eq!(result.is_ok(), status != 17);
            assert_eq!(
                line,
                format!(
                    "sample rate expected=[02, ff, 08] length=4 matched status={status:02x} {expected}"
                )
            );
        }
        for i in 3..rate.len() {
            let mut wrong = rate;
            wrong[i] ^= 1;
            assert_eq!(check(&wrong, &scope, &[2, 255, 8, 16]).0, Err(Error::Ack));
        }
        for bytes in [&b"PRIVATE"[..], b"PRIV", b"P"] {
            let (result, line) = check(&rate, &scope, bytes);
            assert_eq!(result, Err(Error::Ack));
            assert!(line.contains(&format!("length={}", bytes.len())));
            assert!(!line.contains("PRIV") && !line.contains("50") && !line.contains("status="));
            if bytes.len() == 4 {
                for field in ["type", "target", "command"] {
                    assert!(line.contains(&format!("mismatch={field}")));
                }
            }
        }
        scope.model = "different".into();
        assert_eq!(check(&rate, &scope, &[2, 255, 8, 16]).0, Err(Error::Ack));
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
        let mut exchange = Exchange {
            port: &mut port,
            deadline: Instant::now() + Duration::from_millis(25),
        };
        assert_eq!(
            exchange.ack("start", &[2, 255, 18], None),
            Err(Error::Timeout)
        );
        assert!(port.0 > 0);
    }
}
