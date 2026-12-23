//! RX23 uses the reference renderer's semantic colors until the final pass.
use super::{
    cells::*,
    display,
    input::Action,
    view::{Layout, Tab, View},
};
use ratatui::{
    layout::Rect,
    style::{Modifier, Style as Paint},
    text::{Line, Span},
    widgets::{Block, BorderType, Widget},
};
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

pub const BORDER: Ink = 0x505b67;
pub const DIVIDER: Ink = 0x424d59;
pub const MEASUREMENT_LABEL: Ink = 0xa6abb2;
pub const MINT: Ink = 0x91ddb5;
const GENERAL: Ink = 0xb2c6dc;
pub const TRIGGER: Ink = 0xed9374;
pub const LEVEL: Ink = 0xc7a2ff;
const GUIDE: Ink = 0x987ac5;

#[derive(Serialize, Deserialize, Default, Clone, Copy, PartialEq)]
pub enum LevelMarker {
    Slim,
    Tag,
    #[default]
    Soft,
    Arrow,
}

impl LevelMarker {
    pub fn cycle(&mut self) {
        *self = match self {
            Self::Slim => Self::Tag,
            Self::Tag => Self::Soft,
            Self::Soft => Self::Arrow,
            Self::Arrow => Self::Slim,
        };
    }
    pub fn control(self) -> &'static str {
        match self {
            Self::Slim => " F9 Slim  ",
            Self::Tag => " F9 Tag   ",
            Self::Soft => " F9 Soft  ",
            Self::Arrow => " F9 Arrow ",
        }
    }
    pub fn draw(
        self,
        s: &mut Screen,
        row: usize,
        volts: f64,
        direction: Option<char>,
        drag: Action,
    ) {
        // Eight cells fit "-10.00 V". Keep cell 8 clear and cell 9 on the axis side.
        let label = format!("{volts:>6.2} V");
        let arrow = direction.unwrap_or(match self {
            Self::Slim => '▸',
            Self::Arrow => '→',
            _ => '▶',
        });
        let ink = if matches!(self, Self::Tag) {
            BASE
        } else {
            LEVEL
        };
        s.text(0, row, ink, &label);
        s.text(8, row, LEVEL, " ");
        s.put(9, row, LEVEL, arrow);
        match self {
            Self::Tag => s.fill(0, row, 8, LEVEL),
            Self::Soft => s.fill(1, row, 9, 0x41364f),
            _ => (),
        }
        s.targets.add(0, row, 10, drag);
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq)]
pub struct TriggerLine(usize);

impl TriggerLine {
    pub fn valid(self) -> bool {
        self.0 < Self::STYLES.len()
    }
    const STYLES: [(&str, &[char]); 6] = [
        ("Dash", &['─', '─', ' ']),
        ("Dots", &['·', ' ']),
        ("Solid", &['─']),
        ("Dash-dot", &['─', '─', ' ', '·', ' ']),
        ("Classic", &['╌', ' ', ' ']),
        ("Off", &[]),
    ];
    pub fn cycle(&mut self) {
        self.0 = (self.0 + 1) % Self::STYLES.len();
    }
    pub fn draw(self, s: &mut Screen, left: usize, row: usize, cols: usize) {
        for (offset, &ch) in Self::STYLES[self.0].1.iter().cycle().take(cols).enumerate() {
            if ch != ' ' {
                s.put(left + offset, row, GUIDE, ch);
            }
        }
    }
}
const FADE: Duration = Duration::from_millis(180);

#[derive(Serialize, Deserialize, Clone, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Tint {
    intensity: u8,
    enabled: bool,
}

impl Default for Tint {
    fn default() -> Self {
        Self {
            intensity: 3,
            enabled: false,
        }
    }
}

impl Tint {
    pub fn valid(&self) -> bool {
        (1..=20).contains(&self.intensity)
    }
    pub fn adjust(&mut self, step: i8) {
        if step == 0 {
            self.enabled = !self.enabled;
        } else {
            let next = self.percent().saturating_add_signed(step).min(20);
            self.enabled = next > 0;
            if self.enabled {
                self.intensity = next;
            }
        }
    }
    fn percent(&self) -> u8 {
        if self.enabled { self.intensity } else { 0 }
    }

