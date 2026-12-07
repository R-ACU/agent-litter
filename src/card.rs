//! The share card: a 1200 x 675 PNG with the freed number, the waffle and
//! a short breakdown, drawn without any system font (the text uses a small
//! embedded subset of Cascadia Mono, SIL Open Font License).

use crate::model::{Category, CleanReport, Outcome};
use std::path::{Path, PathBuf};

const W: usize = 1200;
const H: usize = 675;
type Rgb = (u8, u8, u8);
const BG: Rgb = (0x0c, 0x0c, 0x0c);
const T1: Rgb = (0xf2, 0xf1, 0xec);
const T2: Rgb = (0xa3, 0xa2, 0x9c);
const T3: Rgb = (0x7a, 0x79, 0x74);
const OFF: Rgb = (0x26, 0x26, 0x26);
const VIOLET: Rgb = (0xa4, 0x8d, 0xff);
const ORANGE: Rgb = (0xff, 0x9f, 0x5a);
const TEAL: Rgb = (0x46, 0xd2, 0xbd);

static REGULAR: &[u8] = include_bytes!("../assets/fonts/ALMono-Regular.ttf");
static BOLD: &[u8] = include_bytes!("../assets/fonts/ALMono-Bold.ttf");

/// What the card shows.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CardStats {
    pub freed_bytes: u64,
    pub copies: (u64, u64),
    pub packages: (u64, u64),
    pub builds: (u64, u64),
    pub servers: u64,
}

impl CardStats {
    pub fn from_report(r: &CleanReport) -> CardStats {
        let mut s = CardStats { freed_bytes: r.freed_bytes, ..CardStats::default() };
        for x in &r.results {
            match (x.category, x.outcome) {
                (Some(Category::Copies), Outcome::Deleted) => s.copies = (s.copies.0 + 1, s.copies.1 + x.freed_bytes),
                (Some(Category::Packages), Outcome::Deleted) => s.packages = (s.packages.0 + 1, s.packages.1 + x.freed_bytes),
                (Some(Category::Builds), Outcome::Deleted) => s.builds = (s.builds.0 + 1, s.builds.1 + x.freed_bytes),
                (Some(Category::Running), Outcome::Stopped) => s.servers += 1,
                _ => {}
            }
        }
        s
    }
}

struct Img {
    px: Vec<u8>,
}

impl Img {
    fn new() -> Img {
        let mut px = Vec::with_capacity(W * H * 3);
        for _ in 0..W * H {
            px.extend_from_slice(&[BG.0, BG.1, BG.2]);
        }
        Img { px }
    }

    fn rect(&mut self, x: i32, y: i32, w: i32, h: i32, c: Rgb) {
        for yy in y.max(0)..(y + h).min(H as i32) {
            for xx in x.max(0)..(x + w).min(W as i32) {
                let i = (yy as usize * W + xx as usize) * 3;
                self.px[i..i + 3].copy_from_slice(&[c.0, c.1, c.2]);
            }
        }
    }

    fn blend(&mut self, x: i32, y: i32, c: Rgb, a: u8) {
        if x < 0 || y < 0 || x >= W as i32 || y >= H as i32 || a == 0 {
            return;
        }
        let i = (y as usize * W + x as usize) * 3;
        let f = f32::from(a) / 255.0;
        for (k, v) in [c.0, c.1, c.2].into_iter().enumerate() {
            let old = f32::from(self.px[i + k]);
            self.px[i + k] = (old + (f32::from(v) - old) * f).round() as u8;
        }
    }

    /// Text with its baseline at `y`; returns the x after it.
    fn text(&mut self, font: &fontdue::Font, x: f32, y: i32, s: &str, size: f32, c: Rgb) -> f32 {
        let mut pen = x;
        for ch in s.chars() {
            let (m, bmp) = font.rasterize(ch, size);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = y - (m.height as i32 + m.ymin);
            for row in 0..m.height {
                for col in 0..m.width {
                    self.blend(gx + col as i32, gy + row as i32, c, bmp[row * m.width + col]);
                }
            }
            pen += m.advance_width;
        }
        pen
    }

