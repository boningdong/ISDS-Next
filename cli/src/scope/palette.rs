use ratatui::{
    layout::Rect,
    style::{Modifier, Style},
    text::{Line, Span},
    widgets::{Clear, List, ListState, StatefulWidget, Widget},
};

use super::{cells::*, input::Action, view::Tab};
use crossterm::event::KeyCode;

pub struct Palette {
    pub replay: bool,
    pub failed: bool,
    ready: bool,
    adjustable: bool,
    probe: Option<usize>,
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
            probe: view.estimated().then_some(view.target),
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
            (
                "x",
                "Toggle selected probe ×1/×10",
                Action::Probe(self.probe.unwrap_or(0)),
            ),
            ("T", "Change trigger edge", Action::Edge),
            ("[", "Lower trigger", Action::Level(-1)),
            ("]", "Raise trigger", Action::Level(1)),
            ("1", "Keyboard targets CH1", Action::Target(0)),
            ("2", "Keyboard targets CH2", Action::Target(1)),
        ]
        .into_iter()
        .filter(|(_, _, action)| match action {
            Action::Probe(_) => self.probe.is_some() && self.tab == Tab::Scope,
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
        let y = (s.h - 19) / 2;
        s.targets = Default::default();
        // Keep the search field stationary while the result list shrinks.
        let rows = self.matches(held).count().clamp(3, 13);
        let area = Rect::new(x as u16, y as u16, 52, (rows + 6) as u16);
        s.commands = Some(area);
        Clear.render(area, &mut s.buffer);
        s.buffer
            .set_style(area, Style::new().bg(rgb(PANEL)).fg(rgb(TEXT)));
        s.frame(None, [x, y, 52, rows + 6], "Commands", VIOLET, true);
        s.text(x + 2, y + 1, VIOLET, "Search:");
        s.text(x + 10, y + 1, TEXT, &format!("{}▏", self.query));
        s.text(x + 2, y + 2, super::style::DIVIDER, &"─".repeat(48));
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
        let results = Rect::new(area.x + 2, area.y + 3, 48, rows as u16);
        let items: Vec<_> = self
            .matches(held)
            .map(|(key, name, action)| {
                if action == Action::Rate && self.stale_rate {
                    return Line::styled("Rate locked · reopen Commands", rgb(DIM));
                }
                Line::from(vec![
                    Span::styled(format!("{key:<8}"), rgb(TRACE[1])),
                    Span::raw(name),
                ])
            })
            .collect();
        let count = items.len();
        if count == 0 {
            s.text(
                x + 2,
                y + 4,
                DIM,
                "No matches. Backspace to broaden the search.",
            );
        } else {
            let mut state = ListState::default().with_selected(Some(self.selection(held)));
            let list = List::new(items)
                .highlight_symbol("▸ ")
                .highlight_style(Style::new().bg(rgb(0x243748)).add_modifier(Modifier::BOLD));
            StatefulWidget::render(list, results, &mut s.buffer, &mut state);
            for (row, index) in (state.offset()..count)
                .take(results.height.into())
                .enumerate()
            {
                s.targets.add(x + 2, y + 3 + row, 48, Action::Choose(index));
            }
        }
        s.text(x + 2, y + rows + 3, super::style::DIVIDER, &"─".repeat(48));
        s.text(
            x + 2,
            y + rows + 4,
            DIM,
            "↑ ↓ Select   Enter Apply   Esc Close",
        );
    }
}
