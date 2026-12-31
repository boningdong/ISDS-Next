use crate::Desktop;
use isds_acquisition::{
    Continuity, Samples,
    trigger::{Config, Edge, Mode},
};
use isds_instrument::{failure::Failure, snapshot::Snapshot};
use serde::Deserialize;
use serde_json::json;
mod window;
use window::{Axis, Window};

pub(crate) fn trigger(c: Config) -> serde_json::Value {
    let mode = match c.mode {
        Mode::Auto => 0,
        Mode::Normal => 1,
        Mode::Single => 2,
    };
    json!({"mode":mode,"source":c.source,"falling":c.edge==Edge::Falling,"level":c.level_v})
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Viewport {
    width: usize,
    time_us: u32,
    pan: f64,
    level: f64,
    source: u8,
    falling: bool,
    mode: u8,
    spectrum: bool,
}

impl Viewport {
    fn config(&self) -> Result<Config, Failure> {
        if !(1..=4096).contains(&self.width)
            || !(1..=2).contains(&self.source)
            || !(-10.0..=10.0).contains(&self.level)
            || !self.pan.is_finite()
            || ![
                20, 50, 100, 200, 500, 1000, 2000, 5000, 10000, 20000, 50000, 100000, 200000,
                500000, 1000000,
            ]
            .contains(&self.time_us)
        {
            return Err(Failure::unsupported());
        }
        Ok(Config {
            source: self.source,
            level_v: self.level,
            edge: if self.falling {
                Edge::Falling
            } else {
                Edge::Rising
            },
            mode: match self.mode {
                0 => Mode::Auto,
                1 => Mode::Normal,
                2 => Mode::Single,
                _ => return Err(Failure::unsupported()),
            },
            hysteresis_v: 0.,
        })
    }
}

// Emit first, ordered extrema and last, without duplicating sample indices.
fn trace(bytes: &mut Vec<u8>, samples: &[f64], width: usize, offset: usize, breaks: &[usize]) {
    reduce(bytes, samples, width, offset, breaks, None)
}

fn reduce(
    bytes: &mut Vec<u8>,
    samples: &[f64],
    width: usize,
    offset: usize,
    breaks: &[usize],
    axis: Option<Axis>,
) {
    let mut next_break = breaks.partition_point(|&n| n <= offset);
    let start = bytes.len();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let event = axis.and_then(|a| a.event);
    // Reserve room for the crossing pair even at the 16,384 point limit.
    let buckets = if event.is_some() {
        width.min(4095)
    } else {
        width
    };
    let step = samples.len().div_ceil(buckets).max(1);
    for (bucket, block) in samples.chunks(step).enumerate() {
        let (mut lo, mut hi) = (0, 0);
        for (i, y) in block.iter().enumerate() {
            if *y < block[lo] {
                lo = i
            }
            if *y > block[hi] {
                hi = i
            }
        }
        let mut indices = [0, lo.min(hi), lo.max(hi), block.len() - 1, 0, 0];
        let mut len = 4;
        if let Some(k) = event {
            let first = offset + bucket * step;
            for index in [k.saturating_sub(1), k] {
                if (first..first + block.len()).contains(&index) {
                    indices[len] = index - first;
                    len += 1;
                }
            }
            if len > 4 {
                indices[..len].sort_unstable();
            }
        }
        let mut last = None;
        for &i in &indices[..len] {
            if last == Some(i) {
                continue;
            }
            last = Some(i);
            let index = bucket * step + i;
            let mut x = match axis {
                Some(a) => a.position(offset + index),
                None => index as f32 / (samples.len() - 1).max(1) as f32,
            };
            // The sign marks the start of a new subpath even when reduction
            // skipped the samples immediately to either side of the gap.
            while breaks.get(next_break).is_some_and(|&n| n <= offset + index) {
                x = -x.abs();
                next_break += 1;
            }
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&(block[i] as f32).to_le_bytes());
        }
    }
    let count = ((bytes.len() - start - 4) / 8) as u32;
    bytes[start..start + 4].copy_from_slice(&count.to_le_bytes())
}