    fn text_width(font: &fontdue::Font, s: &str, size: f32) -> f32 {
        s.chars().map(|ch| font.metrics(ch, size).advance_width).sum()
    }

    fn png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut out, W as u32, H as u32);
            enc.set_color(png::ColorType::Rgb);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().map_err(|e| e.to_string())?;
            wr.write_image_data(&self.px).map_err(|e| e.to_string())?;
        }
        Ok(out)
    }
}

const GB: u64 = 1_073_741_824;

/// The waffle's area on the card (left column, above the legend).
const WAFFLE_X: i32 = 72;
const WAFFLE_Y: i32 = 160;
const WAFFLE_W: i32 = 620;
const WAFFLE_H: i32 = 310;

/// How the card's waffle is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CardFit {
    /// Bytes per square.
    pub unit: u64,
    /// Pixels from one square to the next.
    pub pitch: i32,
    pub cols: i32,
    pub squares: usize,
}

fn squares_for(b: u64, unit: u64) -> usize {
    if b == 0 { 0 } else { ((b as f64 / unit as f64).round() as usize).max(1) }
}

/// Picks the scale (100 MB up to 1 TB per square) and square size that
/// cover the most of the waffle area, so small and large totals both fill it.
pub fn fit_waffle(bytes: &[u64]) -> CardFit {
    const MB: u64 = 1_048_576;
    let units = [100 * MB, 250 * MB, 500 * MB, GB, 2 * GB, 5 * GB, 10 * GB, 20 * GB, 50 * GB, 100 * GB, 200 * GB, 500 * GB, 1024 * GB];
    let mut best = CardFit { unit: GB, pitch: 50, cols: 12, squares: 0 };
    let mut best_score = 0i64;
    for unit in units {
        let n: usize = bytes.iter().map(|b| squares_for(*b, unit)).sum();
        if n == 0 || n > 240 {
            continue;
        }
        for pitch in (22..=72).rev() {
            let cols = WAFFLE_W / pitch;
            let rows = (n as i32 + cols - 1) / cols;
            if rows * pitch <= WAFFLE_H {
                let score = n as i64 * i64::from(pitch) * i64::from(pitch);
                if score > best_score {
                    best_score = score;
                    best = CardFit { unit, pitch, cols, squares: n };
                }
                break;
            }
        }
    }
    best
}

fn gb(b: u64) -> String {
    let g = b as f64 / GB as f64;
    if g >= 0.95 { format!("{g:.1} GB") } else { format!("{} MB", (b as f64 / 1_048_576.0).round()) }
}

