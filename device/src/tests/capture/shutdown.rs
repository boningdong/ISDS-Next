use super::*;

fn observed_setup() -> Script {
    let mut script = Script::setup();
    script.0[17] = In(vec![2, 255, 8, 16]);
    script.0[23] = In(vec![2, 1, 4, 16]);
    script.0[25] = In(vec![2, 2, 4, 16]);
    script
}

fn phase(name: &'static str, cause: Error) -> Error {
    Error::Phase(name, Box::new(cause))
}

fn combined(first: Error, second: Error) -> Error {
    Error::Cleanup(Box::new(first), Box::new(second))
}

fn replay() -> Script {
    let mut script = observed_setup();
    script.0.extend([
        Samples(vec![42; 36864]),
        Out(vec![2, 2, 16, 0, 0, 0, 0, 0]),
        Failure(Error::Timeout),
        WriteTimeout([2, 1, 16, 0, 0, 0, 0, 0]),
    ]);
    script
}

#[test]
fn full_read_then_missing_ch2_ack_and_ch1_write_timeout_withholds_frame() {
    for release in [Ok(()), Err(Error::Usb)] {
        let mut expected = combined(
            phase("CH2 off", Error::Timeout),
            phase("CH1 off", Error::Timeout),
        );
        if release.is_err() {
            expected = combined(expected, phase("release interface", Error::Usb));
        }
        let error = replay().execute(Default::default(), release).unwrap_err();
        assert_eq!(error, expected);
        println!("36864 bytes, CH2 write, ACK timeout, CH1 write timeout, release: {error}");
        let fresh = Script::complete(36864)
            .execute(Default::default(), Ok(()))
            .unwrap();
        assert_eq!(fresh.adc_codes.len(), 32768);
    }
}
