//! Framed layouts. Coordinates here exclude the extra menu rows, which
//! display::layout inserts along with their mouse target offsets.
use super::*;
use crate::scope::{
    style::{DIVIDER, MINT, Section, TRIGGER as VIOLET},
    view::Focus,
};
use ratatui::{
    layout::{
        Constraint::{Fill, Length},
        Layout as Split, Rect,
    },
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Cell, Row, Table, Widget},
};

pub(super) fn draw(s: &mut Screen, v: &View) {
    match v.tab {
        Tab::Scope => scope(s, v),
        Tab::Spectrum => spectrum(s, v),
        Tab::Recordings => {
            library::draw(s, &v.library);
            s.frame(
                Some(Section::Recordings),
                [0, 1, s.w, s.h - 2],
                "Recordings",
                TRACE[0],
                active(v),
            );
        }
    }
}

fn active(v: &View) -> bool {
    v.palette.is_none() && !v.confirming
}

pub(super) fn help(s: &mut Screen, v: &View) {
    s.frame(None, [0, 1, s.w, s.h - 2], "Help", TRACE[1], !v.confirming);
    let lines = [
        (
            "Navigation",
            "V  Cycle tabs    :  Search commands    Enter  Apply",
        ),
        ("", "?  Help    Esc  Close / cancel    q or Ctrl-C  Quit"),
        ("", "Y  Confirm owner quit    Esc  Cancel    Ctrl-G Reclaim"),
        (
            "Scope",
            "L  Layout    M  Overlay / split    1 2  Select channel",
        ),
        (
            "",
            if v.indexed() {
                "↑ ↓  Position    Fixed ADC scale    = -  Samples/div"
            } else {
                "↑ ↓  Position    + _  Volts/div    = -  Time/div"
            },
        ),
        (
            "",
            "← →  Move time zero    0  Center    Drag ▼ horizontally",
        ),
        (
            "Cursors",
            "C  Toggle    Tab  Switch    Shift ← →  Move    Esc  Hide",
        ),
        (
            "Live",
            "Space  Freeze / resume    PgUp PgDn  Browse history",
        ),
        (
            "",
            if v.estimated() {
                "x  Probe ×1/×10    Fixed wide/DC and rate requested only"
            } else if !v.adjustable() {
                "Read-only sampling settings"
            } else {
                "f  Cycle sample rate    Frozen edits wait for resume"
            },
        ),
        (
            "Trigger",
            if !v.adjustable() {
                "Trigger controls unavailable"
            } else {
                "g  Mode    s  Source    t  Edge    a  Arm Single"
            },
        ),
        (
            "",
            if !v.adjustable() {
                ""
            } else {
                "[ ] Level   e Edit   Enter Apply   Drag level vertically"
            },
        ),
        (
            "Spectrum",
            if v.indexed() {
                "FFT unavailable for indexed captures"
            } else if v.estimated() {
                "1 2  Channel    = -  Span    Nominal Hz; gaps unknown"
            } else {
                "1 2  Select channel    = -  Span    f  Live sample rate"
            },
        ),
        (
            "Recordings",
            "R  Start / stop recording    ↑ ↓  Select    Enter  Replay",
        ),
        (
            "Replay",
            "Space  Play / pause    R  Return to live if attached",
        ),
        ("", "PgUp PgDn  Step frames    Home End  First / last"),
        ("", "Drag the Scope timeline to seek"),
        (
            "Appearance",
            "p Settings   F3 Border   F5 Title   F6 Icons   n Motion",
        ),
        (
            "",
            "F8 Line  F9 Marker  Click corner  i Tint  , . Adjust tint",
        ),
    ];
    let x = (s.w - 74) / 2;
    let y = (s.h - lines.len()) / 2;
    let rows = lines.iter().map(|&(group, keys)| {
        Row::new([
            Cell::from(group).style(Style::new().fg(rgb(TRACE[1])).add_modifier(Modifier::BOLD)),
            Cell::from(keys),
        ])
    });
    Table::new(rows, [Length(12), Fill(1)]).render(
        Rect::new(x as u16, y as u16, 74, lines.len() as u16),
        &mut s.buffer,
    );
    s.text(
        1,
        s.h - 1,
        DIM,
        if v.library.failure.is_some() {
            "Recording error · Esc Close help, then open Recordings"
        } else if v.library.recording() {
            "Esc Close help, then R to stop recording"
        } else if v.indexed() {
            "No voltage calibration · ADC codes only · Esc Close help"
        } else if v.estimated() {
            "Estimates · — needs cycles spanning ≥3 codes · Rail: possible clipping · Esc"
        } else {
            "Esc or ?  Close help"
        },
    );
}