/// Draws the card as PNG bytes.
pub fn render(s: &CardStats) -> Result<Vec<u8>, String> {
    let reg = fontdue::Font::from_bytes(REGULAR, fontdue::FontSettings::default())?;
    let bold = fontdue::Font::from_bytes(BOLD, fontdue::FontSettings::default())?;
    let mut img = Img::new();

    // Logo: a 3 x 3 mini waffle and the name.
    let lit = [(1, VIOLET), (5, ORANGE), (6, TEAL)];
    for i in 0..9 {
        let c = lit.iter().find(|(k, _)| *k == i).map_or(OFF, |(_, c)| *c);
        img.rect(72 + (i % 3) * 20, 58 + (i / 3) * 20, 16, 16, c);
    }
    img.text(&bold, 142.0, 95, "agent-litter", 22.0, T2);

    // The waffle of what was freed, filling its area at any total.
    let groups = [(s.copies.1, VIOLET), (s.packages.1, ORANGE), (s.builds.1, TEAL)];
    let bytes: Vec<u64> = groups.iter().map(|g| g.0).collect();
    let fit = fit_waffle(&bytes);
    let mut colors = Vec::new();
    for (b, c) in groups {
        colors.extend(std::iter::repeat_n(c, squares_for(b, fit.unit)));
    }
    let sq = (fit.pitch as f32 * 0.8).round() as i32;
    for (i, c) in colors.iter().enumerate() {
        let (cx, cy) = (i as i32 % fit.cols, i as i32 / fit.cols);
        img.rect(WAFFLE_X + cx * fit.pitch, WAFFLE_Y + cy * fit.pitch, sq, sq, *c);
    }
    let rows = (colors.len() as i32 + fit.cols - 1) / fit.cols.max(1);
    let legend_y = WAFFLE_Y + rows.max(1) * fit.pitch - (fit.pitch - sq) + 34;
    let mut lx = WAFFLE_X as f32;
    for (label, c) in [("agent copies", VIOLET), ("packages", ORANGE), ("build files", TEAL)] {
        img.rect(lx as i32, legend_y - 14, 12, 12, c);
        lx = img.text(&reg, lx + 20.0, legend_y, label, 19.0, T3) + 26.0;
    }
    let _ = lx;
    let unit_s = if fit.unit >= GB { format!("1 square = {} GB", fit.unit / GB) } else { format!("1 square = {} MB", fit.unit / 1_048_576) };
    img.text(&reg, WAFFLE_X as f32, legend_y + 30, &unit_s, 19.0, T3);

    // The number.
    img.text(&reg, 740.0, 178, "My agents left", 32.0, T2);
    let (num, u) = if s.freed_bytes >= 1000 * GB {
        (format!("{}", (s.freed_bytes as f64 / (1024.0 * GB as f64)).round()), "TB")
    } else if s.freed_bytes >= GB {
        (format!("{}", (s.freed_bytes as f64 / GB as f64).round()), "GB")
    } else {
        (format!("{}", (s.freed_bytes as f64 / 1_048_576.0).round()), "MB")
    };
    let units_w = (num.len() as i32 * 10 - 2).max(1);
    let scale = (13).min(300 / units_w).max(4);
    let mut x = 740;
    for ch in num.chars() {
        if let Some(rows) = crate::tui::canvas::digit_rows(ch) {
            for (j, row) in rows.iter().enumerate() {
                for (i, p) in row.chars().enumerate() {
                    if p == '#' {
                        img.rect(x + i as i32 * scale, 206 + j as i32 * scale, scale, scale, T1);
                    }
                }
            }
        }
        x += 10 * scale;
    }
    img.text(&bold, (x - 2 * scale + 16) as f32, 206 + 14 * scale, u, 62.0, T1);
    img.text(&reg, 740.0, 206 + 14 * scale + 52, "behind. I took it back.", 32.0, T2);

    // Breakdown instead of graveyard numbers.
    let mut y = 505;
    for ((n, b), c, one, many) in [
        (s.copies, VIOLET, "agent copy", "agent copies"),
        (s.packages, ORANGE, "package folder", "package folders"),
        (s.builds, TEAL, "build folder", "build folders"),
    ] {
        if n == 0 {
            continue;
        }
        img.rect(740, y - 15, 14, 14, c);
        let words = if n == 1 { format!("1 {one}") } else { format!("{n} {many}") };
        let e = img.text(&bold, 764.0, y, &gb(b), 22.0, T1);
        img.text(&reg, e + 12.0, y, &words, 22.0, T2);
        y += 34;
    }
    let tag = "npx agent-litter";
    let tw = Img::text_width(&reg, tag, 22.0);
    img.text(&reg, 1128.0 - tw, 625, tag, 22.0, T2);
    img.png()
}

/// Where cards go: Downloads if there is one, else the home folder.
pub fn default_dir(home: &Path) -> PathBuf {
    let d = home.join("Downloads");
    if d.is_dir() { d } else { home.to_path_buf() }
}

/// Writes the card into `dir` under a name that does not overwrite anything.
pub fn save(s: &CardStats, dir: &Path) -> Result<PathBuf, String> {
    let bytes = render(s)?;
    let (y, m, d) = crate::fmt::civil_from_days(crate::scan::now().div_euclid(86_400));
    let base = format!("agent-litter-card-{y}-{m:02}-{d:02}");
    let mut path = dir.join(format!("{base}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("{base}-{n}.png"));
        n += 1;
    }
    std::fs::write(&path, bytes).map_err(|e| e.to_string())?;
    Ok(path)
}
