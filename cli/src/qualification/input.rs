use isds_acquisition::{Boundary, Continuity, Frame, Origin, Samples};
use isds_device::{CaptureSettings, RawCapture};
use serde_json::{Value, json};

pub struct Original {
    codes: Vec<u8>,
    elapsed: std::time::Duration,
}
impl Original {
    pub fn from_raw(raw: &RawCapture) -> Option<Self> {
        (raw.settings == CaptureSettings::default()
            && raw.adc_codes.len() == 32768
            && !raw.elapsed.is_zero()
            && raw.unverified_inputs.requested_gain == "wide"
            && raw.unverified_inputs.requested_coupling == "DC")
            .then(|| Self {
                codes: raw.adc_codes.clone(),
                elapsed: raw.elapsed,
            })
    }
    pub fn evidence(&self) -> Value {
        json!({"codes":self.codes,"elapsed_ns":self.elapsed.as_nanos()})
    }
    pub fn matches(&self, frame: &Frame, session: u64, number: u64) -> bool {
        let m = frame.metadata();
        let preset = CaptureSettings::default();
        let metadata_matches = m.id.origin == Origin::Device
            && m.id.session == session
            && m.id.number == number
            && m.requested.rate_hz == preset.rate_hz
            && m.requested.samples_per_channel == preset.samples_per_channel
            && m.applied.is_none()
            && m.first_index.is_none()
            && m.host_elapsed == Some(self.elapsed)
            && m.preceding == Boundary::Unknown
            && m.within == Continuity::Unknown;
        metadata_matches
            && frame.channels().len() == 2
            && frame.channels().iter().enumerate().all(|(i, c)| {
                let Samples::AdcCodes(samples) = &c.samples else {
                    return false;
                };
                c.id == preset.channels[i]
                    && c.label == format!("CH{}", c.id)
                    && c.applied.is_none()
                    && c.requested
                        .as_ref()
                        .is_some_and(|r| r.gain == "wide" && r.coupling == "DC")
                    && samples.iter().eq(self.codes.iter().skip(i).step_by(2))
            })
    }
}
