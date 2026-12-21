use isds_acquisition::{
    Delivery, Settings, Simulator, Source,
    trigger::{Config, Decision, Edge, Mode, Position, Trigger},
};

fn main() {
    let mut sim = Simulator::new(7);
    sim.start(Settings {
        rate_hz: 1_000_000,
        samples_per_channel: 1024,
    })
    .unwrap();
    let mut trigger = Trigger::new(Config {
        mode: Mode::Single,
        source: 1,
        edge: Edge::Rising,
        level_v: 1.65,
        hysteresis_v: 0.05,
    })
    .unwrap();
    let delivery = Delivery {
        frame: sim.pull().unwrap(),
        skipped: 0,
    };
    sim.stop().unwrap();
    let Decision::Triggered(event) = trigger.inspect(&delivery).unwrap() else {
        panic!("expected the simulated PWM rising edge");
    };
    let view = Position::default()
        .place(event, &delivery.frame, 1001)
        .unwrap();
    println!(
        "Simulated CH{} rising at sample {}, zero slot {}, both channels {:?} -> {:?}",
        event.config.source,
        event.index,
        view.zero_slot(),
        view.samples(),
        view.slots()
    );
}
