//! Test process controlled by cli/tests/mcp/reference.py. No production input factory.
use isds_acquisition::{Capabilities, Frame, Settings, Simulator, Source, SourceError};
use std::{
    io::{self, BufRead},
    sync::mpsc,
    time::Duration,
};

struct Gated {
    source: Simulator,
    resume: mpsc::Receiver<()>,
}

impl Source for Gated {
    fn capabilities(&self) -> Capabilities<'_> {
        self.source.capabilities()
    }
    fn start(&mut self, s: Settings) -> Result<(), SourceError> {
        self.source.start(s)
    }
    fn configure(&mut self, s: Settings) -> Result<(), SourceError> {
        self.source.configure(s)
    }
    fn stop(&mut self) -> Result<(), SourceError> {
        self.source.stop()
    }
    fn pull(&mut self) -> Result<Frame, SourceError> {
        let frame = self.source.pull()?;
        let id = frame.metadata().id;
        if matches!(id.number, 1 | 4) {
            eprintln!("held {} {}", id.session, id.number);
            self.resume
                .recv_timeout(Duration::from_secs(20))
                .map_err(|_| SourceError::Timeout)?;
        }
        Ok(frame)
    }
}

#[test]
#[ignore = "requires the reference client, private home and two resume signals"]
fn gated() {
    assert_eq!(
        std::env::home_dir().unwrap(),
        std::env::current_dir().unwrap()
    );
    let (send, resume) = mpsc::channel();
    let settings = Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 16_384,
    };
    let (host, client) = isds_session::fixture::simulated(settings, &[1, 2], |id| {
        Box::new(Gated {
            source: Simulator::new(id),
            resume,
        })
    })
    .unwrap();
    let host = host.unwrap();
    eprintln!("ready {}", client.identity().instance);
    for line in io::stdin().lock().lines() {
        assert_eq!(line.unwrap(), "resume");
        send.send(()).unwrap();
    }
    drop(send);
    let report = host.shutdown().unwrap();
    assert!(report.failure.is_none() && report.cleanup.is_none() && !report.panicked);
}
