//! Scheduling adapters only, compiled with the scripted USB backend.
use std::{
    path::Path,
    time::{Duration, Instant},
};
pub fn altered(frame: &isds_acquisition::Frame) -> Option<isds_acquisition::Frame> {
    if !case("altered") {
        return None;
    }
    let mut channels = frame.channels().to_vec();
    if let isds_acquisition::Samples::AdcCodes(samples) = &mut channels[1].samples {
        samples[0] ^= 1;
    }
    Some(isds_acquisition::Frame::new(frame.metadata().clone(), channels).unwrap())
}
pub fn before_append(n: u64) -> Result<(), crate::Failure> {
    pause(if n == 1 { "append1" } else { "append2" });
    if n == 1 && case("delay") {
        std::thread::sleep(Duration::from_millis(100))
    }
    if case("write") {
        return Err(crate::Failure::new(
            "recording_io",
            "injected write failure",
        ));
    }
    Ok(())
}
pub fn case(name: &str) -> bool {
    std::env::var("ISDS_CASE").as_deref() == Ok(name)
}
pub fn pause(point: &str) {
    // A damaged diagnostic stream cannot be used to count source callbacks.
    if point == "source callback" {
        use std::io::Write;
        if std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open("callbacks")
            .and_then(|mut file| file.write_all(b"+"))
            .is_err()
        {
            super::failure("fixture", "callback counter");
            return;
        }
    }
    if std::env::var("ISDS_PAUSE").as_deref() != Ok(point) {
        return;
    }
    if std::fs::write("paused", point).is_err() {
        super::deny();
        return;
    }
    let start = Instant::now();
    while !Path::new("continue").exists() {
        if start.elapsed() > Duration::from_secs(7) {
            super::deny();
            break;
        }
        std::thread::sleep(Duration::from_millis(1));
    }
}
pub fn at(phase: &str, issued: u64, t: u64) -> u64 {
    if std::env::var("ISDS_CLOCK").as_deref() == Ok(phase) {
        return issued.saturating_add(std::env::var("ISDS_AGE").unwrap().parse().unwrap());
    }
    t
}
