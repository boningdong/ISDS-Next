use super::{cells::*, input::Action, view::Tab};
use crossterm::event::KeyCode;

pub struct Palette {
    pub replay: bool,
    pub failed: bool,
    ready: bool,
    adjustable: bool,
    rate: bool,
    stale_rate: bool,
    indexed: bool,
    offline: bool,
    playing: bool,
    recording: bool,
    tab: Tab,
    query: String,
    selected: usize,
}

impl Palette {
    pub fn new(view: &super::view::View) -> Self {
        Self {
            recording: view.library.recording(),
            tab: view.tab,
            offline: view.offline,
            replay: view.player.is_some(),
            playing: view.player.as_ref().is_some_and(|p| p.transport.playing()),
            failed: false,
            ready: view.snapshot().is_some(),
            adjustable: view.adjustable(),
            rate: view.rate_available(),
            stale_rate: false,
            indexed: view.indexed(),
            query: String::new(),
            selected: 0,
        }
    }
    fn matches(&self, held: bool) -> impl Iterator<Item = (&'static str, &'static str, Action)> {
        let query = self.query.to_ascii_lowercase();
        [
            (
                "Space",
                if self.replay {
                    if self.playing { "Pause" } else { "Play" }
                } else if held {
                    "Resume"
                } else {
                    "Freeze"
                },
                if self.replay {
                    Action::Play(!self.playing)
                } else {
                    Action::Hold
                },
            ),
            ("V", "Next view", Action::NextView),
            ("R", "Return to live", Action::Return),
            (
                "R",
                if self.recording {
                    "Stop recording"
                } else {
                    "Start recording"
                },
                Action::Record,
            ),
            ("f", "Cycle sample rate", Action::Rate),
            ("=", "Increase span", Action::Span(1)),
            ("-", "Decrease span", Action::Span(-1)),
            ("L", "Cycle channel layouts", Action::Cycle),
            ("M", "Overlay / split traces", Action::Overlay),
            ("C", "Toggle cursors", Action::Cursors),
            ("T", "Change trigger edge", Action::Edge),
            ("[", "Lower trigger", Action::Level(-1)),
            ("]", "Raise trigger", Action::Level(1)),
            ("1", "Keyboard targets CH1", Action::Target(0)),
            ("2", "Keyboard targets CH2", Action::Target(1)),
        ]
        .into_iter()
        .filter(|(_, _, action)| match action {
            Action::Span(_) => !self.indexed && self.tab == Tab::Spectrum,
            Action::Hold | Action::NextView => true,
            Action::Play(_) => self.ready,
            Action::Return => self.replay && !self.offline,
            Action::Record => !self.replay,
            Action::Edge | Action::Level(_) => self.adjustable && self.tab == Tab::Scope,
            Action::Rate => self.rate && self.tab != Tab::Recordings,
            Action::Target(_) => self.tab != Tab::Recordings,
            _ => self.tab == Tab::Scope,
        })
        .filter(move |(key, name, _)| {
            format!("{key} {name}")
                .to_ascii_lowercase()
                .contains(&query)
        })
    }

    pub fn lock_rate(&mut self) {
        // Preserve the other row indices even for a queued click.
        self.stale_rate = true;
    }
    pub fn opened_while_recording(&self) -> bool {
        self.recording
    }

    pub fn action(&self, held: bool, recording: bool, index: usize) -> Option<Action> {
        // Never reinterpret a painted Stop or its row index after completion.
        // Text remains in this palette until Esc.
        if self.failed || self.recording != recording {
            return None;
        }
        self.matches(held)
            .nth(index)
            .map(|(_, _, a)| a)
            .filter(|a| !self.stale_rate || *a != Action::Rate)
    }
    pub fn selection(&self, held: bool) -> usize {
        self.selected
            .min(self.matches(held).count().saturating_sub(1))
    }

    pub fn key(&mut self, key: KeyCode, held: bool) {
        self.selected = self.selection(held);
        match key {
            KeyCode::Up => self.selected = self.selected.saturating_sub(1),
            KeyCode::Down => {
                let last = self.matches(held).count().saturating_sub(1);
                self.selected = (self.selected + 1).min(last);
            }
            KeyCode::Backspace => {
                self.query.pop();
                self.selected = 0;
            }
            KeyCode::Char(c) if self.query.len() < 40 && (c.is_ascii_graphic() || c == ' ') => {
                self.query.push(c);
                self.selected = 0;
            }
            _ => {}
        }
    }

    pub fn draw(&self, s: &mut Screen, held: bool, library: &super::recording::Library) {
        let x = (s.w - 52) / 2;
        let y = (s.h - 15) / 2;
        s.targets = Default::default();
        let blank = " ".repeat(52);
        for row in y..y + 18 {
            s.fill(x, row, 52, PANEL);
            s.text(x, row, TEXT, &blank);
        }
        s.text(x + 2, y + 1, TRACE[1], "ISDS Next / Commands");
        s.text(x + 2, y + 2, TEXT, &format!(": {}▏", self.query));
        if self.failed {
            s.text(
                x + 2,
                y + 4,
                super::library::RED,
                "Replay failed. Esc closes search.",
            );
            return;
        }
        if self.recording != library.recording() {
            s.text(
                x + 2,
                y + 4,
                if library.failure.is_some() {
                    super::library::RED
                } else {
                    TRACE[1]
                },
                library.completion_message(),
            );
            s.text(
                x + 2,
                y + 6,
                TEXT,
                "Esc to close. Reopen Commands for new actions.",
            );
            return;
        }
        let selected_index = self.selection(held);
        let mut count = 0;
        for (i, (key, name, action)) in self.matches(held).enumerate() {
            let selected = i == selected_index;
            let mark = if selected { '▸' } else { ' ' };
            let row = y + 4 + i;
            count += 1;
            if action == Action::Rate && self.stale_rate {
                s.text(x + 2, row, DIM, "Rate locked · reopen Commands");
                continue;
            }
            s.button(
                x + 2,
                row,
                if selected { TRACE[1] } else { TEXT },
                &format!("{mark} {key:<7}{name:<39}"),
                Action::Choose(i),
            );
            if !selected {
                s.fill(x + 2, row, 48, PANEL);
            }
        }
        if count == 0 {
            s.text(x + 3, y + 4, DIM, "No matches");
        }
        s.text(x + 2, y + 17, DIM, "↑ ↓ Select   Enter Apply   Esc Close");
    }
}
