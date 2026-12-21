use isds_acquisition::{Settings, Simulator, Source, SourceError};

fn main() -> Result<(), SourceError> {
    let mut simulator = Simulator::new(1);
    simulator.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 16_384,
    })?;
    let frame = simulator.pull()?;
    simulator.stop()?;
    println!("{:?}", frame.metadata());
    for channel in frame.channels() {
        println!("CH{}: {}", channel.id, channel.label);
    }
    Ok(())
}