fn focused(v: &View, region: Focus) -> bool {
    active(v) && v.focus == region
}

// Border plus one blank cell on each side, including the narrow layout.
const INSET: usize = 2;
const CONTROL_WIDTH: usize = 17;

fn status_panel(s: &mut Screen, v: &View, area: Rect) {
    let [x, y, w, _] = bounds(area);
    s.frame(Some(Section::Status), bounds(area), "Status", TEXT, false);
    let y = y + usize::from(area.height == 8);
    s.text(
        x + INSET,
        y + 1,
        crate::scope::style::MEASUREMENT_LABEL,
        "Device",
    );
    s.text(x + INSET, y + 2, TEXT, source(v));
    let (state, color) = if let Some(player) = &v.player {
        (
            if player.transport.playing() {
                " Playing "
            } else {
                " Paused "
            },
            DIM,
        )
    } else if v.held {
        (" Freeze ", TRACE[0])
    } else {
        (" Live ", 0x82e7bd)
    };
    s.button(
        x + w - INSET - state.len(),
        y + 2,
        color,
        state,
        Action::Hold,
    );
    if let Some((i, n)) = v.history_position() {
        s.text(x + INSET + 10, y + 2, DIM, &format!("History {i}/{n}"));
    }
    let labels = if area.height >= 7 {
        s.text(x + INSET, y + 3, DIVIDER, &"─".repeat(w - 2 * INSET));
        y + 4
    } else {
        y + 3
    };
    let frame = v.snapshot().map_or_else(
        || "—".to_owned(),
        |a| format!("#{}", a.frame.metadata().id.number),
    );
    let count = v.snapshot().map_or_else(
        || "—".into(),
        |a| {
            let n = a.settings.samples_per_channel;
            if n >= 1000 {
                format!("{},{:03}", n / 1000, n % 1000)
            } else {
                n.to_string()
            }
        },
    );
    for (col, name, value) in [
        (x + INSET, "Trigger", trigger_status(v)),
        (x + w / 2, "Frame", frame.as_str()),
        (x + w - 9, "Samples", count.as_str()),
    ] {
        s.text(col, labels, crate::scope::style::MEASUREMENT_LABEL, name);
        s.text(col, labels + 1, TEXT, value);
    }
}

