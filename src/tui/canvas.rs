//! Drawing primitives on a ratatui buffer: text runs, boxes, rules, and half-block "pixels" (two per cell,
//! drawn with `▀` `▄` `█`) for the waffle squares and big digits.

use ratatui::buffer::Buffer;
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier, Style};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// An sRGB color.
pub type Rgb = (u8, u8, u8);

pub const BG: Rgb = (0x0c, 0x0c, 0x0c);
pub const T1: Rgb = (0xf2, 0xf1, 0xec);
pub const T2: Rgb = (0xa3, 0xa2, 0x9c);
pub const T3: Rgb = (0x62, 0x61, 0x5c);
pub const RULE: Rgb = (0x24, 0x24, 0x24);
pub const SURF: Rgb = (0x16, 0x16, 0x16);
pub const SURF2: Rgb = (0x24, 0x24, 0x23);
pub const VIOLET: Rgb = (0xa4, 0x8d, 0xff);
pub const ORANGE: Rgb = (0xff, 0x9f, 0x5a);
pub const TEAL: Rgb = (0x46, 0xd2, 0xbd);
pub const KEPT: Rgb = (0x4f, 0x4f, 0x4a);
pub const EMPTY: Rgb = (0x19, 0x19, 0x19);
pub const PINK: Rgb = (0xff, 0x7a, 0x96);

/// `a` moved towards `b` by `t` (0..1).
pub fn mix(a: Rgb, b: Rgb, t: f32) -> Rgb {
    let m = |x: u8, y: u8| (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round().clamp(0.0, 255.0) as u8;
    (m(a.0, b.0), m(a.1, b.1), m(a.2, b.2))
}

/// The darker version of a category color used for squares that are not picked.
pub fn dim(c: Rgb) -> Rgb {
    mix(c, BG, 0.55)
}

fn color(c: Rgb) -> Color {
    Color::Rgb(c.0, c.1, c.2)
}

/// Display width of a string in terminal cells.
pub fn width(s: &str) -> usize {
    UnicodeWidthStr::width(s)
}

/// Cuts `s` to `w` cells, ending with `…` when cut.
pub fn clip(s: &str, w: usize) -> String {
    if width(s) <= w {
        return s.to_string();
    }
    if w == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for ch in s.chars() {
        let cw = ch.width().unwrap_or(0);
        if used + cw > w - 1 {
            break;
        }
        out.push(ch);
        used += cw;
    }
    out.push('…');
    out
}

pub struct Canvas<'a> {
    pub buf: &'a mut Buffer,
    pub area: Rect,
    /// Half-cell pixels, `cols * rows * 2`, flushed into the buffer by `flush_px`.
    hp: Vec<Option<Rgb>>,
}

