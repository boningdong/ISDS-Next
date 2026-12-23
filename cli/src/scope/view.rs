use super::{Failure, SETTINGS};
use isds_acquisition::{
    Continuity, Delivery, Frame, Samples, Settings,
    trigger::{Config, Decision, Edge, Event, Mode, Trigger},
};
use isds_analysis::{Clipping, Measurement, measure};
use std::collections::VecDeque;

const HISTORY_LIMIT: usize = 32;

const TRIGGER: Config = Config {
    mode: Mode::Auto,
    source: 1,
    edge: Edge::Rising,
    level_v: 1.65,
    hysteresis_v: 0.,
};
pub const TIMES_US: [usize; 5] = [50, 100, 200, 500, 1000];
const SAMPLE_STEPS: [usize; TIMES_US.len()] = [10, 50, 200, 800, 2000];
pub const SCALES: [f64; 4] = [0.5, 1., 2., 5.];

pub struct Snapshot {
    // Keep only the selected device projection; history owns the raw captures.
    projection: Option<Frame>,
    factors: [u8; 2],
    pub frame: Frame,
    pub settings: Settings,
    pub config: Config,
    pub event: Option<Event>,
    pub first: Option<usize>,
    pub readings: [Option<Measurement>; 2],
}

fn trigger_error(error: isds_acquisition::trigger::Error) -> Failure {
    Failure::new(
        "invalid_frame",
        format!("cannot trigger on this capture: {error:?}"),
    )
}

impl Snapshot {
    pub fn signal(&self) -> &Frame {
        self.projection.as_ref().unwrap_or(&self.frame)
    }
    pub fn estimated(&self) -> bool {
        self.projection.is_some()
    }

    fn project(&mut self, factors: [u8; 2]) {
        let Some(scales) = self.frame.scales() else {
            return;
        };
        let mut rails = [false; 2];
        let channels = self
            .frame
            .channels()
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let Samples::AdcCodes(codes) = &c.samples else {
                    unreachable!("scales require ADC channels")
                };
                rails[i] = codes.iter().any(|&v| v == 0 || v == 255);
                isds_acquisition::Channel {
                    id: c.id,
                    label: c.label.clone(),
                    requested: c.requested.clone(),
                    applied: None,
                    samples: Samples::Volts(
                        codes
                            .iter()
                            .map(|code| scales[i].connector_v(*code) * f64::from(factors[i]))
                            .collect(),
                    ),
                }
            })
            .collect();
        let signal = Frame::new(self.frame.metadata().clone(), channels)
            .expect("bounded conversion preserves sample counts");
        self.readings = std::array::from_fn(|i| {
            let mut m = isds_analysis::nominal_measure(
                &signal,
                i as u8 + 1,
                0..self.settings.samples_per_channel,
                Clipping::Unknown,
            )
            .ok()?;
            m.quality.rail_hit = rails[i];
            // One or two codes of idle-channel jitter can look like a fast pulse.
            if m.statistics.peak_to_peak < 2.5 * scales[i].step_v * f64::from(factors[i]) {
                m.pulse = Err(isds_analysis::PulseUnavailable::InsufficientEdges);
            }
            Some(m)
        });
        let source = usize::from(self.config.source - 1);
        self.config.level_v *= f64::from(factors[source]) / f64::from(self.factors[source]);
        if let Some(hit) = &mut self.event {
            hit.config = self.config;
        }
        self.factors = factors;
        self.projection = Some(signal);
    }

    fn device(
        frame: Frame,
        config: Config,
        factors: [u8; 2],
        detector: &Trigger,
    ) -> Result<Option<Self>, Failure> {
        if frame.scales().is_none() {
            return Ok(Some(Self::recorded(frame)));
        }
        let mut snap = Self {
            settings: frame.metadata().requested,
            frame,
            config,
            factors,
            projection: None,
            first: None,
            event: None,
            readings: [None, None],
        };
        snap.project(factors);
        let first = detector
            .estimate_in_frame(snap.signal(), 0)
            .map_err(trigger_error)?;
        if first.is_none() && config.mode != Mode::Auto {
            return Ok(None);
        }
        if let Some(hit) = first {
            snap.first = Some(hit.index);
            snap.event = detector
                .estimate_in_frame(
                    snap.signal(),
                    (snap.settings.samples_per_channel / 2).saturating_sub(1),
                )
                .map_err(trigger_error)?
                .or(Some(hit));
        }
        Ok(Some(snap))
    }

    pub fn indexed(&self) -> bool {
        self.signal()
            .channels()
            .iter()
            .any(|c| matches!(c.samples, Samples::AdcCodes(_)))
    }
    pub fn recorded(frame: Frame) -> Self {
        let meta = frame.metadata();
        let settings = meta.applied.unwrap_or(meta.requested);
        let readings = [1, 2].map(|id| {
            measure(
                &frame,
                id,
                0..settings.samples_per_channel,
                Clipping::Unknown,
            )
            .ok()
        });
        Self {
            projection: None,
            factors: [1; 2],
            frame,
            settings,
            config: TRIGGER,
            event: None,
            first: None,
            readings,
        }
    }
    pub fn samples(&self, lane: usize) -> &Samples {
        // Both live validation and the playback scan require the two channel IDs.
        &self
            .signal()
            .channels()
            .iter()
            .find(|c| usize::from(c.id) == lane + 1)
            .expect("validated channel")
            .samples
    }
    fn validate(frame: &Frame, expected: Settings) -> Result<(), Failure> {
        let meta = frame.metadata();
        if meta.applied != Some(expected)
            || meta.requested != expected
            || meta.within != Continuity::Continuous
            || frame.channels().len() != 2
            || !frame
                .channels()
                .iter()
                .enumerate()
                .all(|(i, c)| usize::from(c.id) == i + 1 && matches!(c.samples, Samples::Volts(_)))
        {
            return Err(Failure::new(
                "invalid_frame",
                "expected two continuous simulated voltage channels at the requested settings",
            ));
        }
        Ok(())
    }

    fn new(
        frame: Frame,
        config: Config,
        first: Option<Event>,
        detector: &Trigger,
    ) -> Result<Self, Failure> {
        let settings = frame.metadata().requested;
        // Prefer an edge with pre-trigger history without changing Single's decision.
        let event = match first {
            Some(hit) => detector
                .find_in_frame(&frame, (settings.samples_per_channel / 2).saturating_sub(1))
                .map_err(trigger_error)?
                .or(Some(hit)),
            None => None,
        };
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
        let readings = [Some(read(1)?), Some(read(2)?)];
        Ok(Self {
            projection: None,
            factors: [1; 2],
            frame,
            settings,
            config,
            event,
            first: first.map(|hit| hit.index),
            readings,
        })
    }
}