fn spectrum(s: &mut Screen, v: &View) {
    if v.indexed() {
        crate::scope::spectrum::draw(s, v, s.w, s.h - 2);
        return;
    }
    let wide = s.w >= 108;
    let tall = s.buffer.area.height >= 34;
    let available = s.h - 2;
    let width = if wide { s.w - 41 } else { s.w };
    let height = if wide {
        available
    } else {
        available - if tall { 13 } else { 5 }
    };
    crate::scope::spectrum::draw(s, v, width, height);
    let spacing = v.snapshot().map_or_else(
        || "—".into(),
        |a| format!("{} Hz/bin", crate::scope::spectrum::bin_spacing(a.settings)),
    );
    let title = if v.player.is_none() {
        "Acquisition"
    } else {
        "Recorded"
    };
    if wide {
        let x = width + 1;
        let pad = usize::from(available >= 26);
        let gap = usize::from(tall);
        let info = if pad == 1 {
            8
        } else if available >= 21 {
            7
        } else {
            6
        };
        status_panel(s, v, Rect::new(x as u16, 1, 40, info as u16));
        let acq = 1 + info + gap;
        s.frame(
            Some(Section::SpectrumAcquisition),
            [x, acq, 40, 4 + pad],
            title,
            MINT,
            false,
        );
        sampling(s, v, x, acq + 1 + pad, 40);
        let channel = acq + 4 + pad + gap;
        s.frame(
            Some(Section::SpectrumChannel),
            [x, channel, 40, 3 + pad],
            "Channel",
            TRACE[v.target],
            false,
        );
        spectrum_channel(s, v, x, channel + 1 + pad, 40);
        let settings = channel + 3 + pad + gap;
        let h = (s.h - 1 - settings).min(8 + pad);
        s.frame(
            Some(Section::SpectrumSettings),
            [x, settings, 40, h],
            "Spectrum settings",
            TEXT,
            false,
        );
        let first = settings + 1 + pad;
        for (i, (label, value)) in [
            ("Window", "Rectangular"),
            ("Resolution", spacing.as_str()),
            ("Reference", "Peak dBV re 1 V"),
            ("DC", "Omitted"),
            ("Clipping", "Unverified"),
        ]
        .into_iter()
        .enumerate()
        {
            let row = first + i + usize::from(i >= 2 && h >= 8 + pad);
            s.text(
                x + INSET,
                row,
                crate::scope::style::MEASUREMENT_LABEL,
                label,
            );
            s.text(x + 19, row, TEXT, value);
        }
        if h >= 8 + pad {
            s.text(x + INSET, first + 2, DIVIDER, &"─".repeat(36));
        }
    } else {
        let y = height + 1;
        let right = s.w / 2;
        if tall {
            status_panel(s, v, Rect::new(0, y as u16, (right - 1) as u16, 8));
            s.frame(
                Some(Section::SpectrumAcquisition),
                [right, y, s.w - right, 5],
                title,
                MINT,
                false,
            );
            sampling(s, v, right, y + 2, s.w - right);
            s.frame(
                Some(Section::SpectrumChannel),
                [right, y + 5, s.w - right, 3],
                "Channel",
                TRACE[v.target],
                false,
            );
            spectrum_channel(s, v, right, y + 6, s.w - right);
            s.frame(
                Some(Section::SpectrumSettings),
                [0, y + 8, s.w, 5],
                "Spectrum settings",
                TEXT,
                false,
            );
            for (x, label, value) in [
                (2, "Window", "Rectangular"),
                (19, "Resolution", &spacing),
                (36, "Reference", "Peak dBV re 1 V"),
                (55, "DC", "Omitted"),
                (s.w - 13, "Clipping", "Unverified"),
            ] {
                s.text(x, y + 10, crate::scope::style::MEASUREMENT_LABEL, label);
                s.text(x, y + 11, TEXT, value);
            }
        } else {
            s.frame(
                Some(Section::SpectrumControls),
                [0, y, s.w, 5],
                "Spectrum controls",
                TEXT,
                false,
            );
            sampling(s, v, 0, y + 1, right - 1);
            spectrum_channel(s, v, right, y + 1, s.w - right);
            s.text(right + 2, y + 2, DIM, trigger_status(v));
            s.text(
                2,
                y + 3,
                DIM,
                &format!("Rectangular · {spacing} · Peak dBV"),
            );
            s.text(s.w - 35, y + 3, DIM, "DC omitted · Clipping unverified");
        }
    }
}

fn spectrum_channel(s: &mut Screen, v: &View, x: usize, y: usize, w: usize) {
    field(s, x + INSET, y, TRACE[v.target], "◇", "Source");
    let col = x + w - INSET - CONTROL_WIDTH;
    let other = Action::Target(1 - v.target);
    stepper(
        s,
        col,
        y,
        TRACE[v.target],
        if v.target == 0 { "CH1" } else { "CH2" },
        [(" ‹ ", other), (" › ", other)],
    );
    s.targets.add(col + 3, y, 11, other);
}

