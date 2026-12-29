use crate::Desktop;
use isds_acquisition::{
    Samples,
    trigger::{Config, Edge, Mode},
};
use isds_instrument::{failure::Failure, snapshot::Snapshot};
use serde::Deserialize;
use serde_json::json;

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
            || ![20, 50, 100, 200, 500, 1000, 1500].contains(&self.time_us)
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
fn trace(bytes: &mut Vec<u8>, samples: &[f64], width: usize) {
    let start = bytes.len();
    bytes.extend_from_slice(&0u32.to_le_bytes());
    let step = samples.len().div_ceil(width).max(1);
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
        let mut last = None;
        for i in [0, lo.min(hi), lo.max(hi), block.len() - 1] {
            if last == Some(i) {
                continue;
            }
            last = Some(i);
            let x = (bucket * step + i) as f32 / (samples.len() - 1).max(1) as f32;
            bytes.extend_from_slice(&x.to_le_bytes());
            bytes.extend_from_slice(&(block[i] as f32).to_le_bytes());
        }
    }
    let count = ((bytes.len() - start - 4) / 8) as u32;
    bytes[start..start + 4].copy_from_slice(&count.to_le_bytes())
}

fn signals(s: &Snapshot, v: &Viewport, bytes: &mut Vec<u8>) -> serde_json::Value {
    let n = s.settings.samples_per_channel;
    let rate = f64::from(s.settings.rate_hz);
    let total = n as f64 * 1e6 / rate;
    let len = ((10. * f64::from(v.time_us) * rate / 1e6).round() as usize).clamp(1, n);
    let center = s.event.map_or(n / 2, |e| e.index);
    let start =
        ((center as f64 + v.pan * rate / 1e6 - len as f64 / 2.).round() as usize).min(n - len);
    let mut values = Vec::new();
    for i in 0..2 {
        let codes;
        let samples = match s.samples(i) {
            Samples::AdcCodes(raw) => {
                codes = raw.iter().map(|&x| f64::from(x)).collect::<Vec<_>>();
                &codes
            }
            Samples::Volts(volts) => volts,
        };
        trace(bytes, samples, v.width);
        trace(bytes, &samples[start..start + len], v.width);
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
    }
    let meta = s.frame.metadata();
    json!({"number":meta.id.number.to_string(),"raw":s.indexed(),"estimated":s.estimated(),"unknown":meta.applied.is_none(),
        "rate":rate,"length":n,"span":len as f64*1e6/rate,"total":total,"start":start as f64/n as f64,
        "pan":(start as f64+len as f64/2.-center as f64)*1e6/rate,"hit":s.event.is_some(),"values":values,
        "continuity":format!("{:?}",meta.within),"spectrum":v.spectrum,"frequency":0.0,"peak":0.0})
}

impl Desktop {
    pub fn poll(&mut self, view: Viewport) -> Result<Vec<u8>, Failure> {
        let config = view.config()?;
        let mut data = Vec::new();
        let live = self.live.as_mut().ok_or_else(disconnected)?;
        live.refresh(config, false)?;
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
        let frame = live.frame.as_ref().map(|s| signals(s, &view, &mut data));
        let header = json!({"v":1,"basis":live.basis(),"owner":live.host.is_some(),"ai":state.controller.to_string(),"rates":state.capabilities.rates_hz,
            "rate":state.rate_hz,"length":state.samples_per_channel,"pending":state.pending,"status":status,"held":live.hold.is_some(),"frame":frame});
        let encoded = header.to_string();
        let mut packet = Vec::with_capacity(4 + encoded.len() + data.len());
        packet.extend_from_slice(&(encoded.len() as u32).to_le_bytes());
        packet.extend_from_slice(encoded.as_bytes());
        packet.extend(data);
        Ok(packet)
    }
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
}
impl Desktop {
    pub fn action(&mut self, action: Action) -> Result<(), Failure> {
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
            Action::Disconnect => self.close(),
        }
    }
}

#[test]
fn one_pixel_keeps_both_spikes_in_order() {
    let mut data = vec![];
    trace(&mut data, &[0., 8., -3., 0., 1.], 1);
    let ys: Vec<_> = data[4..]
        .chunks_exact(8)
        .map(|p| f32::from_le_bytes(p[4..].try_into().unwrap()))
        .collect();
    assert_eq!(ys, [0., 8., -3., 1.]);
}
