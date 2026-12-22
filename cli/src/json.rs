use crate::arguments::{Context, HELP};
use crate::failure::Failure;
use crate::operation::{Output, Selection};
use isds_acquisition::{
    Boundary, Channel, Continuity, Frame, InputSettings, Origin, Samples, Settings,
};
use isds_analysis::{Clipping, Measurement, PulseUnavailable, Unit};
use serde::Serialize;
use serde_json::{Value, json};
use std::io::{self, Write};

#[derive(Serialize)]
struct Envelope<'a> {
    version: u8,
    #[serde(flatten)]
    context: Context,
    ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<Payload<'a>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a Failure>,
}

// Only small fields use a JSON tree. Serialize samples directly from the frame.
#[derive(Serialize)]
pub(crate) struct Payload<'a> {
    #[serde(flatten)]
    fields: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    channels: Option<Vec<Trace<'a>>>,
}

#[derive(Serialize)]
struct Trace<'a> {
    #[serde(flatten)]
    fields: Value,
    samples: Values<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Values<'a> {
    Codes(&'a [u8]),
    Volts(&'a [f64]),
}

pub fn write(
    out: &mut impl Write,
    context: Context,
    result: &Result<Output, Failure>,
) -> io::Result<()> {
    let envelope = Envelope {
        version: 1,
        context,
        ok: result.is_ok(),
        result: result.as_ref().ok().map(payload).transpose()?,
        error: result.as_ref().err(),
    };
    serde_json::to_writer(&mut *out, &envelope)?;
    writeln!(out)
}

pub(crate) fn payload(output: &Output) -> io::Result<Payload<'_>> {
    let mut channels = None;
    let fields = match output {
        Output::Session(s, id) => json!({
            "session":id.instance.to_string(), "capabilities":s.capabilities,
            "controller":s.controller.to_string(), "epoch":s.epoch.to_string(),
            "revision":s.revision.to_string(), "accepted":settings(s.settings()),
            "pending":s.pending, "fault":s.fault, "oldest":s.oldest.to_string(),
            "latest":s.latest.to_string(), "latest_revision":s.latest_revision.to_string(),
            "capture_id":(s.latest!=0).then(||capture_id(id.capture_id(s.latest)))
        }),
        Output::Interactive => {
            return Err(io::Error::other("scope requires an interactive terminal"));
        }
        Output::Help => json!({"usage": HELP}),
        Output::Recorded(s) => {
            let mut fields = json!({"path":s.path,"format_version":isds_recording::VERSION,
                "frames":s.frames.to_string(),"stop_reason":s.reason,"requested":settings(s.settings),"channel_ids":s.channels});
            if s.mixed {
                fields["mixed_settings"] = json!(true);
            }
            fields
        }
        Output::Identity(scope) => json!({
            "model":scope.model, "channel_ids":scope.channels, "advertised_hz":scope.advertised_hz,
            "capture_rates_hz":scope.capture_rates_hz, "min_samples":scope.min_samples, "max_samples":scope.max_samples
        }),
        Output::Preview(s) => json!({"channel_ids":s.channels, "requested":settings(Settings {
            rate_hz:s.rate_hz, samples_per_channel:s.samples_per_channel
        })}),
        Output::Capture(frame, position) => {
            channels = Some(
                frame
                    .channels()
                    .iter()
                    .map(|ch| Trace {
                        fields: channel(ch),
                        samples: match &ch.samples {
                            Samples::AdcCodes(codes) => Values::Codes(codes),
                            Samples::Volts(values) => Values::Volts(values),
                        },
                    })
                    .collect(),
            );
            metadata(frame, *position)?
        }
        Output::Measured(frame, measurement, position) => {
            let mut fields = metadata(frame, *position)?;
            let selected = frame
                .channels()
                .iter()
                .find(|ch| ch.id == measurement.channel)
                .ok_or_else(|| io::Error::other("missing measured channel"))?;
            fields["channel"] = channel(selected);
            fields["measurement"] = measured(measurement);
            fields
        }
        Output::Raw(_) | Output::Batch(_) => {
            return Err(io::Error::other("raw capture requires conversion"));
        }
    };
    Ok(Payload { fields, channels })
}