fn scope(s: &mut Screen, v: &View) {
    let body = Rect::new(0, 1, s.w as u16, (s.h - 2) as u16);
    let wide = s.w >= 108;
    let tall = s.buffer.area.height >= 34;
    let open = v.settings_open.unwrap_or(body.height >= 33);
    let settings_height = if !open {
        1
    } else if wide {
        7
    } else {
        5
    };
    // Short terminals open Settings over the bottom panels until dismissed.
    let minimum = if tall {
        33
    } else if wide {
        27
    } else {
        25
    };
    let overlay = open && body.height < minimum;
    let reserved = if overlay { 1 } else { settings_height };
    // Keep 22 rows for the controls and traces before adding the divider.
    let status_height = if tall {
        6 + u16::from(body.height - reserved >= 29)
    } else {
        0
    };
    let height = body.height - reserved - status_height;
    let sidebar = v.layout == Layout::Sidebar;
    // Give full-height title badges clearance before spending spare rows
    // between panels. Keep the control rows and measurement grid together.
    // Narrow layouts need ten rows for both traces and the voltage guide.
    let padded_height = if !wide {
        24
    } else if open {
        29
    } else {
        26
    };
    let clearance = u16::from(tall && height >= padded_height);
    let status_height = status_height + clearance;
    let height = height - clearance;
    let gap = u16::from(body.height >= 36 && height >= if wide { 29 } else { 26 });
    let trigger_rows = if v.adjustable() { 8 } else { 5 };
    let acquisition_height = 4 + clearance;
    let channel_height = if !sidebar {
        0
    } else if height == 20 || (wide && height < 22) {
        6
    } else {
        7 + clearance
    };
    let mut settings;
    let mut plot_area = if wide {
        let [plot, controls] = Split::horizontal([Fill(1), Length(40)])
            .spacing(1)
            .areas(body);
        let width = usize::from(controls.x);
        let title = if v.player.is_none() {
            "Acquisition"
        } else {
            "Recorded"
        };
        let available = height - acquisition_height - 2 * channel_height - 4 * gap;
        let trigger_height = available.min(trigger_rows + clearance);
        let lane_gap = if sidebar { gap } else { 0 };
        let [info, _, acq, _, trig, _, ch1, _, ch2, panel, _] = Split::vertical([
            Length(status_height),
            Length(gap),
            Length(acquisition_height),
            Length(gap),
            Length(trigger_height),
            Length(lane_gap),
            Length(channel_height),
            Length(lane_gap),
            Length(channel_height),
            Length(reserved),
            Fill(1),
        ])
        .areas(controls);
        settings = panel;
        sampling(s, v, width, usize::from(acq.y + clearance) + 1, 40);
        s.frame(
            Some(Section::Acquisition),
            bounds(acq),
            title,
            MINT,
            focused(v, Focus::Acquisition),
        );
        trigger(s, v, trig, clearance.into());
        if sidebar {
            for (i, r) in [ch1, ch2].into_iter().enumerate() {
                channel(s, v, i, bounds(r), true);
            }
        }
        if status_height > 0 {
            status_panel(s, v, info);
        }
        plot
    } else {
        // Stack Status above Acquisition so Trigger can use the full height
        // of both panels without reducing the space reserved for traces.
        let [plot, _, controls, _, lanes, panel] = Split::vertical([
            Fill(1),
            Length(gap),
            Length(acquisition_height + gap + status_height),
            Length(if sidebar { gap } else { 0 }),
            Length(channel_height),
            Length(reserved),
        ])
        .areas(body);
        settings = panel;
        let [left, right] = Split::horizontal([Length(body.width / 2 - 1), Fill(1)])
            .spacing(1)
            .areas(controls);
        let [info, _, acq] = Split::vertical([
            Length(status_height),
            Length(gap),
            Length(acquisition_height),
        ])
        .areas(left);
        sampling(
            s,
            v,
            0,
            usize::from(acq.y + 1 + clearance),
            acq.width.into(),
        );
        s.frame(
            Some(Section::Acquisition),
            bounds(acq),
            if v.player.is_none() {
                "Acquisition"
            } else {
                "Recorded"
            },
            MINT,
            focused(v, Focus::Acquisition),
        );
        let mut right = right;
        right.height = right.height.min(trigger_rows + clearance);
        trigger(s, v, right, clearance.into());
        if sidebar {
            channels(s, v, lanes, true);
        }
        if status_height > 0 {
            status_panel(s, v, info);
        }
        plot
    };
    if !sidebar {
        let rows = if plot_area.height >= 17 {
            4 + clearance
        } else {
            3
        };
        let [lanes, plot] = Split::vertical([Length(rows), Fill(1)]).areas(plot_area);
        channels(s, v, lanes, false);
        plot_area = plot;
    }
    // Leave enough room for both traces, cursor readout and time axis.
    let minimum = match v.layout {
        Layout::Sidebar => 10,
        Layout::OnPlot => 13,
        Layout::Top => 14,
    };
    let overview = match plot_area.height.saturating_sub(minimum) {
        0..=3 => 0,
        4 => 4,
        _ => 5,
    };
    if overview > 0 {
        let [preview, detail] = Split::vertical([Length(overview), Fill(1)]).areas(plot_area);
        s.frame(
            Some(Section::TimeOverview),
            bounds(preview),
            "Time Overview",
            TEXT,
            false,
        );
        plot::overview(s, v, preview);
        plot_area = detail;
    }
    let [_, plot_top, width, plot_height] = bounds(plot_area);
    // On short screens put the time origin on the first title row.
    let shared = !v.overlay && plot_height <= 13;
    let inner = plot_height - 2 + usize::from(shared);
    let mut plot = Screen::new(((width - 2) as u16, inner as u16));
    let split = waveform(&mut plot, v, width - 2, 0, inner);
    let first = plot_top + usize::from(!shared);
    let header = shared.then(|| plot.buffer.content[..plot.w].to_vec());
    s.inset(1, first, plot);
    if let Some(gap) = split {
        let second = first + gap + 1;
        for (i, (y, h)) in [
            (plot_top, second - plot_top),
            (second, plot_top + plot_height - second),
        ]
        .into_iter()
        .enumerate()
        {
            s.frame(
                Some(Section::Trace(i)),
                [0, y, width, h],
                if i == 0 { "CH1" } else { "CH2" },
                TRACE[i],
                focused(v, Focus::Plot) && v.target == i,
            );
            s.targets.add(2, y, 7, Action::Target(i));
        }
        if let Some(header) = header {
            for (x, c) in header.into_iter().enumerate().skip(11) {
                if c.symbol() != " " || c.bg != rgb(BASE) {
                    s.buffer.content[plot_top * s.w + x + 1] = c;
                }
            }
        }
    } else {
        s.frame(
            Some(Section::Overlay),
            [0, plot_top, width, plot_height],
            "Waveform",
            TEXT,
            focused(v, Focus::Plot),
        );
    }
    // An overlay can cover the trigger field, including after a resize.
    // Keep the user's expansion choice for when the modal edit finishes.
    if overlay && v.edit.is_none() {
        settings.y = settings.bottom() - settings_height;
        settings.height = settings_height;
        s.targets.clear_area(settings);
        ratatui::widgets::Clear.render(settings, &mut s.buffer);
        s.buffer
            .set_style(settings, Style::new().fg(rgb(TEXT)).bg(rgb(PANEL)));
    }
    crate::scope::style::settings_panel(s, v, settings);
}

