use super::view::{Layout, SCALES, SPANS_KHZ, TIMES_US, Tab as ViewTab, View};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEventKind,
};
use isds_acquisition::trigger::{Edge, Mode};

fn quit(key: KeyEvent, searching: bool) -> bool {
    if key.modifiers.contains(KeyModifiers::CONTROL) {
        return key.code == KeyCode::Char('c');
    }
    !searching
        && key.code == KeyCode::Char('q')
        && !key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
}

pub fn exit_requested(event: &Event) -> bool {
    matches!(event,Event::Key(key) if key.kind!=KeyEventKind::Release && quit(*key,false))
}

pub fn interrupted(event: &Event) -> bool {
    matches!(event, Event::Key(key) if key.kind != KeyEventKind::Release && key.modifiers.contains(KeyModifiers::CONTROL) && quit(*key, false))
}

pub fn escape_pressed(event: &Event) -> bool {
    matches!(event, Event::Key(key) if key.kind == KeyEventKind::Press && key.code == KeyCode::Esc)
}

pub fn confirm(event: &Event) -> bool {
    matches!(event,Event::Key(k) if k.kind == KeyEventKind::Press && matches!(k.code,KeyCode::Char('y'|'Y')) && !k.modifiers.intersects(KeyModifiers::CONTROL|KeyModifiers::ALT|KeyModifiers::SUPER))
}

pub fn small(v: &mut View, event: &Event) -> bool {
    if v.palette.is_some() {
        if escape_pressed(event) {
            v.palette = None;
        }
        return interrupted(event);
    }
    if v.library.recording() && record_requested(event) {
        v.library.requested = true;
    }
    exit_requested(event)
}

pub fn record_requested(event: &Event) -> bool {
    matches!(event, Event::Key(key) if key.kind == KeyEventKind::Press
        && matches!(key.code, KeyCode::Char('r' | 'R'))
        && !key.modifiers.intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::CONTROL))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Reclaim,
    Play(bool),
    Open(u64),
    SelectCapture(usize),
    Seek { left: usize, last: usize },
    Return,
    Record,
    NextView,
    Tab(ViewTab),
    Span(i8),
    Commands,
    Choose(usize),
    Cursors,
    Target(usize),
    Probe(usize),
    Layout(Layout),
    Cycle,
    Overlay,
    Rate,
    PreviousRate,
    Time(i8),
    Scale(usize, i8),
    Move(usize, i8),
    Mode,
    PreviousMode,
    Source,
    Edge,
    Level(i8),
    Tint(i8),
    LabelShape,
    Corners(Option<super::style::Section>),
    Icons,
    Motion,
    TriggerLine,
    LevelMarker,
    Settings(bool),
    Theme,
    Edit,
    Shift(i8),
    Center,
    Arm,
    Hold,
    Origin { left: usize, last: usize },
    Voltage { top: usize, last: usize },
}

#[derive(Default)]
pub struct Targets(Vec<(usize, usize, usize, Action)>);
impl Targets {
    pub fn move_header(&mut self, row: usize) {
        for target in &mut self.0 {
            if target.1 == 0 {
                target.1 = row;
            }
        }
    }
    pub fn clear_area(&mut self, area: ratatui::layout::Rect) {
        self.0.retain(|&(x, y, n, _)| {
            y < area.y as usize
                || y >= area.bottom() as usize
                || x + n <= area.x as usize
                || x >= area.right() as usize
        });
    }
    pub fn retain_choices(&mut self) {
        self.0.retain(|entry| matches!(entry.3, Action::Choose(_)));
    }
    pub fn append(&mut self, dx: usize, dy: usize, other: Self) {
        for (x, y, len, mut action) in other.0 {
            match &mut action {
                Action::Origin { left, last } | Action::Seek { left, last } => {
                    *left += dx;
                    *last += dx;
                }
                Action::Voltage { top, last } => {
                    *top += dy;
                    *last += dy;
                }
                _ => {}
            }
            self.add(x + dx, y + dy, len, action);
        }
    }
    pub fn shift_body(&mut self, rows: usize) {
        for (_, y, _, action) in &mut self.0 {
            if *y != 0 {
                *y += rows;
            }
            if let Action::Voltage { top, last } = action {
                *top += rows;
                *last += rows;
            }
        }
    }
    pub fn add(&mut self, x: usize, y: usize, len: usize, a: Action) {
        self.0.push((x, y, len, a))
    }
    pub fn at(&self, x: usize, y: usize) -> Option<Action> {
        self.0
            .iter()
            .find(|&&(left, row, n, _)| row == y && (left..left + n).contains(&x))
            .map(|t| t.3)
    }
}

