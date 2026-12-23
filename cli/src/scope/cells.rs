pub type Ink = u32;
pub const BASE: Ink = 0x101922;
pub const PANEL: Ink = 0x17232f;
pub const TEXT: Ink = 0xe3edf3;
pub const DIM: Ink = 0xa1b5c4;
pub const GRID: Ink = 0x344858;
pub const TRACE: [Ink; 2] = [0xffcb6a, 0x65e0e9];
pub const VIOLET: Ink = 0xc4afff;

pub fn usable((width, height): (u16, u16)) -> bool {
    width >= 80 && height >= 24
}

use ratatui::{
    buffer::{Buffer, Cell},
    layout::Rect,
    style::{Color, Modifier, Style},
    text::Span,
    widgets::Widget,
};

pub fn rgb(value: Ink) -> Color {
    Color::from_u32(value)
}
pub fn ink(color: Color) -> Ink {
    let Color::Rgb(r, g, b) = color else {
        return TEXT;
    };
    u32::from_be_bytes([0, r, g, b])
}

#[derive(Default)]
pub struct Screen {
    pub title_shape: super::style::TitleShape,
    pub outlines: super::style::Outlines,
    pub nerd_icons: bool,
    pub active_tab: std::ops::Range<usize>,
    pub tab_row: usize,
    pub commands: Option<Rect>,
    pub targets: super::input::Targets,
    pub w: usize,
    pub h: usize,
    pub buffer: Buffer,
}

impl Screen {
    pub fn dimensions((width, height): (u16, u16)) -> (usize, usize) {
        (usize::from(width.min(512)), usize::from(height.min(256)))
    }
    pub fn new(size: (u16, u16)) -> Self {
        let (w, h) = Self::dimensions(size);
        Self {
            title_shape: Default::default(),
            outlines: Default::default(),
            nerd_icons: false,
            active_tab: 0..0,
            tab_row: 0,
            commands: None,
            targets: Default::default(),
            w,
            h,
            buffer: Buffer::filled(
                Rect::new(0, 0, w as u16, h as u16),
                Cell::default().set_fg(rgb(TEXT)).set_bg(rgb(BASE)).clone(),
            ),
        }
    }
    pub fn usable(&self) -> bool {
        usable((self.w as u16, self.h as u16))
    }
    pub fn inset(&mut self, x: usize, y: usize, mut child: Screen) {
        let area = Rect::new(x as u16, y as u16, child.w as u16, child.h as u16);
        self.targets
            .append(x, y, std::mem::take(&mut child.targets));
        child.render(area, &mut self.buffer);
    }
    pub fn button(&mut self, x: usize, y: usize, fg: Ink, text: &str, a: super::input::Action) {
        let label = Span::styled(
            text,
            Style::new()
                .fg(rgb(fg))
                .bg(rgb(0x243748))
                .remove_modifier(Modifier::BOLD),
        );
        let n = label.width().min(self.w.saturating_sub(x));
        if n > 0 && y < self.h {
            label.render(Rect::new(x as u16, y as u16, n as u16, 1), &mut self.buffer);
            self.targets.add(x, y, n, a);
        }
    }
    pub fn fill(&mut self, x: usize, y: usize, width: usize, bg: Ink) {
        self.buffer.set_style(
            Rect::new(x as u16, y as u16, width as u16, 1),
            Style::new().bg(rgb(bg)),
        );
    }
    pub fn put(&mut self, x: usize, y: usize, fg: Ink, ch: char) {
        let cell = &mut self.buffer[(x as u16, y as u16)];
        cell.set_char(ch).set_fg(rgb(fg));
        cell.modifier.remove(Modifier::BOLD);
    }
    pub fn text(&mut self, x: usize, y: usize, fg: Ink, text: &str) {
        if y < self.h && x < self.w {
            self.buffer.set_string(
                x as u16,
                y as u16,
                text,
                Style::new().fg(rgb(fg)).remove_modifier(Modifier::BOLD),
            );
        }
    }
}

// Child widgets use local coordinates. Clip if a resize arrived during drawing.
impl Widget for Screen {
    fn render(self, area: Rect, buf: &mut Buffer) {
        let dest = area.intersection(buf.area);
        if dest.is_empty() || self.w == 0 {
            return;
        }
        if area == buf.area && area == self.buffer.area {
            *buf = self.buffer;
            return;
        }
        let width = self.w.min(dest.width as usize);
        for (y, row) in dest.rows().zip(self.buffer.content.chunks(self.w)) {
            let start = buf.index_of(y.x, y.y);
            buf.content[start..start + width].clone_from_slice(&row[..width]);
        }
    }
}