fn bounds(r: Rect) -> [usize; 4] {
    [r.x, r.y, r.width, r.height].map(usize::from)
}

fn channels(s: &mut Screen, v: &View, area: Rect, measure: bool) {
    let pair: [Rect; 2] = Split::horizontal([Length(area.width / 2 - 1), Fill(1)])
        .spacing(1)
        .areas(area);
    for (i, r) in pair.into_iter().enumerate() {
        channel(s, v, i, bounds(r), measure);
    }
}

fn channel(s: &mut Screen, v: &View, i: usize, rect: [usize; 4], measure: bool) {
    let [x, y, w, h] = rect;
    let ink = TRACE[i];
    let lane = &v.lanes[i];
    let surface = v.appearance.tint.surface(i);
    for row in y..y + h {
        s.fill(x, row, w, surface);
    }
    let stacked = if measure { h >= 7 } else { h >= 4 };
    let pad = INSET;
    let a = x + pad;
    let b = x + w - pad - CONTROL_WIDTH;
    let first = y + 1 + usize::from(h > if measure { 7 } else { 4 });
    for (j, (icon, label, value, down, up, dec, inc)) in [
        (
            "↕",
            "Scale",
            if stacked {
                format!("{} V/div", lane.volts())
            } else {
                lane.volts().to_string()
            },
            " − ",
            " + ",
            Action::Scale(i, -1),
            Action::Scale(i, 1),
        ),
        (
            "↨",
            "Position",
            if stacked {
                format!("{:+.2} div", lane.position())
            } else {
                format!("{:+.2}", lane.position())
            },
            " ↓ ",
            " ↑ ",
            Action::Move(i, -1),
            Action::Move(i, 1),
        ),
    ]
    .into_iter()
    .enumerate()
    {
        if j == 0 && v.raw(i) {
            s.text(
                a,
                first,
                ink,
                if v.player.is_some() {
                    "Fixed ADC: no V"
                } else {
                    "Fixed ADC"
                },
            );
            continue;
        }
        if stacked {
            let row = first + j;
            field(s, a, row, ink, icon, label);
            stepper(s, b, row, ink, &value, [(down, dec), (up, inc)]);
        } else {
            let tight = w < 37;
            let start = if j == 0 {
                a
            } else {
                x + w - 2 - if tight { 14 } else { 16 }
            };
            let tag = match (j, tight) {
                (0, true) => "V",
                (0, false) => "V/div",
                (_, true) => "P",
                _ => "Pos",
            };
            let col = field(s, start, first, ink, icon, tag);
            s.button(col, first, ink, down.trim(), dec);
            let n = if j == 0 { 5 } else { 7 } - usize::from(s.nerd_icons);
            s.text(col + 1, first, TEXT, &format!("{value:^n$}"));
            s.button(col + n + 1, first, ink, up.trim(), inc);
        }
    }
    if measure {
        let divider = first + 1 + usize::from(stacked);
        s.text(a, divider, DIVIDER, &"─".repeat(w - 2 * pad));
        // Keep columns stable even when a reading is unavailable.
        let widths = if v.raw(i) {
            [10, 4, 10, 4]
        } else {
            [6, 8, 6, 5]
        };
        let spare = w - 2 * pad - widths.iter().sum::<usize>();
        let mut offset = 0;
        for (j, (label, value)) in (if v.raw(i) {
            ["P–P", "Freq", "Mean", "Duty"]
        } else {
            ["Vpp", "Freq", "Vmean", "Duty"]
        })
        .into_iter()
        .zip(readings(v, i))
        .enumerate()
        {
            let col = a + offset + j * spare / 3;
            s.text(
                col,
                divider + 1,
                crate::scope::style::MEASUREMENT_LABEL,
                label,
            );
            s.text(col, divider + 2, TEXT, &value);
            offset += widths[j];
        }
    }
    let title = if i == 0 { "CH1" } else { "CH2" };
    s.frame(
        Some(Section::Channel(i)),
        rect,
        title,
        ink,
        focused(v, Focus::Channel(i)),
    );
    s.targets.add(x + 2, y, title.len() + 4, Action::Target(i));
    if v.estimated() {
        s.button(
            x + 10,
            y,
            ink,
            &format!(" ×{} ", lane.factor),
            Action::Probe(i),
        );
        if let Some(m) = v.snapshot().and_then(|a| a.readings[i].as_ref()) {
            let rms = format!(" RMS {:.2} V ", m.statistics.rms);
            s.text(x + 16, y, ink, &rms);
            if m.quality.rail_hit {
                s.text(x + w - 7, y, TRACE[0], " Rail ");
            }
        }
    }
}