    fn blend(&self, base: Ink, accent: Ink) -> Ink {
        let weight = u32::from(self.percent());
        let component = |shift: u32| {
            let base = (base >> shift) & 255;
            let target = (accent >> shift) & 255;
            ((base * (100 - weight) + target * weight + 50) / 100) << shift
        };
        component(16) | component(8) | component(0)
    }

    fn controls(&self, s: &mut Screen, x: usize, y: usize) {
        let value = if self.enabled {
            format!("{:2}%", self.intensity)
        } else {
            "off".into()
        };
        s.button(x, y, DIM, " − ", Action::Tint(-1));
        s.button(x + 3, y, TEXT, &format!(" {value} "), Action::Tint(0));
        s.button(x + 8, y, DIM, " + ", Action::Tint(1));
    }
    pub fn surface(&self, channel: usize) -> Ink {
        self.blend(rx23(PANEL), rx23(TRACE[channel]))
    }
}

fn rx23(ink: Ink) -> Ink {
    match ink {
        BASE => 0x17191a,
        PANEL => 0x252525,
        TEXT => 0xc5f3f7,
        DIM => 0x96adae,
        GRID | 0x2d4050 => 0x3b4041,
        0xffcb6a => 0xf1cd70,
        0x65e0e9 => 0x67d2e1,
        VIOLET => GENERAL,
        0x82e7bd | MINT => 0x83c5ba,
        0x243748 => 0x323a3b,
        DIVIDER => 0x495859,
        BORDER => 0x638789,
        other => other,
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TitleShape {
    Rounded,
    Square,
    #[default]
    #[serde(rename = "Slanted")]
    Parallelogram,
}

impl TitleShape {
    pub fn next(self) -> Self {
        match self {
            Self::Rounded => Self::Square,
            Self::Square => Self::Parallelogram,
            Self::Parallelogram => Self::Rounded,
        }
    }

    pub fn ends(self) -> Option<(char, char)> {
        match self {
            Self::Rounded => Some(('\u{e0b6}', '\u{e0b4}')),
            Self::Square => None,
            Self::Parallelogram => Some(('◢', '◤')),
        }
    }

    fn control(self) -> &'static str {
        match self {
            Self::Rounded => " F5 Rounded ",
            Self::Square => " F5 Square  ",
            Self::Parallelogram => " F5 Slanted ",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Section {
    Acquisition,
    Trigger,
    Status,
    Settings,
    Menu,
    Channel(usize),
    Trace(usize),
    TimeOverview,
    Overlay,
    Spectrum,
    SpectrumAcquisition,
    SpectrumChannel,
    SpectrumSettings,
    SpectrumControls,
    Recordings,
}

#[derive(Serialize, Deserialize, Clone, Copy, Default, PartialEq, Eq)]
enum Outline {
    #[default]
    Rounded,
    Square,
    Double,
}

#[derive(Serialize, Deserialize, Clone, Default, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Outlines {
    base: Outline,
    overrides: Vec<(Section, Outline)>,
}

pub const PANELS: [Section; 17] = {
    use Section::*;
    [
        Menu,
        Status,
        Acquisition,
        Trigger,
        Channel(0),
        Channel(1),
        TimeOverview,
        Trace(0),
        Trace(1),
        Overlay,
        Settings,
        Spectrum,
        SpectrumAcquisition,
        SpectrumChannel,
        SpectrumSettings,
        SpectrumControls,
        Recordings,
    ]
};
impl Outlines {
    pub fn valid(&self) -> bool {
        self.overrides
            .iter()
            .enumerate()
            .all(|(i, (key, outline))| {
                PANELS.contains(key)
                    && *outline != self.base
                    && !self.overrides[..i].iter().any(|(k, _)| k == key)
            })
    }

    fn get(&self, section: Option<Section>) -> Outline {
        section
            .and_then(|key| {
                self.overrides
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| *v)
            })
            .unwrap_or(self.base)
    }
    pub fn cycle(&mut self, section: Option<Section>) {
        let next = match self.get(section) {
            Outline::Rounded => Outline::Square,
            Outline::Square => Outline::Double,
            Outline::Double => Outline::Rounded,
        };
        if let Some(key) = section {
            self.overrides.retain(|(k, _)| *k != key);
            if next != self.base {
                self.overrides.push((key, next));
            }
        } else {
            self.base = next;
            self.overrides.clear();
        }
    }
    fn control(&self) -> &'static str {
        if !self.overrides.is_empty() {
            return " F3 Mixed   ";
        }
        match self.base {
            Outline::Rounded => " F3 Rounded ",
            Outline::Square => " F3 Square  ",
            Outline::Double => " F3 Double  ",
        }
    }
}

impl Screen {
    /// Draw the outline without changing the background underneath.
    pub fn frame(
        &mut self,
        section: Option<Section>,
        [x, y, w, h]: [usize; 4],
        title: &str,
        accent: Ink,
        _focused: bool,
    ) {
        let (border, rule) = match self.outlines.get(section) {
            Outline::Rounded => (BorderType::Rounded, "─"),
            Outline::Square => (BorderType::Plain, "─"),
            Outline::Double => (BorderType::Double, "═"),
        };
        if let Some(key) = section {
            for row in [y, y + h - 1] {
                for column in [x, x + w - 1] {
                    self.targets.add(column, row, 1, Action::Corners(Some(key)));
                }
            }
        }
        let accent = match section {
            Some(
                Section::Channel(_)
                | Section::Trace(_)
                | Section::SpectrumChannel
                | Section::Acquisition
                | Section::SpectrumAcquisition
                | Section::Trigger,
            ) => accent,
            _ => GENERAL,
        };
        let ink = BORDER;
        let title_style = Paint::new()
            .fg(rgb(BASE))
            .bg(rgb(accent))
            .add_modifier(Modifier::BOLD);
        let area = Rect::new(x as u16, y as u16, w as u16, h as u16);
        let mut spans = vec![Span::styled(rule, rgb(ink))];
        if let Some((left, right)) = self.title_shape.ends() {
            spans.push(Span::styled(left.to_string(), rgb(accent)));
            spans.push(Span::styled(format!(" {title} "), title_style));
            spans.push(Span::styled(right.to_string(), rgb(accent)));
        } else {
            spans.push(Span::styled(format!("  {title}  "), title_style));
        }
        Block::bordered()
            .border_type(border)
            .border_style(Paint::new().fg(rgb(ink)))
            .title(Line::from(spans))
            .render(area, &mut self.buffer);
    }
}

pub fn settings_panel(s: &mut Screen, v: &View, area: Rect) {
    let (x, y, w) = (area.x as usize, area.y as usize, area.width as usize);
    let open = area.height > 1;
    let enabled = v.palette.is_none() && v.edit.is_none() && !v.confirming;

    let line = format!("F8 {}", TriggerLine::STYLES[v.appearance.trigger_line.0].0);
    let entries = [
        ("Theme", "RX23", Action::Theme),
        (
            "Border",
            v.appearance.outlines.control().trim(),
            Action::Corners(None),
        ),
        (
            "Title",
            v.appearance.title_shape.control().trim(),
            Action::LabelShape,
        ),
        (
            "Icons",
            if v.appearance.nerd_icons {
                "F6 Nerd"
            } else {
                "F6 Classic"
            },
            Action::Icons,
        ),
        (
            "Motion",
            if v.appearance.motion { "On" } else { "Off" },
            Action::Motion,
        ),
        ("Line", &line, Action::TriggerLine),
        (
            "Marker",
            v.appearance.level_marker.control().trim(),
            Action::LevelMarker,
        ),
        ("Tint", "", Action::Tint(0)),
    ];
    if open {
        s.frame(
            Some(Section::Settings),
            [x, y, w, area.height.into()],
            "Settings › Appearance",
            GENERAL,
            false,
        );
        let rows = area.height as usize - 3;
        let columns = entries.len() / rows;
        for (i, (label, value, action)) in entries.into_iter().enumerate() {
            let col = x + 2 + (i / rows) * (w - 3) / columns;
            let row = y + 1 + i % rows;
            s.text(col, row, DIM, label);
            if v.setting == Some(i) {
                s.put(col - 1, row, TEXT, '▸');
            }
            if action == Action::Theme {
                s.text(col + 7, row, TEXT, value);
            } else if action == Action::Tint(0) {
                v.appearance.tint.controls(s, col + 7, row);
            } else {
                s.button(col + 7, row, TEXT, value, action);
            }
        }
        let row = y + 1 + rows;
        s.text(x + 2, row, DIM, "Layout");
        for (offset, label, layout) in [
            (9, "Top", Layout::Top),
            (
                13,
                if s.w < 108 { "Below" } else { "Sidebar" },
                Layout::Sidebar,
            ),
            (21, "On plot", Layout::OnPlot),
        ] {
            let active = v.layout == layout;
            s.button(
                x + offset,
                row,
                if active { BASE } else { TEXT },
                label,
                Action::Layout(layout),
            );
            if active {
                s.fill(x + offset, row, label.len(), GENERAL);
            }
        }
        s.button(
            x + w - 10,
            row,
            TEXT,
            if v.overlay { " Split  " } else { "Overlay " },
            Action::Overlay,
        );
    } else {
        s.text(x, y, BORDER, &"─".repeat(w));
        s.text(x + 2, y, GENERAL, " Settings ");
    }
    s.button(
        x + w - if open { 13 } else { 16 },
        y,
        GENERAL,
        if open {
            " F10 Close "
        } else {
            " F10 Expand   "
        },
        Action::Settings(!open),
    );
    s.targets.add(
        x + 2,
        y,
        if open { 23 } else { 10 },
        Action::Settings(!open),
    );
    if !enabled {
        s.targets.clear_area(area);
    }
}

#[derive(Default)]
pub struct Style {
    tab: Option<Tab>,
    pub reduced_motion: bool,
    started: Option<Instant>,
    commands_started: Option<Instant>,
    commands_open: bool,
}
impl Style {
    pub fn animating(&self) -> bool {
        self.started.is_some() || self.commands_started.is_some()
    }
    pub fn render(&mut self, v: &View, size: (u16, u16), fps: Option<f64>, now: Instant) -> Screen {
        let motion = v.appearance.motion && !self.reduced_motion;
        if !motion {
            self.started = None;
            self.commands_started = None;
        }
        if self.tab != Some(v.tab) {
            self.started = (motion && self.tab.is_some()).then_some(now);
            self.tab = Some(v.tab);
        }
        if self.commands_open != v.palette.is_some() {
            self.commands_open = v.palette.is_some();
            self.commands_started = (self.commands_open && motion).then_some(now);
        }
        let mut s = display::layout(v, size, fps);
        let elapsed = self
            .started
            .map_or(FADE, |start| now.saturating_duration_since(start));
        if elapsed >= FADE {
            self.started = None;
        }
        let color = |ink| rgb(rx23(ink));
        for c in &mut s.buffer.content {
            c.bg = color(if c.bg == rgb(BASE) { PANEL } else { ink(c.bg) });
            c.fg = color(ink(c.fg));
        }
        if let Some(start) = self.commands_started {
            let elapsed = now.saturating_duration_since(start);
            if elapsed >= FADE || !s.usable() {
                self.commands_started = None;
            } else if let Some(area) = s.commands {
                tachyonfx::fx::fade_from_fg(color(DIM), FADE).process(elapsed, &mut s.buffer, area);
            }
        }
        if !s.usable() || s.active_tab.len() < 4 {
            return s;
        }
        let tab = Rect::new(
            s.active_tab.start as u16,
            s.tab_row as u16,
            s.active_tab.len() as u16,
            1,
        );
        s.buffer.set_style(
            tab,
            Paint::new()
                .fg(color(TEXT))
                .bg(color(0x243748))
                .add_modifier(Modifier::BOLD),
        );
        s.buffer.set_style(
            Rect::new(tab.x + 2, tab.y, tab.width - 4, 1),
            Paint::new().add_modifier(Modifier::UNDERLINED),
        );
        if elapsed < FADE && !self.reduced_motion {
            tachyonfx::fx::fade_from(color(DIM), color(PANEL), FADE).process(
                elapsed,
                &mut s.buffer,
                tab,
            );
        }
        s
    }
}