#[cfg(test)]
fn signals(s: &Snapshot, v: &Viewport, bytes: &mut Vec<u8>) -> serde_json::Value {
    display(s, v, bytes, None)
}

fn display(
    s: &Snapshot,
    v: &Viewport,
    bytes: &mut Vec<u8>,
    history: Option<&crate::history::History>,
) -> serde_json::Value {
    let n = s.settings.samples_per_channel;
    let rate = f64::from(s.settings.rate_hz);
    let total = n as f64 * 1e6 / rate;
    let window = Window::new(n, rate, s.event.map(|e| e.index), v);
    let rolling = history
        .filter(|_| !v.spectrum && v.time_us >= 2000 && window.span > total)
        .and_then(|h| h.view(window.span, v.pan));
    let (span, pan) = if v.spectrum {
        // Spectrum retains its capture-bounded overview and full-frame FFT.
        let len = (window.span * rate / 1e6).round().clamp(1., n as f64);
        let center = -window.capture.start * rate / 1e6;
        let left = (center + v.pan * rate / 1e6 - len / 2.)
            .round()
            .clamp(0., n as f64 - len);
        (len * 1e6 / rate, (left + len / 2. - center) * 1e6 / rate)
    } else if let Some(r) = &rolling {
        (
            window.span,
            window.capture.end - window.span / 2. + r.offset,
        )
    } else {
        (window.span, window.pan)
    };
    let mut values = Vec::new();
    let mut frequency = 0.;
    let mut peak = 0.0f64;
    let raw = [0, 1].map(|lane| matches!(s.samples(lane), Samples::AdcCodes(_)));
    let mut spectra = [false; 2];
    let (continuity, breaks): (&str, &[usize]) = match &s.frame.metadata().within {
        Continuity::Continuous => ("Continuous", &[]),
        Continuity::Unknown => ("Unknown", &[]),
        Continuity::Breaks(indices) => ("Breaks", indices),
    };
    for (i, available) in spectra.iter_mut().enumerate() {
        values.push(s.readings[i].as_ref().map(|m| {
            let pulse = m.pulse.ok();
            [
                Some(m.statistics.peak_to_peak),
                pulse.map(|p| p.frequency_hz),
                Some(m.statistics.rms),
                Some(m.statistics.mean),
                pulse.map(|p| p.period_seconds),
            ]
        }));
        if let Some(r) = &rolling {
            let overview_start = bytes.len();
            r.trace(bytes, i, v.width, true);
            if r.duration <= span {
                // Both axes show the entire retained interval at the same scale.
                bytes.extend_from_within(overview_start..);
            } else {
                r.trace(bytes, i, v.width, false);
            }
            continue;
        }
        let codes;
        let samples = match s.samples(i) {
            Samples::AdcCodes(raw) => {
                codes = raw.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
                &codes
            }
            Samples::Volts(volts) => volts,
        };
        if v.spectrum {
            trace(bytes, samples, v.width, 0, breaks);
            let transform = if s.estimated() {
                isds_analysis::nominal_spectrum
            } else {
                isds_analysis::spectrum
            };
            let mut bins = vec![];
            if let Ok(fft) = transform(
                s.signal(),
                isds_analysis::Input {
                    channel: i as u8 + 1,
                    clipping: isds_analysis::Clipping::Unknown,
                },
                0..n,
            ) {
                for bin in fft
                    .bins
                    .into_iter()
                    .take_while(|b| b.frequency_hz <= 20_000.)
                {
                    frequency = bin.frequency_hz;
                    peak = peak.max(bin.peak_volts);
                    bins.push(bin.peak_volts)
                }
            }
            *available = bins.len() > 1;
            if !*available {
                bins.clear();
            }
            trace(bytes, &bins, v.width, 0, &[]);
        } else {
            reduce(bytes, samples, v.width, 0, breaks, Some(window.overview));
            reduce(
                bytes,
                &samples[window.visible.clone()],
                v.width,
                window.visible.start,
                breaks,
                Some(window.plot),
            );
        }
    }
    let meta = s.frame.metadata();
    json!({"number":meta.id.number.to_string(),"trigger":trigger(s.config),"raw":raw,"spectra":spectra,"estimated":s.estimated(),"unknown":meta.applied.is_none(),
        "rate":rate,"length":n,"span":span,"total":total,"captureStart":window.capture.start,
        "history":rolling.map(|r|json!({"duration":r.duration,"offset":r.offset,"receipt":r.receipt})),
        "pan":pan,"hit":s.event.is_some(),"values":values,
        "continuity":continuity,"spectrum":v.spectrum,"frequency":frequency,"peak":peak*1.1})
}

