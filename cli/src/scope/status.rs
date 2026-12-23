use super::{cells::*, input::Action, library::RED, view::View};
use isds_acquisition::Origin;
use isds_session::Snapshot;

pub fn draw(s: &mut Screen, v: &View, state: &Snapshot) {
    if s.h == 0 || s.w == 0 {
        return;
    }
    let role = if v.owner { "Owner" } else { "Attached" };
    let framed = s.usable() && !v.help && s.h >= 26;
    let compact = s.usable() && !framed && !v.help && v.tab == super::view::Tab::Scope;
    let row = if framed || compact {
        0
    } else {
        usize::from(s.usable())
    };
    let control = if state.controller == 0 {
        "Operator".into()
    } else {
        format!("AI #{}", state.controller)
    };
    let label = format!(" {role}  {control} ");
    let offset = if framed {
        17
    } else if compact {
        1
    } else {
        0
    };
    let row = if compact { s.h - 1 } else { row };
    let mut x = offset + label.len();
    s.text(
        offset,
        row,
        if state.controller == 0 { DIM } else { TRACE[0] },
        &label,
    );
    if state.controller != 0 {
        let reclaim = if s.w < 108 {
            " Reclaim "
        } else {
            " Ctrl-G Reclaim "
        };
        if x + reclaim.len() <= s.w {
            s.button(x, row, TRACE[0], reclaim, Action::Reclaim);
            x += reclaim.len();
        }
    }
    let pending = if state.pending || state.latest_revision != state.revision {
        " pending"
    } else {
        ""
    };
    let accepted = format!(
        "  Accepted {} MSa/s ×{}{}",
        state.rate_hz / 1_000_000,
        state.samples_per_channel,
        pending
    );
    if compact {
        super::display::footer(s, v, None, Some((x, &accepted)));
    } else {
        s.text(x, row, TEXT, &accepted);
    }
    if s.usable()
        && let Some(a) = v.snapshot()
    {
        let m = a.frame.metadata();
        let origin = match m.id.origin {
            Origin::Device => "device",
            Origin::Simulated => "simulated",
        };
        let confirmed = if m.applied.is_none() { "?" } else { "" };
        let shown = if a.estimated() {
            let rail = if a.readings.iter().flatten().any(|m| m.quality.rail_hit) {
                " Rail"
            } else {
                ""
            };
            format!("Est V · nominal time · gaps ? #{}{rail}", m.id.number)
        } else if a.indexed() && v.device && v.player.is_none() {
            format!("ADC · no valid scale #{}", m.id.number)
        } else {
            format!(
                "Shown {origin}:{}:{}  {} Hz{confirmed} ×{}",
                m.id.session, m.id.number, a.settings.rate_hz, a.settings.samples_per_channel
            )
        };
        s.text(
            1,
            if compact {
                1
            } else if framed {
                if s.h >= 28 { 1 } else { 2 }
            } else {
                2
            },
            DIM,
            &shown,
        );
    }
    if v.confirming {
        let y = s.h / 2;
        let note = if v.library.stopping {
            "Clients disconnect. Recording is stopping."
        } else if v.library.recording() {
            if v.interrupted {
                "Disconnect clients and discard recording"
            } else {
                "Disconnect clients and save healthy recording"
            }
        } else {
            "Attached clients will disconnect"
        };
        let prompt = if s.w < 40 {
            "End shared session? Y / Esc"
        } else {
            "End shared session?  Y end / Esc cancel"
        };
        for (i, line) in [prompt, note].iter().enumerate() {
            if y + i >= s.h {
                break;
            }
            s.fill(0, y + i, s.w, PANEL);
            s.text(0, y + i, RED, &" ".repeat(s.w));
            s.text(0, y + i, RED, line);
        }
    }
}