/// Return the first control column, leaving a space after the colon.
fn field(s: &mut Screen, x: usize, y: usize, ink: Ink, icon: &str, label: &str) -> usize {
    // Nerd Fonts v3 icons may extend into the next cell on non-Mono faces.
    let gap = if s.nerd_icons { "  " } else { " " };
    let icon = if s.nerd_icons {
        match icon {
            "≈" => "\u{f0430}", // pulse
            "↔" if label == "Time/div" => "\u{f0150}",
            "↔" => "\u{f084e}",
            "◉" => "\u{f062e}",
            "◇" => "\u{f062c}",
            "↗" => "\u{f0535}",
            "↕" if ink == VIOLET => "\u{f0241}",
            "↕" => "\u{f084f}",
            "↨" => "\u{f04e2}",
            _ => icon,
        }
    } else {
        icon
    };
    let line = Line::from(vec![
        Span::styled(icon, rgb(ink)),
        Span::styled(format!("{gap}{label}:"), rgb(DIM)),
    ]);
    s.buffer
        .set_line(x as u16, y as u16, &line, line.width() as u16);
    x + line.width() + 1
}

fn stepper(
    s: &mut Screen,
    x: usize,
    y: usize,
    accent: Ink,
    value: &str,
    ends: [(&str, Action); 2],
) {
    let [left, center, right] = Split::horizontal([Length(3), Fill(1), Length(3)])
        .areas(Rect::new(x as u16, y as u16, 17, 1));
    for (area, (label, action)) in [left, right].into_iter().zip(ends) {
        s.button(area.x.into(), area.y.into(), accent, label, action);
    }
    Line::styled(value, rgb(TEXT))
        .centered()
        .render(center, &mut s.buffer);
}