impl<'a> Canvas<'a> {
    pub fn new(buf: &'a mut Buffer, area: Rect) -> Canvas<'a> {
        let n = usize::from(area.width) * usize::from(area.height) * 2;
        Canvas { buf, area, hp: vec![None; n] }
    }

    pub fn w(&self) -> i32 {
        i32::from(self.area.width)
    }

    pub fn h(&self) -> i32 {
        i32::from(self.area.height)
    }

    fn inside(&self, x: i32, y: i32) -> bool {
        x >= 0 && y >= 0 && x < self.w() && y < self.h()
    }

    /// Fills everything with the background.
    pub fn clear(&mut self) {
        let st = Style::default().fg(color(T1)).bg(color(BG));
        for y in 0..self.area.height {
            for x in 0..self.area.width {
                if let Some(c) = self.buf.cell_mut((self.area.x + x, self.area.y + y)) {
                    c.reset();
                    c.set_symbol(" ");
                    c.set_style(st);
                }
            }
        }
    }

    /// One cell. `bg: None` keeps the current background.
    pub fn set(&mut self, x: i32, y: i32, ch: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) {
        if !self.inside(x, y) {
            return;
        }
        let (ax, ay) = (self.area.x + x as u16, self.area.y + y as u16);
        if let Some(c) = self.buf.cell_mut((ax, ay)) {
            c.set_symbol(ch);
            c.fg = color(fg);
            if let Some(b) = bg {
                c.bg = color(b);
            }
            c.modifier = if bold { Modifier::BOLD } else { Modifier::empty() };
        }
    }

    /// Text from `x`; returns the column after it. Clipped at the right edge.
    pub fn put(&mut self, x: i32, y: i32, s: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) -> i32 {
        let mut cx = x;
        for ch in s.chars() {
            let cw = ch.width().unwrap_or(0) as i32;
            if cw == 0 {
                continue;
            }
            if cx + cw > self.w() {
                break;
            }
            let mut tmp = [0u8; 4];
            self.set(cx, y, ch.encode_utf8(&mut tmp), fg, bg, bold);
            if cw == 2 {
                // The cell under the second half of a wide character stays empty.
                if self.inside(cx + 1, y) {
                    let (ax, ay) = (self.area.x + (cx + 1) as u16, self.area.y + y as u16);
                    if let Some(c) = self.buf.cell_mut((ax, ay)) {
                        c.set_symbol("");
                        if let Some(b) = bg {
                            c.bg = color(b);
                        }
                    }
                }
            }
            cx += cw;
        }
        cx
    }

    /// Right-aligned text whose last cell is column `right`; returns where it starts.
    pub fn put_r(&mut self, right: i32, y: i32, s: &str, fg: Rgb, bg: Option<Rgb>, bold: bool) -> i32 {
        let x = right - width(s) as i32 + 1;
        self.put(x, y, s, fg, bg, bold);
        x
    }

    /// Centered on column `cx`.
    pub fn put_c(&mut self, cx: i32, y: i32, s: &str, fg: Rgb, bold: bool) {
        let x = cx - width(s) as i32 / 2;
        self.put(x, y, s, fg, None, bold);
    }

    /// Runs of differently colored text.
    pub fn runs(&mut self, x: i32, y: i32, parts: &[(&str, Rgb, bool)]) -> i32 {
        let mut cx = x;
        for (s, c, b) in parts {
            cx = self.put(cx, y, s, *c, None, *b);
        }
        cx
    }

    /// Background color for a rectangle (keeps symbols and foregrounds).
    pub fn bg_rect(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Rgb) {
        for j in y..y + h {
            for i in x..x + w {
                if self.inside(i, j) {
                    let (ax, ay) = (self.area.x + i as u16, self.area.y + j as u16);
                    if let Some(c) = self.buf.cell_mut((ax, ay)) {
                        c.bg = color(bg);
                    }
                }
            }
        }
    }

    /// Clears a rectangle to spaces on `bg`.
    pub fn fill(&mut self, x: i32, y: i32, w: i32, h: i32, bg: Rgb) {
        for j in y..y + h {
            for i in x..x + w {
                self.set(i, j, " ", T1, Some(bg), false);
            }
        }
    }

    /// A horizontal rule.
    pub fn hl(&mut self, x: i32, y: i32, w: i32, fg: Rgb) {
        for i in 0..w {
            self.set(x + i, y, "─", fg, None, false);
        }
    }

    /// A rounded box.
    pub fn boxed(&mut self, x: i32, y: i32, w: i32, h: i32, fg: Rgb, bg: Option<Rgb>) {
        if w < 2 || h < 2 {
            return;
        }
        if let Some(b) = bg {
            self.fill(x, y, w, h, b);
        }
        self.set(x, y, "╭", fg, bg, false);
        self.set(x + w - 1, y, "╮", fg, bg, false);
        self.set(x, y + h - 1, "╰", fg, bg, false);
        self.set(x + w - 1, y + h - 1, "╯", fg, bg, false);
        for i in 1..w - 1 {
            self.set(x + i, y, "─", fg, bg, false);
            self.set(x + i, y + h - 1, "─", fg, bg, false);
        }
        for j in 1..h - 1 {
            self.set(x, y + j, "│", fg, bg, false);
            self.set(x + w - 1, y + j, "│", fg, bg, false);
        }
    }

    /// One half-cell pixel (`py` counts half rows).
    pub fn px(&mut self, x: i32, py: i32, c: Rgb) {
        if x < 0 || py < 0 || x >= self.w() || py >= self.h() * 2 {
            return;
        }
        let i = (py as usize) * self.area.width as usize + x as usize;
        self.hp[i] = Some(c);
    }

    pub fn px_rect(&mut self, x: i32, py: i32, w: i32, h: i32, c: Rgb) {
        for j in 0..h {
            for i in 0..w {
                self.px(x + i, py + j, c);
            }
        }
    }

    /// Turns the half-cell pixels into `▀` `▄` `█` cells (on the background).
    pub fn flush_px(&mut self) {
        let cols = self.area.width as usize;
        for y in 0..self.h() {
            for x in 0..self.w() {
                let top = self.hp[(y as usize * 2) * cols + x as usize];
                let bot = self.hp[(y as usize * 2 + 1) * cols + x as usize];
                match (top, bot) {
                    (None, None) => continue,
                    (Some(t), Some(b)) if t == b => self.set(x, y, "█", t, Some(BG), false),
                    (Some(t), Some(b)) => self.set(x, y, "▀", t, Some(b), false),
                    (Some(t), None) => self.set(x, y, "▀", t, Some(BG), false),
                    (None, Some(b)) => self.set(x, y, "▄", b, Some(BG), false),
                }
            }
        }
        self.hp.iter_mut().for_each(|p| *p = None);
    }

    /// Fades everything towards the background (behind a dialog).
    pub fn dim_all(&mut self, t: f32) {
        for y in 0..self.area.height {
            for x in 0..self.area.width {
                if let Some(c) = self.buf.cell_mut((self.area.x + x, self.area.y + y)) {
                    if let Color::Rgb(r, g, b) = c.fg {
                        c.fg = color(mix((r, g, b), BG, t));
                    }
                    if let Color::Rgb(r, g, b) = c.bg {
                        c.bg = color(mix((r, g, b), BG, t));
                    }
                }
            }
        }
    }
}

/// Big digits, 8 x 14 half-cell pixels each.
const DIGITS: [[&str; 14]; 10] = [
    [".######.", "########", "##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "########", ".######."],
    ["...##...", "..###...", ".####...", "...##...", "...##...", "...##...", "...##...", "...##...", "...##...", "...##...", "...##...", "...##...", ".######.", ".######."],
    [".######.", "########", "##....##", "......##", "......##", "......##", ".#######", "#######.", "##......", "##......", "##......", "##......", "########", "########"],
    [".######.", "########", "##....##", "......##", "......##", "......##", "..#####.", "..######", "......##", "......##", "......##", "##....##", "########", ".######."],
    ["##....##", "##....##", "##....##", "##....##", "##....##", "##....##", "########", ".#######", "......##", "......##", "......##", "......##", "......##", "......##"],
    ["########", "########", "##......", "##......", "##......", "##......", "#######.", "########", "......##", "......##", "......##", "##....##", "########", ".######."],
    [".######.", "########", "##....##", "##......", "##......", "##......", "#######.", "########", "##....##", "##....##", "##....##", "##....##", "########", ".######."],
    ["########", "########", "......##", "......##", "......##", "......##", "......##", "......##", "......##", "......##", "......##", "......##", "......##", "......##"],
    [".######.", "########", "##....##", "##....##", "##....##", "##....##", ".######.", "########", "##....##", "##....##", "##....##", "##....##", "########", ".######."],
    [".######.", "########", "##....##", "##....##", "##....##", "##....##", "########", ".#######", "......##", "......##", "......##", "##....##", "########", ".######."],
];

/// Pixel rows of a digit (`#` = on), or `None` for anything else.
pub fn digit_rows(ch: char) -> Option<&'static [&'static str; 14]> {
    ch.to_digit(10).map(|d| &DIGITS[d as usize])
}

/// Width in cells of a big number drawn with `big_number` (digit pitch `pitch`).
pub fn big_width(s: &str, pitch: i32) -> i32 {
    s.chars().map(|c| if c.is_ascii_digit() { pitch } else { 3 }).sum::<i32>() - (pitch - 8)
}

/// Draws a big number at cell (`x`, `y`) with `pitch` columns per digit
/// (10 normally, 9 when three digits must fit); returns the column after it.
pub fn big_number(cv: &mut Canvas, x: i32, y: i32, s: &str, c: Rgb, pitch: i32) -> i32 {
    let mut cx = x;
    for ch in s.chars() {
        if let Some(rows) = digit_rows(ch) {
            for (j, row) in rows.iter().enumerate() {
                for (i, p) in row.chars().enumerate() {
                    if p == '#' {
                        cv.px(cx + i as i32, y * 2 + j as i32, c);
                    }
                }
            }
            cx += pitch;
        } else {
            cx += 3;
        }
    }
    cv.flush_px();
    cx - (pitch - 8)
}