pub struct Lane {
    pub factor: u8,
    pub scale: usize,
    pub quarters: i8,
}
impl Lane {
    pub fn fraction(&self, volts: f64, divisions: usize) -> f64 {
        0.5 - (self.position() + (volts - 1.5 * f64::from(self.factor)) / self.volts())
            / divisions as f64
    }
    pub fn voltage(&self, fraction: f64, divisions: usize) -> f64 {
        1.5 * f64::from(self.factor)
            + ((0.5 - fraction) * divisions as f64 - self.position()) * self.volts()
    }
    pub fn volts(&self) -> f64 {
        SCALES[self.scale] * f64::from(self.factor)
    }
    pub fn position(&self) -> f64 {
        f64::from(self.quarters) / 4.
    }
}

pub struct Cursors {
    pub visible: bool,
    pub active: usize,
    pub percent: [u8; 2],
}

impl Cursors {
    pub fn move_active(&mut self, step: i8) {
        let p = &mut self.percent[self.active];
        *p = p.saturating_add_signed(step).min(100);
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Layout {
    Top,
    Sidebar,
    OnPlot,
}

impl Layout {
    pub fn next(self) -> Self {
        match self {
            Self::Top => Self::Sidebar,
            Self::Sidebar => Self::OnPlot,
            Self::OnPlot => Self::Top,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Scope,
    Spectrum,
    Recordings,
}

pub const SPANS_KHZ: [usize; 3] = [10, 25, 50];

#[derive(Clone, Copy, PartialEq)]
pub enum Focus {
    Plot,
    Acquisition,
    Channel(usize),
    Trigger,
}

pub struct View {
    pub appearance: super::preferences::Appearance,
    pub preference_error: Option<&'static str>,
    pub setting: Option<usize>,
    pub border_target: usize,

    pub settings_open: Option<bool>,
    pub focus: Focus,
    pub settings_expanded: bool,

    pub session: Option<isds_session::Snapshot>,
    pub owner: bool,
    pub notice: Option<&'static str>,
    pub confirming: bool,
    pub device: bool,
    pub player: Option<super::playback::Player>,
    pub offline: bool,
    pub library: super::recording::Library,
    pub interrupted: bool,
    pub tab: Tab,
    pub span: usize,
    pub(super) spectra: std::cell::OnceCell<super::spectrum::Channels>,
    pub palette: Option<super::palette::Palette>,
    pub layout: Layout,
    pub overlay: bool,
    pub cursors: Cursors,
    history: VecDeque<Snapshot>,
    selected: usize,
    pub target: usize,
    pub lanes: [Lane; 2],
    pub time: usize,
    pub held: bool,
    pub help: bool,
    pub rates: Vec<u32>,
    pub settings: Settings,
    pub config: Config,
    pub percent: u8,
    pub edit: Option<String>,
    pub waiting: bool,
    pub resuming: bool,
    detector: Trigger,
}

impl View {
    pub fn divisions(&self) -> usize {
        if self.overlay { 8 } else { 4 }
    }
    pub fn new(rates: &[u32]) -> Self {
        Self {
            session: None,
            appearance: Default::default(),
            preference_error: None,
            setting: None,
            border_target: 0,
            settings_open: None,
            settings_expanded: false,
            focus: Focus::Channel(0),
            owner: false,
            notice: None,
            confirming: false,
            device: false,
            player: None,
            offline: false,
            tab: Tab::Scope,
            library: Default::default(),
            interrupted: false,
            span: 1,
            spectra: Default::default(),
            palette: None,
            layout: Layout::Sidebar,
            overlay: false,
            cursors: Cursors {
                visible: false,
                active: 0,
                percent: [30, 50],
            },
            history: VecDeque::with_capacity(HISTORY_LIMIT),
            selected: 0,
            target: 0,
            lanes: std::array::from_fn(|_| Lane {
                factor: 1,
                scale: 1,
                quarters: 0,
            }),
            time: 2,
            held: false,
            help: false,
            rates: rates.to_vec(),
            settings: SETTINGS,
            config: TRIGGER,
            percent: 50,
            edit: None,
            waiting: false,
            resuming: false,
            detector: Trigger::new(TRIGGER).expect("valid default trigger"),
        }
    }
    pub fn time_us(&self) -> usize {
        TIMES_US[self.time]
    }
    pub fn samples_per_div(&self) -> usize {
        SAMPLE_STEPS[self.time]
    }
    pub fn adjustable(&self) -> bool {
        self.player.is_none() && (!self.device || self.estimated())
    }
    pub fn estimated(&self) -> bool {
        self.snapshot().is_some_and(Snapshot::estimated)
    }
    fn factors(&self) -> [u8; 2] {
        self.lanes.each_ref().map(|lane| lane.factor)
    }
    pub fn toggle_probe(&mut self, i: usize) {
        if !self.estimated() {
            return;
        }
        let factor = &mut self.lanes[i].factor;
        let old = *factor;
        *factor = if old == 1 { 10 } else { 1 };
        if self.config.source as usize == i + 1 {
            self.config.level_v *= f64::from(*factor) / f64::from(old);
        }
        let factors = self.factors();
        self.history[self.selected].project(factors);
        self.spectra.take();
    }
    pub fn rate_available(&self) -> bool {
        !self.device
            && self.adjustable()
            && !self.library.recording()
            && self
                .session
                .as_ref()
                .is_none_or(|state| state.controller == 0 && !state.pending)
    }
    pub fn indexed(&self) -> bool {
        self.snapshot()
            .map_or(self.device && self.player.is_none(), Snapshot::indexed)
    }
    pub fn snapshot(&self) -> Option<&Snapshot> {
        if let Some(p) = &self.player {
            return p.snapshot.as_ref();
        }
        self.history.get(self.selected)
    }
    pub fn raw(&self, lane: usize) -> bool {
        self.snapshot()
            .map_or(self.device && self.player.is_none(), |s| {
                matches!(s.samples(lane), Samples::AdcCodes(_))
            })
    }
    pub fn spectra(&self) -> Option<&super::spectrum::Channels> {
        let snapshot = self.snapshot()?;
        if snapshot.indexed() {
            return None;
        }
        Some(
            self.spectra
                .get_or_init(|| super::spectrum::analyze(snapshot)),
        )
    }
    // Each immutable snapshot owns its capture ID and applied settings.
    // Even at the eviction limit the same index may now name a different capture.
    fn select(&mut self, index: usize) {
        self.spectra.take();
        if self.selected != index
            && let Some(old) = self.history.get_mut(self.selected)
        {
            old.projection = None;
        }
        self.selected = index;
        let factors = self.factors();
        if let Some(s) = self.history.get_mut(index)
            && s.projection.is_none()
        {
            s.project(factors);
        }
    }
    pub fn history_position(&self) -> Option<(usize, usize)> {
        let position = self.selected + 1;
        (position < self.history.len()).then_some((position, self.history.len()))
    }
    pub fn browse(&mut self, step: isize) {
        let next = self.selected.saturating_add_signed(step);
        if next != self.selected && next < self.history.len() {
            self.select(next);
            self.held = true;
            self.waiting = false;
            self.resuming = false;
        }
    }
    pub fn resume(&mut self) {
        self.held = false;
        self.waiting = false;
        self.resuming = true;
        self.detector.reset_adjacency();
        self.detector.arm_single();
    }
    pub fn pending(&self) -> bool {
        self.snapshot().is_some_and(|s| {
            s.settings != self.settings || (!s.indexed() && s.config != self.config)
        })
    }
    pub fn deliver(&mut self, delivery: Delivery) -> Result<(), Failure> {
        if self.held {
            return Ok(());
        }
        if self.device {
            self.resuming = false;
            self.detector
                .configure(self.config)
                .map_err(trigger_error)?;
            let Some(snap) =
                Snapshot::device(delivery.frame, self.config, self.factors(), &self.detector)?
            else {
                self.waiting = true;
                return Ok(());
            };
            if snap.indexed() {
                self.edit = None;
                self.config.mode = Mode::Auto;
            }
            self.held = snap.event.is_some() && self.config.mode == Mode::Single;
            self.retain(snap);
            return Ok(());
        }
        Snapshot::validate(&delivery.frame, self.settings)?;
        self.resuming = false;
        self.detector
            .configure(self.config)
            .map_err(trigger_error)?;
        let hit = match self.detector.inspect(&delivery).map_err(trigger_error)? {
            Decision::Waiting => {
                self.waiting = true;
                return Ok(());
            }
            Decision::Frozen(_) => return Ok(()),
            Decision::Triggered(hit) => Some(hit),
            Decision::FreeRun => None,
        };
        let snapshot = Snapshot::new(delivery.frame, self.config, hit, &self.detector)?;
        self.retain(snapshot);
        self.held = self.config.mode == Mode::Single;
        Ok(())
    }
    fn retain(&mut self, snapshot: Snapshot) {
        if let Some(old) = self.history.get_mut(self.selected) {
            old.projection = None;
        }
        if self.history.len() == HISTORY_LIMIT {
            self.history.pop_front();
        }
        self.spectra.take();
        self.selected = self.history.len();
        self.history.push_back(snapshot);
        self.waiting = false;
    }
    #[cfg(test)]
    pub fn accept(&mut self, frame: Frame) -> Result<(), Failure> {
        self.deliver(Delivery { frame, skipped: 0 })
    }
    pub fn update_session(&mut self, state: isds_session::Snapshot) {
        // A draft is valid only for the epoch and revision on which it was made.
        if self
            .session
            .as_ref()
            .is_none_or(|old| old.revision != state.revision || old.epoch != state.epoch)
        {
            if self.settings != state.settings()
                && self
                    .session
                    .as_ref()
                    .is_some_and(|old| self.settings != old.settings())
            {
                self.notice = Some("Rate draft cancelled");
            }
            self.settings = state.settings();
            if let Some(p) = &mut self.palette {
                p.lock_rate();
            }
        }
        if self
            .session
            .as_ref()
            .is_some_and(|old| old.revision != state.revision)
        {
            self.detector.reset_adjacency();
            self.resuming = !self.held;
        }
        self.session = Some(state);
    }
}

#[cfg(test)]
impl Default for View {
    fn default() -> Self {
        use isds_acquisition::{Simulator, Source};
        Self::new(Simulator::new(1).capabilities().rates_hz)
    }
}
