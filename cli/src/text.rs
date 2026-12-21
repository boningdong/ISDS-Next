use crate::arguments::HELP;
use crate::json::{pulse_reason, unit};
use crate::operation::Output;
use isds_acquisition::{Frame, Origin, Samples};
use isds_device::RawCapture;
use std::io::{self, Write};

pub fn write(output: Output, out: &mut impl Write, simulated: bool) -> io::Result<()> {
    let source = if simulated { "simulated" } else { "device" };
    match output {
        Output::Interactive => Ok(()),
        Output::Identity(scope) => {
            let channels = scope
                .channels
                .iter()
                .map(|n| format!("CH{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            let rates = scope
                .advertised_hz
                .iter()
                .map(|hz| hz.to_string())
                .collect::<Vec<_>>()
                .join(", ");
            writeln!(
                out,
                "Model: {}\nChannels: {channels}\nAdvertised sample rates (Sa/s): {rates}",
                scope.model
            )
        }
        Output::Raw(raw) => write_frame(raw, out),
        Output::Help => writeln!(out, "{HELP}"),
        Output::Recorded(s) => writeln!(
            out,
            "{source} recorded {} frames to {:?} (v{}, stop={}, channels {:?}, requested {} Sa/s, {} samples/channel)",
            s.frames,
            s.path,
            isds_recording::VERSION,
            s.reason,
            s.channels,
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
                replay_header(&frame, position, out)?;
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
            let source = if let Some(position) = position {
                replay_header(&frame, position, out)?;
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

fn replay_header(
    frame: &Frame,
    position: crate::replay::Position,
    out: &mut impl Write,
) -> io::Result<()> {
    let m = frame.metadata();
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

fn write_frame(frame: RawCapture, mut out: impl Write) -> io::Result<()> {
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
    writeln!(
        out,
        "# requested_rate_sa_s={} samples_per_channel={} host_elapsed_us={} continuity=unknown requested_gain={} gain=unverified requested_coupling={} coupling=unverified",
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