impl Desktop {
    pub fn poll(&mut self, view: Viewport) -> Result<Vec<u8>, Failure> {
        let config = view.config()?;
        let mut data = Vec::new();
        self.library.check();
        let replay = self.player.is_some();
        let mut header = if let Some(live) = self.live.as_mut() {
            live.refresh(config, replay)?;
            let state = &live.state;
            let status = if live.progress.elapsed().as_secs() >= 2 {
                "Stalled"
            } else if let Some(reason) = live.hold {
                reason
            } else if live.waiting {
                "Waiting for trigger"
            } else {
                "Running"
            };
            json!({"v":1,"basis":live.basis(),"received":live.received.to_string(),"owner":live.host.is_some(),"ai":state.controller.to_string(),"rates":state.capabilities.rates_hz,
            "skipped":live.skipped.to_string(),"awaiting":state.latest_revision != state.revision,
            "previous":live.shown_revision.is_some_and(|r|r!=state.revision),
            "rate":state.rate_hz,"length":state.samples_per_channel,"pending":state.pending,"status":status,"held":live.hold.is_some()})
        } else if replay {
            json!({"v":1,"basis":"","owner":false,"ai":"0","rates":[],"rate":0,"length":0,"pending":false})
        } else {
            return Err(disconnected());
        };
        header["recording"] = json!(self.library.recording());
        header["failure"] = json!(self.library.failure.as_ref().map(|e| &e.message));
        header["saved"]=json!(self.library.saved.iter().rev().take(100).map(|s|json!({"id":s.capture.number,"frames":s.frames,"seconds":s.elapsed.as_secs_f64()})).collect::<Vec<_>>());
        header["player"] = json!(null);
        let frame = if let Some(p) = self.player.as_mut() {
            // An occluded webview can leave several hundred milliseconds between
            // polls. Spend up to four terminal scan slices on initial indexing,
            // then release the desktop lock for control and shutdown.
            if let Err(e) = advance_player(p) {
                p.error = Some(e);
                p.file = None;
                p.snapshot = None;
                p.transport = Default::default();
            }
            if let Some(e) = &p.error {
                header["failure"] = json!(e.message)
            }
            let t = &p.transport;
            header["player"] = json!({"name":p.name,"index":t.shown,"total":t.total});
            header["held"] = json!(!t.playing());
            header["status"] = json!(if p.error.is_some() {
                "Playback failed"
            } else if t.playing() {
                "Playing"
            } else if t.total == 0 {
                "Opening"
            } else {
                "Paused"
            });
            if let Some(s) = &p.snapshot {
                header["rate"] = json!(s.settings.rate_hz);
                header["length"] = json!(s.settings.samples_per_channel);
            } else {
                header["rate"] = json!(0);
                header["length"] = json!(0);
            }
            p.snapshot.as_ref()
        } else {
            self.live.as_ref().and_then(|l| l.frame.as_ref())
        };
        let history = self.live.as_ref().filter(|_| !replay).map(|l| &l.history);
        header["frame"] = json!(frame.map(|s| display(s, &view, &mut data, history)));
        let encoded = header.to_string();
        let mut packet = Vec::with_capacity(4 + encoded.len() + data.len());
        packet.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        packet.extend_from_slice(encoded.as_bytes());
        packet.extend(data);
        Ok(packet)
    }
}

fn advance_player(player: &mut isds_instrument::playback::Player) -> Result<(), Failure> {
    for _ in 0..4 {
        if !player.advance()? || player.transport.total != 0 {
            break;
        }
    }
    Ok(())
}

