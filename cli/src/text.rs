use crate::arguments::HELP;
use crate::json::{pulse_reason, unit};
use crate::operation::{Output, Selection};
use isds_acquisition::{Frame, Origin, Samples};
use isds_device::RawCapture;
use std::io::{self, Write};

pub fn write(output: Output, out: &mut impl Write, simulated: bool) -> io::Result<()> {
    let source = if simulated { "simulated" } else { "device" };
    match output {
        Output::Session(s, id) => writeln!(
            out,
            "{source} session={} controller={} epoch={} fault={:?}\naccepted {} Sa/s {} samples/channel revision={} pending={}\nchannels={:?} rates_sa_s={:?} samples={}..={}\noldest={} latest={} latest_revision={}",
            id.instance,
            s.controller,
            s.epoch,
            s.fault,
            s.rate_hz,
            s.samples_per_channel,
            s.revision,
            s.pending,
            s.capabilities.channels,
            s.capabilities.rates_hz,
            s.capabilities.min_samples,
            s.capabilities.max_samples,
            s.oldest,
            s.latest,
            s.latest_revision
        ),
        Output::Interactive => Ok(()),
        Output::Identity(scope) => {
            let channels = scope
                .channels
                .iter()
                .map(|n| format!("CH{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let Some(advertised) = scope.advertised_hz else {
                return writeln!(
                    out,
                    "Model and advertised rates unavailable from session\nChannels: {channels}\nCapture rates (Sa/s): {:?}, samples/channel {}..={}",
                    scope.capture_rates_hz, scope.min_samples, scope.max_samples
                );
            };
            let rates = advertised
                .iter()
                .map(|hz| hz.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "Model: {}\nChannels: {channels}\nAdvertised sample rates (Sa/s): {rates}",
                scope.model.as_deref().unwrap_or("unknown")
            )
        }
        Output::Raw(raw) => write_frame(raw, None, out),
        Output::Batch(frames) => {
            for (i, frame) in frames.into_iter().enumerate() {
                write_frame(frame, Some(i + 1), &mut *out)?;
            }
            Ok(())
        }
        Output::Help => writeln!(out, "{HELP}"),
        Output::Recorded(s) => writeln!(
            out,
            "{source} recorded {} frames to {:?} (v{}, stop={}, channels {:?}, {}requested {} Sa/s, {} samples/channel)",
            s.frames,
            s.path,
            isds_recording::VERSION,
            s.reason,
            s.channels,
            if s.mixed {
                "mixed settings; first frame "
            } else {
                ""
            },
            s.settings.rate_hz,
            s.settings.samples_per_channel
        ),
        Output::Preview(s) => writeln!(
            out,
            "{source} request only: channels {:?}, {} Sa/s, {} samples/channel",
            s.channels, s.rate_hz, s.samples_per_channel
        ),
        Output::Capture(frame, position) => {
            if let Some(position) = position {
                header(&frame, position, source, out)?;
            } else {
                let settings = frame
                    .metadata()
                    .applied
                    .ok_or_else(|| io::Error::other("missing simulator settings"))?;
                writeln!(
                    out,
                    "# simulated rate_sa_s={} samples_per_channel={}",
                    settings.rate_hz, settings.samples_per_channel
                )?;
            }
            csv(&frame, out)
        }
        Output::Measured(frame, m, position) => {
            if let Some(position) = position {
                header(&frame, position, source, out)?;
            }
            let source = if matches!(position, Some(Selection::Replay(_))) {
                "replay"
            } else {
                source
            };
            let s = m.statistics;
            writeln!(
                out,
                "{source} CH{} samples {:?} ({}): mean={} peak_to_peak={} rms={}",
                m.channel,
                m.interval,
                unit(s.unit),
                s.mean,
                s.peak_to_peak,
                s.rms
            )?;
            if frame.metadata().id.origin == Origin::Device {
                writeln!(out, "Gain and coupling unverified")?;
            }
            writeln!(
                out,
                "clipping={:?} rail_hit={} clock_unconfirmed={} continuity_unknown={}",
                m.quality.clipping,
                m.quality.rail_hit,
                m.quality.clock_unconfirmed,
                m.quality.continuity_unknown
            )?;
            match m.pulse {
                Ok(p) => writeln!(
                    out,
                    "{} Hz, period={} s, high={} s, duty={} (fraction)",
                    p.frequency_hz, p.period_seconds, p.high_seconds, p.duty
                ),
                Err(reason) => writeln!(out, "Pulse unavailable: {}", pulse_reason(reason)),
            }
        }
    }
}

fn header(
    frame: &Frame,
    position: Selection,
    source: &str,
    out: &mut impl Write,
) -> io::Result<()> {
    let m = frame.metadata();
    let position = match position {
        Selection::Replay(position) => position,
        Selection::Shared { revision } => {
            return writeln!(
                out,
                "# capture_id={source}:{}:{} revision={revision} requested_rate_sa_s={} samples_per_channel={} applied={:?} preceding={:?} within={:?}",
                m.id.session,
                m.id.number,
                m.requested.rate_hz,
                m.requested.samples_per_channel,
                m.applied,
                m.preceding,
                m.within
            );
        }
    };
    writeln!(
        out,
        "# replay frame={}/{} origin={:?} session={} capture={} requested_rate_sa_s={} applied_rate_sa_s={} preceding={:?} within={:?}",
        position.ordinal,
        position.total,
        m.id.origin,
        m.id.session,
        m.id.number,
        m.requested.rate_hz,
        m.applied
            .map_or_else(|| "unknown".into(), |s| s.rate_hz.to_string()),
        m.preceding,
        m.within
    )
}

fn csv(frame: &Frame, out: &mut impl Write) -> io::Result<()> {
    let m = frame.metadata();
    let settings = m.applied.unwrap_or(m.requested);
    write!(out, "index")?;
    for ch in frame.channels() {
        let unit = match &ch.samples {
            Samples::AdcCodes(_) => "adc_code",
            Samples::Volts(_) => "V",
        };
        write!(out, ",CH{}_{unit}", ch.id)?;
    }
    writeln!(out)?;
    for index in 0..settings.samples_per_channel {
        write!(out, "{index}")?;
        for ch in frame.channels() {
            match &ch.samples {
                Samples::AdcCodes(values) => write!(out, ",{}", values[index])?,
                Samples::Volts(values) => write!(out, ",{}", values[index])?,
            }
        }
        writeln!(out)?;
    }
    Ok(())
}

fn write_frame(frame: RawCapture, number: Option<usize>, mut out: impl Write) -> io::Result<()> {
    let settings = frame.settings;
    if settings.channels.is_empty()
        || settings
            .samples_per_channel
            .checked_mul(settings.channels.len())
            != Some(frame.adc_codes.len())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "invalid raw frame length",
        ));
    }
    write!(out, "# ")?;
    if let Some(number) = number {
        write!(out, "frame={number} ")?;
    }
    writeln!(
        out,
        "requested_rate_sa_s={} samples_per_channel={} host_elapsed_us={} continuity=unknown requested_gain={} gain=unverified requested_coupling={} coupling=unverified",
        settings.rate_hz,
        settings.samples_per_channel,
        frame.elapsed.as_micros(),
        frame.unverified_inputs.requested_gain,
        frame.unverified_inputs.requested_coupling
    )?;
    write!(out, "index")?;
    for channel in &settings.channels {
        write!(out, ",CH{channel}_adc")?;
    }
    writeln!(out)?;
    for (i, row) in frame.adc_codes.chunks(settings.channels.len()).enumerate() {
        write!(out, "{i}")?;
        for code in row {
            write!(out, ",{code}")?;
        }
        writeln!(out)?;
    }
    Ok(())
}