#[derive(Default)]
pub struct Input {
    pub targets: Targets,
    drag: Option<Action>,
}
impl Input {
    pub fn reclaim(&self, event: &Event) -> bool {
        match event {
            Event::Key(k) => {
                k.kind == KeyEventKind::Press
                    && k.modifiers == KeyModifiers::CONTROL
                    && k.code == KeyCode::Char('g')
            }
            Event::Mouse(m) if m.kind == MouseEventKind::Down(MouseButton::Left) => {
                self.targets.at(m.column.into(), m.row.into()) == Some(Action::Reclaim)
            }
            _ => false,
        }
    }
    pub fn event(&mut self, v: &mut View, event: Event) -> bool {
        use MouseEventKind::*;
        match event {
            Event::Resize(w, h) => {
                *self = Self::default();
                if !super::cells::usable((w, h)) {
                    v.shrink();
                }
            }
            Event::FocusLost => self.drag = None,
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                self.drag = None;
                let quit = v.key(key);
                self.targets = Targets::default();
                return quit;
            }
            Event::Mouse(m) if !v.help && v.edit.is_none() => {
                let (x, y) = (usize::from(m.column), usize::from(m.row));
                match m.kind {
                    Down(MouseButton::Left) => {
                        self.drag = None;
                        if let Some(a) = self.targets.at(x, y) {
                            match a {
                                Action::Seek { left, last } => {
                                    v.seek_at(x, left, last);
                                    self.drag = Some(a);
                                }
                                Action::Origin { .. } | Action::Voltage { .. } => {
                                    self.drag = Some(a)
                                }
                                _ => {
                                    v.apply(a);
                                    self.targets = Targets::default();
                                }
                            }
                        }
                    }
                    Drag(MouseButton::Left) => match self.drag {
                        Some(Action::Seek { left, last }) => v.seek_at(x, left, last),
                        Some(Action::Origin { left, last }) => {
                            v.percent = (((x.clamp(left, last) - left) * 100 + (last - left) / 2)
                                / (last - left)) as u8;
                        }
                        Some(Action::Voltage { top, last }) if v.adjustable() => {
                            let lane = &v.lanes[usize::from(v.config.source - 1)];
                            let fraction = (y.clamp(top, last) - top) as f64 / (last - top) as f64;
                            v.set_level(lane.voltage(fraction, v.divisions()));
                        }
                        _ => {}
                    },
                    _ => self.drag = None,
                }
            }
            _ => {}
        }
        false
    }
}

fn step(index: &mut usize, delta: i8, len: usize) {
    *index = index.saturating_add_signed(delta.into()).min(len - 1)
}

pub fn decimal(text: &str) -> Option<f64> {
    text.parse::<f64>()
        .ok()
        .filter(|v| v.is_finite() && !text.contains(['e', 'E']))
}
impl View {
    fn focus_action(&mut self, action: Action) {
        use super::view::Focus::*;
        self.focus = match action {
            Action::Target(i) | Action::Probe(i) | Action::Scale(i, _) | Action::Move(i, _) => {
                self.target = i;
                Channel(i)
            }
            Action::Rate | Action::PreviousRate | Action::Time(_) | Action::Span(_) => Acquisition,
            Action::Mode
            | Action::PreviousMode
            | Action::Source
            | Action::Edge
            | Action::Level(_)
            | Action::Edit
            | Action::Arm
            | Action::Shift(_)
            | Action::Center
            | Action::Voltage { .. }
            | Action::Origin { .. } => Trigger,
            Action::Commands
            | Action::Choose(_)
            | Action::Tint(_)
            | Action::Icons
            | Action::Motion
            | Action::TriggerLine
            | Action::LevelMarker
            | Action::Theme
            | Action::Settings(_)
            | Action::Corners(_)
            | Action::LabelShape => return,
            _ => Plot,
        };
    }
    fn seek_at(&mut self, x: usize, left: usize, last: usize) {
        if let Some(p) = &mut self.player {
            let distance = (x.clamp(left, last) - left) as u128;
            let width = (last - left) as u128;
            let index =
                (u128::from(p.transport.total.saturating_sub(1)) * distance + width / 2) / width;
            p.transport
                .seek(1 + index as u64, std::time::Instant::now());
        }
    }
    pub fn shrink(&mut self) {
        // A write failure may arrive during a resize. Keep ownership of text
        // entered into a recording search until the user explicitly leaves it.
        if !self
            .palette
            .as_ref()
            .is_some_and(|p| p.opened_while_recording() || p.replay)
        {
            self.palette = None;
        }
    }

