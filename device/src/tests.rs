use super::*;
use std::cell::RefCell;
use std::time::Duration;

pub(crate) mod capture;

struct StalledPort;

impl protocol::Transport for StalledPort {
    fn write(&mut self, bytes: &[u8], _: Duration) -> Result<usize, Error> {
        Ok(bytes.len())
    }

    fn read(&mut self, _: &mut [u8], _: Duration) -> Result<usize, Error> {
        Err(Error::Timeout)
    }
}

#[test]
fn discovery_rejects_wrong_mode_absent_and_ambiguous_before_open() {
    let logic = ((0xd4a2, 0x5661), "scope");
    let digital = ((0x0925, 0x3881), "digital");
    let other = ((0xd4a2, 0x5662), "other");
    for (devices, error) in [
        (vec![], Error::Missing),
        (vec![other], Error::Missing),
        (vec![digital, other], Error::WrongMode),
        (vec![logic, logic], Error::Multiple),
    ] {
        assert_eq!(usb::select(devices), Err(error));
    }
    assert_eq!(usb::select([other, digital, logic]), Ok("scope"));
}

#[test]
fn competing_caller_never_reaches_usb_and_failure_releases_lock() {
    let lock = std::env::temp_dir().join(format!("isds-{}.lock", std::process::id()));
    File::create_new(&lock).unwrap();
    let events = RefCell::new(Vec::new());
    let attempt = || {
        CaptureOwner::at(&lock).map(|_owner| {
            events.borrow_mut().push("open");
        })
    };
    let result = CaptureOwner::at(&lock).and_then(|_owner| {
        events.borrow_mut().push("first open");
        for _ in 0..3 {
            usb::claimed(StalledPort, |_| Ok(()), |_| Ok(()))?;
            assert_eq!(attempt(), Err(Error::Busy));
        }
        usb::claimed(
            StalledPort,
            |port| protocol::identify(port, protocol::deadline()),
            |_| {
                events.borrow_mut().push("first release");
                Ok(())
            },
        )
    });
    assert_eq!(result, Err(Error::Timeout));
    attempt().unwrap();
    assert_eq!(*events.borrow(), ["first open", "first release", "open"]);
    std::fs::remove_file(lock).unwrap();
}