fn settings(s: Settings) -> Value {
    json!({"rate_hz":s.rate_hz, "samples_per_channel":s.samples_per_channel})
}

fn capture_id(id: isds_acquisition::CaptureId) -> Value {
    let origin = match id.origin {
        Origin::Device => "device",
        Origin::Simulated => "simulated",
    };
    json!({"origin":origin,"session":id.session.to_string(),"number":id.number.to_string()})
}

fn metadata(frame: &Frame, position: Option<Selection>) -> io::Result<Value> {
    let m = frame.metadata();
    let preceding = match m.preceding {
        Boundary::First => "first",
        Boundary::Continuous => "continuous",
        Boundary::Discontinuity => "discontinuity",
        Boundary::Unknown => "unknown",
    };
    let within = match &m.within {
        Continuity::Continuous => json!("continuous"),
        Continuity::Unknown => json!("unknown"),
        Continuity::Breaks(indices) => json!({"breaks":indices}),
    };
    let host_elapsed_us = m
        .host_elapsed
        .and_then(|t| u64::try_from(t.as_micros()).ok());
    let mut fields = json!({
        "capture_id":capture_id(m.id),
        "requested":settings(m.requested), "applied":m.applied.map(settings),
        "first_index":m.first_index, "host_elapsed_us":host_elapsed_us,
        "preceding":preceding, "within":within
    });
    if let Some(Selection::Shared { revision }) = position {
        fields["revision"] = json!(revision.to_string());
    }
    if let Some(Selection::Replay(position)) = position {
        fields["frame"] = json!(position.ordinal.to_string());
        fields["frames"] = json!(position.total.to_string());
        fields["format_version"] = json!(isds_recording::VERSION);
        fields["host_elapsed"] = json!(m.host_elapsed.map(|t| json!({
            "seconds":t.as_secs().to_string(), "nanoseconds":t.subsec_nanos()
        })));
    } else if m.host_elapsed.is_some() && host_elapsed_us.is_none() {
        return Err(io::Error::other("host duration exceeds JSON field range"));
    }
    Ok(fields)
}

fn inputs(s: &InputSettings) -> Value {
    json!({"gain":s.gain, "coupling":s.coupling})
}

fn channel(ch: &Channel) -> Value {
    let unit = match ch.samples {
        Samples::AdcCodes(_) => "adc_code",
        Samples::Volts(_) => "V",
    };
    json!({"id":ch.id, "label":ch.label, "unit":unit,
        "requested":ch.requested.as_ref().map(inputs), "applied":ch.applied.as_ref().map(inputs)})
}

pub fn pulse_reason(reason: PulseUnavailable) -> &'static str {
    match reason {
        PulseUnavailable::RawCodes => "raw_codes",
        PulseUnavailable::UnknownContinuity => "unknown_continuity",
        PulseUnavailable::UnconfirmedClock => "unconfirmed_clock",
        PulseUnavailable::InsufficientSamples => "insufficient_samples",
        PulseUnavailable::Flat => "flat",
        PulseUnavailable::InsufficientEdges => "insufficient_edges",
    }
}

pub fn unit(unit: Unit) -> &'static str {
    match unit {
        Unit::AdcCodes => "adc_code",
        Unit::Volts => "V",
    }
}

fn measured(m: &Measurement) -> Value {
    let pulse = match m.pulse {
        Ok(p) => json!({"frequency_hz":p.frequency_hz, "period_seconds":p.period_seconds,
            "high_seconds":p.high_seconds, "duty":p.duty}),
        Err(reason) => json!({"unavailable":pulse_reason(reason)}),
    };
    let clipping = match m.quality.clipping {
        Clipping::Unknown => "unknown",
        Clipping::Clear => "clear",
        Clipping::Clipped => "clipped",
    };
    let s = m.statistics;
    json!({
        "interval":[m.interval.start,m.interval.end],
        "statistics":{"unit":unit(s.unit), "mean":s.mean, "peak_to_peak":s.peak_to_peak, "rms":s.rms},
        "quality":{"clipping":clipping, "rail_hit":m.quality.rail_hit,
            "clock_unconfirmed":m.quality.clock_unconfirmed, "continuity_unknown":m.quality.continuity_unknown},
        "pulse":pulse
    })
}
