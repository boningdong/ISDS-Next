use super::{cells::*, input::Action, library::RED, view::View};
use isds_acquisition::Origin;
use isds_session::Snapshot;

pub fn draw(s: &mut Screen, v: &View, state: &Snapshot) {
    if s.h == 0 || s.w == 0 {
        return;
    }
    let role = if v.owner { "Owner" } else { "Attached" };
    let row = usize::from(s.usable());
    let control = if state.controller == 0 {
        "Operator".into()
    } else {
        format!("AI #{}", state.controller)
    };
    let label = format!(" {role}  {control}");
    let mut x = label.len();
    s.text(
        0,
        row,
        if state.controller == 0 { DIM } else { TRACE[0] },
        &label,
    );
    if state.controller != 0 {
        let reclaim = " Ctrl-G Reclaim ";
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
    s.text(
        x,
        row,
        TEXT,
        &format!(
            "  Accepted {} MSa/s ×{}{}",
            state.rate_hz / 1_000_000,
            state.samples_per_channel,
            pending
        ),
    );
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
                2,
                DIM,
                &format!(
                    "Shown {origin}:{}:{}  {} Hz{confirmed} ×{}",
                    m.id.session, m.id.number, a.settings.rate_hz, a.settings.samples_per_channel
                ),
            );
        }
        if let Some(message) = v.notice {
            let start = s.w - message.len() - 1;
            s.fill(start, 2, message.len(), PANEL);
            s.text(start, 2, TRACE[0], message);
        }
    }
    if v.confirming {
        let y = s.h / 2;
        let note = if v.library.recording() {
            if v.interrupted {
                "Discard open recording"
            } else {
                "Save healthy recording"
            }
        } else {
            "Attached clients will disconnect"
        };
        for (i, line) in ["End shared session?  Y end / Esc cancel", note]
            .iter()
            .enumerate()
        {
            if y + i >= s.h {
                break;
            }
            s.fill(0, y + i, s.w, PANEL);
            s.text(0, y + i, RED, &" ".repeat(s.w));
            s.text(0, y + i, RED, line);
        }
    }
}