fn sampling(s: &mut Screen, v: &View, x: usize, y: usize, w: usize) {
    let pad = INSET;
    let col = x + w - pad - CONTROL_WIDTH;
    field(s, x + pad, y, MINT, "≈", "Sample rate");
    if v.player.is_none() && v.rate_available() {
        let value = format!("{} MSa/s", v.settings.rate_hz / 1_000_000);
        selector(s, col, y, MINT, &value, Action::Rate);
    } else {
        rate(s, v, col, y);
    }
    if v.tab == Tab::Spectrum {
        if v.indexed() {
            s.text(x + pad, y + 1, DIM, "Span unavailable");
            return;
        }
        field(s, x + pad, y + 1, MINT, "↔", "Span");
        stepper(
            s,
            col,
            y + 1,
            MINT,
            &format!("{} kHz", crate::scope::view::SPANS_KHZ[v.span]),
            [(" − ", Action::Span(-1)), (" + ", Action::Span(1))],
        );
        return;
    }
    field(
        s,
        x + pad,
        y + 1,
        MINT,
        "↔",
        if v.indexed() { "Sa/div" } else { "Time/div" },
    );
    let value = if v.indexed() {
        format!("{} Sa", v.samples_per_div())
    } else {
        format!("{} µs", v.time_us())
    };
    stepper(
        s,
        col,
        y + 1,
        MINT,
        &value,
        [(" − ", Action::Time(-1)), (" + ", Action::Time(1))],
    );
}

// Both adjustments use the same 3 + 11 + 3 columns as the channel controls.
// Only the end buttons have a fill, so adjacent rows remain distinct.
fn adjustment(s: &mut Screen, v: &View, x: usize, y: usize, voltage: bool) {
    let (left, right, dec, inc, click, value) = if voltage {
        let value = match &v.edit {
            Some(t) if t.len() > 8 => "Too long".to_owned(),
            Some(t) => format!("{t}▏ V"),
            None => format!("{:.2} V", v.config.level_v),
        };
        (
            " − ",
            " + ",
            Action::Level(-1),
            Action::Level(1),
            Action::Edit,
            value,
        )
    } else {
        (
            " ← ",
            " → ",
            Action::Shift(-1),
            Action::Shift(1),
            Action::Center,
            format!("{}%", v.percent),
        )
    };
    stepper(s, x, y, VIOLET, &value, [(left, dec), (right, inc)]);
    s.targets.add(x + 3, y, 11, click);
}

fn selector(s: &mut Screen, x: usize, y: usize, accent: Ink, value: &str, action: Action) {
    let previous = match action {
        Action::Rate => Action::PreviousRate,
        Action::Mode => Action::PreviousMode,
        // Source and edge each have only two choices.
        other => other,
    };
    s.button(x, y, accent, " ‹ ", previous);
    s.text(x + 3, y, TEXT, &format!("{value:^11}"));
    s.button(x + 14, y, accent, " › ", action);
    s.targets.add(x + 3, y, 11, action);
}

