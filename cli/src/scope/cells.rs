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

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Cell {
    pub ch: char,
    pub fg: Ink,
    pub bg: Ink,
}

#[derive(Default)]
pub struct Screen {
    pub targets: super::input::Targets,
    pub w: usize,
    pub h: usize,
    pub cells: Vec<Cell>,
}

impl Screen {
    pub fn dimensions((width, height): (u16, u16)) -> (usize, usize) {
        (usize::from(width.min(512)), usize::from(height.min(256)))
    }
    pub fn new(size: (u16, u16)) -> Self {
        let (w, h) = Self::dimensions(size);
        Self {
            targets: Default::default(),
            w,
            h,
            cells: vec![
                Cell {
                    ch: ' ',
                    fg: TEXT,
                    bg: BASE
                };
                w * h
            ],
        }
    }
    pub fn usable(&self) -> bool {
        usable((self.w as u16, self.h as u16))
    }
    pub fn button(&mut self, x: usize, y: usize, fg: Ink, text: &str, a: super::input::Action) {
        let n = text.chars().count();
        self.fill(x, y, n, 0x243748);
        self.text(x, y, fg, text);
        self.targets.add(x, y, n, a);
    }
    pub fn fill(&mut self, x: usize, y: usize, width: usize, bg: Ink) {
        for cell in &mut self.cells[y * self.w + x..y * self.w + x + width] {
            cell.bg = bg;
        }
    }
    pub fn put(&mut self, x: usize, y: usize, fg: Ink, ch: char) {
        let cell = &mut self.cells[y * self.w + x];
        cell.ch = ch;
        cell.fg = fg;
    }
    pub fn text(&mut self, x: usize, y: usize, fg: Ink, text: &str) {
        if y >= self.h {
            return;
        }
        for (col, ch) in (x..self.w).zip(text.chars()) {
            self.put(col, y, fg, ch);
        }
    }
}