    fn set_level(&mut self, v: f64) {
        let limit = self.level_limit();
        self.config.level_v = (v.clamp(-limit, limit) * 100.).round() / 100.;
    }
    pub fn level_limit(&self) -> f64 {
        10. * f64::from(self.lanes[usize::from(self.config.source - 1)].factor)
    }
    fn apply(&mut self, a: Action) {
        if !self.adjustable()
            && matches!(
                a,
                Action::Rate
                    | Action::PreviousRate
                    | Action::Mode
                    | Action::PreviousMode
                    | Action::Source
                    | Action::Edge
                    | Action::Level(_)
                    | Action::Edit
                    | Action::Arm
            )
        {
            return;
        }
        self.focus_action(a);
        if matches!(
            a,
            Action::NextView | Action::Tab(_) | Action::Layout(_) | Action::Open(_)
        ) {
            self.setting = None;
        }
        match a {
            Action::Probe(i) => self.toggle_probe(i),
            Action::Tint(step) => self.appearance.tint.adjust(step),
            Action::LabelShape => self.appearance.title_shape = self.appearance.title_shape.next(),
            Action::Corners(section) => self.appearance.outlines.cycle(section),
            Action::Icons => self.appearance.nerd_icons = !self.appearance.nerd_icons,
            Action::Motion => self.appearance.motion = !self.appearance.motion,
            Action::TriggerLine => self.appearance.trigger_line.cycle(),
            Action::LevelMarker => self.appearance.level_marker.cycle(),
            Action::Settings(open) => {
                self.settings_open = Some(open);
                self.setting = None;
            }
            Action::Open(number) => self.open_saved(number),
            Action::SelectCapture(index) => self.library.selected = index,
            Action::Return => self.return_live(),
            Action::Play(playing) => {
                if let Some(p) = &mut self.player
                    && playing != p.transport.playing()
                {
                    p.transport.toggle(std::time::Instant::now());
                }
            }
            Action::Hold if self.player.is_some() => {
                if let Some(p) = &mut self.player {
                    p.transport.toggle(std::time::Instant::now())
                }
            }
            Action::Record if self.player.is_none() => self.library.requested = true,
            Action::NextView => {
                self.tab = match self.tab {
                    ViewTab::Scope => ViewTab::Spectrum,
                    ViewTab::Spectrum => ViewTab::Recordings,
                    ViewTab::Recordings => ViewTab::Scope,
                }
            }
            Action::Tab(tab) => self.tab = tab,
            Action::Span(d) if !self.indexed() => step(&mut self.span, d, SPANS_KHZ.len()),
            Action::Commands => self.palette = Some(super::palette::Palette::new(self)),
            Action::Choose(index) => {
                if let Some(action) = self
                    .palette
                    .as_ref()
                    .and_then(|p| p.action(self.held, self.library.recording(), index))
                {
                    self.palette = None;
                    self.apply(action);
                }
            }

            Action::Cursors => self.cursors.visible = !self.cursors.visible,
            Action::Layout(layout) => self.layout = layout,
            Action::Cycle => self.layout = self.layout.next(),
            Action::Overlay => self.overlay = !self.overlay,
            Action::Rate | Action::PreviousRate if self.rate_available() => {
                self.notice = None;
                let current = self
                    .rates
                    .iter()
                    .position(|r| *r == self.settings.rate_hz)
                    .expect("validated rate");
                self.settings.rate_hz = self.rates[(current
                    + if a == Action::PreviousRate {
                        self.rates.len() - 1
                    } else {
                        1
                    })
                    % self.rates.len()];
            }
            Action::Time(d) => step(&mut self.time, d, TIMES_US.len()),
            Action::Scale(i, d) if !self.raw(i) => step(&mut self.lanes[i].scale, d, SCALES.len()),
            Action::Move(i, d) => {
                self.lanes[i].quarters = (self.lanes[i].quarters + d).clamp(-8, 8)
            }
            Action::Mode | Action::PreviousMode => {
                self.config.mode = match (self.config.mode, a == Action::PreviousMode) {
                    (Mode::Auto, false) | (Mode::Single, true) => Mode::Normal,
                    (Mode::Normal, false) | (Mode::Auto, true) => Mode::Single,
                    (Mode::Single, false) | (Mode::Normal, true) => Mode::Auto,
                };
                self.resume();
            }
            Action::Source => {
                let old = self.level_limit();
                self.config.source = 3 - self.config.source;
                self.config.level_v *= self.level_limit() / old;
            }
            Action::Edge => {
                self.config.edge = match self.config.edge {
                    Edge::Rising => Edge::Falling,
                    Edge::Falling => Edge::Rising,
                }
            }
            Action::Level(d) => self.set_level(self.config.level_v + f64::from(d) * 0.05),
            Action::Edit => self.edit = Some(String::new()),
            Action::Shift(d) => self.percent = self.percent.saturating_add_signed(d * 2).min(100),
            Action::Center => self.percent = 50,
            Action::Arm if self.config.mode == Mode::Single => self.resume(),
            Action::Hold if self.held => self.resume(),
            Action::Hold if self.snapshot().is_some() => self.held = true,
            _ => {}
        }
    }
    pub fn key(&mut self, key: KeyEvent) -> bool {
        use KeyCode::*;
        if quit(key, self.palette.is_some() || self.edit.is_some()) {
            return true;
        }
        if key
            .modifiers
            .intersects(KeyModifiers::ALT | KeyModifiers::SUPER | KeyModifiers::CONTROL)
        {
            return false;
        }
        if let Some(palette) = &mut self.palette {
            match key.code {
                Esc => self.palette = None,
                Enter => {
                    let index = palette.selection(self.held);
                    self.apply(Action::Choose(index));
                }
                code => palette.key(code, self.held),
            }
            return false;
        }
        if let Some(text) = &mut self.edit {
            match key.code {
                Esc => self.edit = None,
                Enter => {
                    if let Some(level) = decimal(text) {
                        self.set_level(level);
                        self.edit = None
                    }
                }
                Backspace => {
                    text.pop();
                }
                Char(c) if text.len() < 8 && c.is_ascii_graphic() => {
                    text.push(c);
                }
                Char(_) if text.len() == 8 => text.push('!'),
                _ => {}
            }
            return false;
        }
        if self.setting.is_some()
            && self.tab == ViewTab::Scope
            && !self.help
            && self.appearance_key(key.code)
        {
            return false;
        }
        let shift = key.modifiers.contains(KeyModifiers::SHIFT);
        let i = self.target;
        match key.code {
            Char('?') => self.help = !self.help,
            Esc if self.help => self.help = false,
            _ if self.help => {}
            Char('p') if self.tab == ViewTab::Scope => {
                self.settings_open = Some(true);
                self.setting = Some(1);
            }
            F(3) => self.apply(Action::Corners(None)),
            F(4 | 5) => self.apply(Action::LabelShape),
            F(6) => self.apply(Action::Icons),
            F(8) => self.apply(Action::TriggerLine),
            F(9) => self.apply(Action::LevelMarker),
            F(10) if self.tab == ViewTab::Scope => self.apply(Action::Settings(
                !self.settings_open.unwrap_or(self.settings_expanded),
            )),
            Char('i') => self.apply(Action::Tint(0)),
            Char(',') => self.apply(Action::Tint(-1)),
            Char('.') => self.apply(Action::Tint(1)),
            Char('n') => self.apply(Action::Motion),
            Char(':') => self.apply(Action::Commands),
            Char('v' | 'V') => self.apply(Action::NextView),
            Char('r' | 'R') if record_requested(&Event::Key(key)) => {
                self.apply(if self.player.is_some() {
                    Action::Return
                } else {
                    Action::Record
                })
            }
            Char(' ') if key.kind == KeyEventKind::Press => self.apply(Action::Hold),
            _ if self.tab == ViewTab::Recordings => match key.code {
                PageDown | Down => {
                    self.library.selected =
                        (self.library.selected + 1).min(self.library.saved.len().saturating_sub(1))
                }
                PageUp | Up => {
                    self.library.selected = self.library.selected.saturating_sub(1);
                    self.library.offset = self.library.offset.min(self.library.selected);
                }
                Enter => {
                    if let Some(s) = self.library.saved.iter().rev().nth(self.library.selected) {
                        self.open_saved(s.capture.number);
                    }
                }
                _ => {}
            },
            PageUp | PageDown | Home | End if self.player.is_some() => {
                let t = &mut self.player.as_mut().unwrap().transport;
                match key.code {
                    PageUp => t.step(-1),
                    PageDown => t.step(1),
                    Home => t.seek(1, std::time::Instant::now()),
                    _ => t.seek(t.total, std::time::Instant::now()),
                }
            }
            PageUp => self.browse(-1),
            PageDown => self.browse(1),
            Char('1') => self.apply(Action::Target(0)),
            Char('2') => self.apply(Action::Target(1)),
            Char('f') => self.apply(Action::Rate),
            _ if self.tab == ViewTab::Spectrum => match key.code {
                Char('=') if !shift => self.apply(Action::Span(1)),
                Char('-') if !shift => self.apply(Action::Span(-1)),
                _ => {}
            },
            Char('l' | 'L') => self.apply(Action::Cycle),
            Char('m' | 'M') => self.apply(Action::Overlay),
            Esc => self.cursors.visible = false,
            Char('c' | 'C') => self.apply(Action::Cursors),
            Tab if self.cursors.visible => self.cursors.active ^= 1,
            Left | Right if shift && self.cursors.visible => self
                .cursors
                .move_active(if key.code == Left { -1 } else { 1 }),
            Up => self.apply(Action::Move(i, 1)),
            Down => self.apply(Action::Move(i, -1)),
            Char('=' | '+' | '-' | '_') => {
                let d = if matches!(key.code, Char('=' | '+')) {
                    1
                } else {
                    -1
                };
                self.apply(if shift || matches!(key.code, Char('+' | '_')) {
                    Action::Scale(i, d)
                } else {
                    Action::Time(d)
                })
            }
            Char('g') if key.kind == KeyEventKind::Press => self.apply(Action::Mode),
            Char('x') if self.estimated() => self.apply(Action::Probe(i)),
            Char('s') => self.apply(Action::Source),
            Char('t' | 'T') => self.apply(Action::Edge),
            Char('[') => self.apply(Action::Level(-1)),
            Char(']') => self.apply(Action::Level(1)),
            Char('e') => self.apply(Action::Edit),
            Left => self.apply(Action::Shift(-1)),
            Right => self.apply(Action::Shift(1)),
            Char('0') => self.apply(Action::Center),
            Char('a') if key.kind == KeyEventKind::Press => self.apply(Action::Arm),
            _ => {}
        }
        false
    }

    fn appearance_key(&mut self, code: KeyCode) -> bool {
        use KeyCode::*;
        let Some(i) = self.setting else {
            return false;
        };
        match code {
            Esc => self.apply(Action::Settings(false)),
            Up | BackTab => self.setting = Some(if i == 1 { 7 } else { i - 1 }),
            Down | Tab => self.setting = Some(i % 7 + 1),
            Char('b') if i == 1 => {
                self.border_target = (self.border_target + 1) % (super::style::PANELS.len() + 1)
            }
            Enter | Left | Right => {
                let panel = self
                    .border_target
                    .checked_sub(1)
                    .map(|index| super::style::PANELS[index]);
                let tint = match code {
                    Left => -1,
                    Right => 1,
                    _ => 0,
                };
                let action = match i {
                    1 => Action::Corners(panel),
                    2 => Action::LabelShape,
                    3 => Action::Icons,
                    4 => Action::Motion,
                    5 => Action::TriggerLine,
                    6 => Action::LevelMarker,
                    _ => Action::Tint(tint),
                };
                self.apply(action);
            }
            _ => return false,
        }
        true
    }
}