fn compact_selectors(s: &mut Screen, v: &View, x: usize, y: usize) {
    for (j, (_, value, action)) in selectors(v).into_iter().enumerate() {
        let col = x + [0, 12, 19][j] + j * usize::from(s.nerd_icons);
        let value = value.strip_prefix("CH").unwrap_or(&value);
        let button = field(s, col, y, VIOLET, ["◉", "◇", "↗"][j], ["M", "S", "E"][j]);
        s.button(button, y, TEXT, value, action);
    }
    if !s.nerd_icons && v.config.mode == Mode::Single {
        s.button(x + 33, y, VIOLET, "Arm", Action::Arm);
    }
}

fn compact_adjustments(s: &mut Screen, v: &View, x: usize, end: usize, row: usize) {
    let minus = field(s, x, row, VIOLET, "↕", "V");
    s.button(minus, row, VIOLET, "−", Action::Level(-1));
    let value = v
        .edit
        .as_ref()
        .map_or_else(|| format!("{:.2}", v.config.level_v), |t| format!("{t}▏"));
    s.text(minus + 1, row, TEXT, &format!("{value:^11}"));
    s.targets.add(minus + 1, row, 11, Action::Edit);
    s.button(minus + 12, row, VIOLET, "+", Action::Level(1));
    field(
        s,
        end - 17 - usize::from(s.nerd_icons),
        row,
        VIOLET,
        "↔",
        "Pre",
    );
    s.button(end - 10, row, VIOLET, "←", Action::Shift(-1));
    s.button(
        end - 9,
        row,
        TEXT,
        &format!("{:^6}", format!("{}%", v.percent)),
        Action::Center,
    );
    s.button(end - 3, row, VIOLET, "→", Action::Shift(1));
}

fn trigger(s: &mut Screen, v: &View, area: Rect, clearance: usize) {
    let [x, y, w, h] = bounds(area);
    let clearance = clearance.min(h.saturating_sub(if v.adjustable() { 4 } else { 5 }));
    let left = x + INSET;
    let first = y + 1 + clearance;
    let title = if v.adjustable() {
        "Trigger"
    } else {
        "Time zero"
    };
    if h == 4 + clearance && v.adjustable() {
        compact_selectors(s, v, left, first);
        compact_adjustments(s, v, left, x + w, first + 1);
    } else if v.adjustable() {
        let controls = x + w - INSET - CONTROL_WIDTH;
        let vertical = h >= 7 + clearance;
        let divider = h >= 8 + clearance || h == 6 + clearance;
        if vertical {
            for (j, (label, value, a)) in selectors(v).into_iter().enumerate() {
                let row = first + j;
                field(s, left, row, VIOLET, ["◉", "◇", "↗"][j], label);
                selector(s, controls, row, VIOLET, &value, a);
            }
        } else {
            compact_selectors(s, v, left, first);
        }
        let row = first + if vertical { 3 } else { 1 } + usize::from(divider);
        if divider {
            s.text(left, row - 1, DIVIDER, &"─".repeat(w - 2 * INSET));
        }
        field(s, left, row, VIOLET, "↕", "Level");
        adjustment(s, v, controls, row, true);
        let pre = row + 1;
        let arm = (vertical || s.nerd_icons) && v.config.mode == Mode::Single;
        field(
            s,
            left,
            pre,
            VIOLET,
            "↔",
            if arm { "Pre" } else { "Pre-trigger" },
        );
        if arm {
            s.button(controls - 6, pre, VIOLET, " Arm ", Action::Arm);
        }
        adjustment(s, v, controls, pre, false);
    } else if h == 4 {
        context(s, v, left, y + 1);
        origin(s, v, x + 24, y + 1);
    } else {
        origin(s, v, left, first);
        context(s, v, left, first + 1);
    }
    s.frame(
        Some(Section::Trigger),
        bounds(area),
        title,
        VIOLET,
        focused(v, Focus::Trigger),
    );
    if v.adjustable() && h == 4 + clearance && s.nerd_icons && v.config.mode == Mode::Single {
        s.button(x + 14, y, VIOLET, " Arm ", Action::Arm);
    }
}
