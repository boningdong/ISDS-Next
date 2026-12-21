use super::{Failure, SETTINGS};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use isds_acquisition::{
    Continuity, Frame, Samples,
    trigger::{Config, Edge, Event, Mode, Trigger},
};
use isds_analysis::{Clipping, Measurement, measure};

pub const TRIGGER: Config = Config {
    mode: Mode::Auto,
    source: 1,
    edge: Edge::Rising,
    level_v: 1.65,
    hysteresis_v: 0.,
};
const TIMES_US: [usize; 5] = [50, 100, 200, 500, 1000];
const SCALES: [f64; 4] = [0.5, 1., 2., 5.];

pub struct Snapshot {
    pub frame: Frame,
    pub settings: isds_acquisition::Settings,
    pub event: Option<Event>,
    pub readings: [Measurement; 2],
}

impl Snapshot {
    fn new(frame: Frame) -> Result<Self, Failure> {
        let meta = frame.metadata();
        let invalid = || {
            Failure::new(
                "invalid_frame",
                "expected two continuous simulated voltage channels at the requested settings",
            )
        };
        let settings = meta.applied.ok_or_else(invalid)?;
        if settings != SETTINGS
            || meta.within != Continuity::Continuous
            || frame.channels().len() != 2
            || !frame
                .channels()
                .iter()
                .enumerate()
                .all(|(i, c)| usize::from(c.id) == i + 1 && matches!(c.samples, Samples::Volts(_)))
        {
            return Err(invalid());
        }
        let event = Trigger::new(TRIGGER)
            .and_then(|t| t.find_in_frame(&frame, settings.samples_per_channel / 2 - 1))
            .map_err(|_| invalid())?;
        let read = |id| {
            measure(
                &frame,
                id,
                0..settings.samples_per_channel,
                Clipping::Unknown,
            )
            .map_err(|e| {
                Failure::new(
                    "measurement_failed",
                    format!("cannot measure CH{id}: {e:?}"),
                )
            })
        };
        let readings = [read(1)?, read(2)?];
        Ok(Self {
            frame,
            settings,
            event,
            readings,
        })
    }
}

pub struct Lane {
    scale: usize,
    quarters: i8,
}

impl Lane {
    pub fn fraction(&self, volts: f64) -> f64 {
        0.5 - (self.position() + (volts - 1.5) / self.volts()) / 4.
    }
    pub fn volts(&self) -> f64 {
        SCALES[self.scale]
    }
    pub fn position(&self) -> f64 {
        f64::from(self.quarters) / 4.
    }
}

pub struct View {
    pub snapshot: Option<Snapshot>,
    pub target: usize,
    pub lanes: [Lane; 2],
    time: usize,
    pub held: bool,
    pub help: bool,
}

impl Default for View {
    fn default() -> Self {
        Self {
            snapshot: None,
            target: 0,
            lanes: std::array::from_fn(|_| Lane {
                scale: 1,
                quarters: 0,
            }),
            time: 2,
            held: false,
            help: false,
        }
    }
}

impl View {
    pub fn accept(&mut self, frame: Frame) -> Result<(), Failure> {
        if !self.held {
            self.snapshot = Some(Snapshot::new(frame)?);
        }
        Ok(())
    }
    pub fn time_us(&self) -> usize {
        TIMES_US[self.time]
    }
    pub fn key(&mut self, key: KeyEvent) -> bool {
        use KeyCode::*;
        if key.modifiers.contains(KeyModifiers::CONTROL) {
            return key.code == Char('c');
        }
        if key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
        {
            return false;
        }
        let lane = &mut self.lanes[self.target];
        match key.code {
            Char('q') => return true,
            Char('?') => self.help = !self.help,
            Esc => self.help = false,
            _ if self.help => {}
            Char('1') => self.target = 0,
            Char('2') => self.target = 1,
            Up => lane.quarters = (lane.quarters + 1).min(8),
            Down => lane.quarters = (lane.quarters - 1).max(-8),
            Char('+') => lane.scale = (lane.scale + 1).min(SCALES.len() - 1),
            Char('_') => lane.scale = lane.scale.saturating_sub(1),
            Char('=') => self.time = (self.time + 1).min(TIMES_US.len() - 1),
            Char('-') => self.time = self.time.saturating_sub(1),
            Char(' ') if self.snapshot.is_some() => self.held = !self.held,
            _ => {}
        }
        false
    }
}