pub fn disconnected() -> Failure {
    Failure::new("disconnected", "No connected session")
}

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Action {
    Rate { basis: String, rate: u32 },
    Reclaim { basis: String },
    Pause,
    Resume,
    Disconnect,
    Record,
    Saved { id: u64 },
    Seek { number: u64 },
    Play,
    Live,
}
impl Desktop {
    pub fn action(&mut self, action: Action) -> Result<(), Failure> {
        if matches!(action, Action::Disconnect) {
            return self.close();
        }
        if let Action::Saved { id } = action {
            let file = self
                .library
                .saved
                .iter()
                .find(|s| s.capture.number == id)
                .ok_or_else(Failure::unsupported)?
                .capture
                .path
                .clone();
            return self.open(std::path::Path::new(&file));
        }
        if let Some(p) = self.player.as_mut() {
            match action {
                Action::Seek { .. } | Action::Play if p.snapshot.is_none() => {
                    return Err(Failure::unsupported());
                }
                Action::Seek { number } => {
                    p.transport.seek(number, std::time::Instant::now());
                    return Ok(());
                }
                Action::Play => {
                    p.transport.toggle(std::time::Instant::now());
                    return Ok(());
                }
                Action::Live | Action::Reclaim { .. } => {}
                _ => return Err(Failure::unsupported()),
            }
        }
        let live = self.live.as_mut().ok_or_else(disconnected)?;
        match action {
            Action::Rate { basis, rate } => live.change(&basis, Some(rate)),
            Action::Reclaim { basis } => live.change(&basis, None),
            Action::Pause => {
                live.hold = Some("Paused");
                Ok(())
            }
            Action::Resume => {
                live.resume();
                Ok(())
            }
            Action::Record => {
                static STOP: std::sync::atomic::AtomicBool =
                    std::sync::atomic::AtomicBool::new(false);
                if !self.library.recording() {
                    let dir = self
                        .library
                        .directory
                        .as_ref()
                        .ok_or_else(Failure::unsupported)?;
                    std::fs::create_dir_all(dir).map_err(isds_recording::Error::Io)?;
                }
                self.library.toggle(
                    live.client.identity(),
                    live.state.rate_hz,
                    live.state.pending,
                    &STOP,
                );
                Ok(())
            }
            Action::Live => {
                if self.player.is_none() {
                    return Err(Failure::unsupported());
                }
                self.player = None;
                self.generation += 1;
                Ok(())
            }
            _ => Err(Failure::unsupported()),
        }
    }
}

#[test]
fn estimated_square_preserves_raw_codes_and_labels_uncertainty() {
    use isds_acquisition::{VoltageScale, trigger::Trigger};
    use isds_device::{RawCapture, UnverifiedInputs};
    let capture = RawCapture {
        settings: Default::default(),
        unverified_inputs: UnverifiedInputs {
            requested_gain: "wide",
            requested_coupling: "DC",
        },
        elapsed: std::time::Duration::from_millis(30),
        adc_codes: (0..16384)
            .flat_map(|i| [if i % 1000 < 400 { 140 } else { 100 }, 100])
            .collect(),
        scales: Some(
            [VoltageScale {
                step_v: 0.05,
                at_zero_v: -5.,
            }; 2],
        ),
    };
    let frame = capture.into_frame(1, u64::MAX).unwrap();
    let v = Viewport {
        width: 500,
        time_us: 200,
        pan: 0.,
        level: 1.,
        source: 1,
        falling: false,
        mode: 0,
        spectrum: false,
    };
    let config = v.config().unwrap();
    let s = Snapshot::device(frame, config, [1, 1], &Trigger::new(config).unwrap())
        .unwrap()
        .unwrap();
    let result = signals(&s, &v, &mut vec![]);
    assert_eq!(result["number"], u64::MAX.to_string());
    assert_eq!(result["estimated"], true);
    assert_eq!(result["unknown"], true);
    assert_eq!(result["values"][0][0], 2.);
    assert_eq!(result["values"][0][1], 1000.);
    assert_eq!(s.event.unwrap().index, 9000);
    let mut reference = Vec::new();
    let mut spectrum = Viewport {
        spectrum: true,
        ..v
    };
    let fft = signals(&s, &spectrum, &mut reference);
    spectrum.pan = 5000.;
    spectrum.time_us = 20;
    let mut moved = Vec::new();
    let shifted = signals(&s, &spectrum, &mut moved);
    assert_eq!(shifted["values"], result["values"]);
    assert_eq!(shifted["frequency"], fft["frequency"]);
    assert_eq!(reference, moved);
    let raw = Snapshot::device(
        s.frame.with_scales(None),
        config,
        [1, 1],
        &Trigger::new(config).unwrap(),
    )
    .unwrap()
    .unwrap();
    let result = signals(&raw, &v, &mut vec![]);
    assert_eq!(result["hit"], false);
    assert_eq!(result["raw"], json!([true, true]));
    assert_eq!(result["estimated"], false);
    assert_eq!(result["values"][0][0], 40.);
    assert_eq!(result["values"][0][1], serde_json::Value::Null);
}

