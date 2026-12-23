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
    if compact {
        s.targets.clear_row(row);
        s.text(0, row, DIM, &" ".repeat(s.w));
    }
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
    // The compact session row replaces the ordinary Scope footer. Reserve the
    // keyboard target before placing optional shortcuts and transport details.
    if compact && v.edit.is_none() && v.palette.is_none() {
        super::display::channel_target(s, v, x);
        x += 9;
    }
    if compact && let Some(message) = v.notice {
        // A rejected rate draft can arrive while a different peer holds control.
        // Never erase the operator's route to reclaim that grant.
        s.text(x, row, TRACE[0], message);
    } else if compact
        && (v.palette.is_some()
            || v.edit.is_some()
            || v.player.is_some()
            || v.library.active.is_some()
            || v.library.failure.is_some())
    {
        if let Some(p) = &v.player {
            let label = super::display::replay_label(p, s.w - x);
            s.text(x, row, VIOLET, &label);
            if v.palette.is_none() && x + label.len() + 13 <= s.w {
                s.button(s.w - 12, row, TEXT, ": Commands", Action::Commands);
            }
        } else if v.library.failure.is_some() {
            s.text(x, row, RED, "Recording error · See Recordings");
        } else if v.palette.is_some() {
            s.text(x, row, DIM, "Type to search   Esc Close   Ctrl-C Quit");
        } else if let Some(edit) = &v.edit {
            let hint = if super::input::decimal(edit).is_some() {
                "Enter Apply   Esc Cancel"
            } else {
                "Enter a decimal voltage   Esc Cancel"
            };
            s.text(x, row, VIOLET, hint);
        } else if let Some((capture, _)) = &v.library.active {
            s.text(x, row, RED, &capture.path);
        }
    } else {
        s.text(x, row, TEXT, &accepted);
        if compact && s.w >= x + accepted.chars().count() + 12 {
            s.button(s.w - 12, row, TEXT, ": Commands", Action::Commands);
        }
    }
    if s.usable() {
        if let Some(a) = v.snapshot() {
            let m = a.frame.metadata();
            let origin = match m.id.origin {
                Origin::Device => "device",
                Origin::Simulated => "simulated",
            };
            let confirmed = if m.applied.is_none() { "?" } else { "" };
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
                &format!(
                    "Shown {origin}:{}:{}  {} Hz{confirmed} ×{}",
                    m.id.session, m.id.number, a.settings.rate_hz, a.settings.samples_per_channel
                ),
            );
        }
        if !compact && let Some(message) = v.notice {
            let start = s.w - message.len() - 1;
            if start > x + accepted.chars().count() {
                s.text(start, row, TRACE[0], message);
            } else {
                // Even at 80 columns keep the full capture ID and settings intact.
                let y = s.h - 1;
                s.fill(0, y, s.w, PANEL);
                s.text(0, y, TEXT, &" ".repeat(s.w));
                s.text(1, y, TRACE[0], message);
                s.targets.clear_row(y);
            }
        }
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