#[test]
fn one_pixel_keeps_both_spikes_in_order() {
    let mut data = vec![];
    trace(&mut data, &[0., 8., -3., 0., 1.], 1, 5, &[2, 8]);
    assert_eq!(f32::from_le_bytes(data[28..32].try_into().unwrap()), -1.);
    let ys: Vec<_> = data[4..]
        .as_chunks::<8>()
        .0
        .iter()
        .map(|p| f32::from_le_bytes(p[4..].try_into().unwrap()))
        .collect();
    assert_eq!(ys, [0., 8., -3., 1.]);
}

#[test]
fn replay_units_and_clock_are_independent() {
    use isds_acquisition::*;
    let settings = Settings {
        rate_hz: 16000,
        samples_per_channel: 16,
    };
    let view = Viewport {
        width: 1440,
        time_us: 200,
        level: 0.5,
        source: 1,
        falling: false,
        mode: 0,
        spectrum: true,
        pan: 0.,
    };
    for raw in [[true, false], [false, true], [true, true], [false, false]] {
        for (applied, within) in [
            (Some(settings), Continuity::Continuous),
            (None, Continuity::Unknown),
            (Some(settings), Continuity::Breaks(vec![8])),
        ] {
            let usable = applied.is_some() && within == Continuity::Continuous;
            let metadata = Metadata {
                id: CaptureId {
                    origin: Origin::Simulated,
                    session: 42,
                    number: 1,
                },
                requested: settings,
                applied,
                first_index: None,
                host_elapsed: None,
                preceding: Boundary::First,
                within,
            };
            let channels = (0..2)
                .map(|i| Channel {
                    id: i as u8 + 1,
                    label: format!("CH{i}"),
                    samples: if raw[i] {
                        Samples::AdcCodes(vec![128; 16])
                    } else {
                        Samples::Volts([0., 1.].repeat(8))
                    },
                    requested: None,
                    applied: None,
                })
                .collect();
            let frame = Frame::new(metadata, channels).unwrap();
            let mut writer = isds_recording::Writer::begin(Vec::new()).unwrap();
            writer.append(&frame).unwrap();
            let (bytes, _) = writer.finish().unwrap();
            let s = Snapshot::recorded(isds_recording::single_frame(&bytes).unwrap());
            let scope = signals(
                &s,
                &Viewport {
                    spectrum: false,
                    ..view
                },
                &mut vec![],
            );
            assert_eq!(scope["hit"], false);
            assert_eq!(scope["captureStart"], -500.);
            assert_eq!(scope["span"], 2000.);
            let h = signals(&s, &view, &mut vec![]);
            assert_eq!(scope["values"], h["values"]);
            assert_eq!(h["span"], 1000.);
            assert_eq!(h["raw"], json!(raw));
            assert_eq!(h["spectra"], json!(raw.map(|code| usable && !code)));
            assert_eq!(
                h["frequency"],
                if usable && raw.contains(&false) {
                    8000.
                } else {
                    0.
                }
            );
        }
    }
}
