//! Draws every screen (the waffle of squares, the folder list that opens
//! under it, the dialogs) and records where clickable things are.

use super::app::{Act, App, Hit, Screen};
use super::canvas::*;
use super::words::*;
use crate::model::{Category, Item, Kind, Outcome};
use ratatui::buffer::Buffer;
use ratatui::layout::Rect;

pub const MIN_W: u16 = 80;
pub const MIN_H: u16 = 24;

/// Where things go on a screen of a given size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Geo {
    pub w: i32,
    pub h: i32,
    pub compact: bool,
    pub legend_x: i32,
    /// Squares per row and square rows.
    pub per: i32,
    pub rows: i32,
    /// First cell row of the waffle and its height in cell rows.
    pub wy: i32,
    pub hw: i32,
    pub running_y: i32,
    pub box_y: i32,
    /// Last row of the closed explanation box (inclusive).
    pub box_bottom: i32,
    /// Last row of the opened list box (inclusive).
    pub list_bottom: i32,
    /// NO_COLOR: squares are whole cells (4 x 2) with a pattern per group.
    pub plain: bool,
}

fn rows_height(plain: bool, r: i32) -> i32 {
    if plain { 3 * r - 1 } else { (5 * r - 1 + 1) / 2 }
}

impl Geo {
    pub fn new(w: u16, h: u16) -> Geo {
        Geo::with_plain(w, h, false)
    }

    pub fn with_plain(w: u16, h: u16, plain: bool) -> Geo {
        let (w, h) = (i32::from(w), i32::from(h));
        let compact = h < 30;
        let wy = if compact { 5 } else { 6 };
        let legend_x = w - 28;
        let per = ((legend_x - 2) / 5).max(1);
        let (box_end, min_box) = if compact { (h - 4, 6) } else { (h - 6, 10) };
        let mut rows = 1;
        for r in 1..=8 {
            let hw = rows_height(plain, r);
            let box_y = wy + hw + 3;
            if box_end - box_y + 1 >= min_box {
                rows = r;
            }
        }
        let hw = rows_height(plain, rows);
        let running_y = wy + hw + 1;
        Geo {
            plain,
            w,
            h,
            compact,
            legend_x,
            per,
            rows,
            wy,
            hw,
            running_y,
            box_y: running_y + 2,
            box_bottom: box_end,
            list_bottom: h - 4,
        }
    }

    /// The same screen with only as many square rows as `need` squares fill.
    pub fn fitted(self, need: usize) -> Geo {
        // At least five rows (or all there are) so the legend keeps its room.
        let rows = ((need as i32 + self.per - 1) / self.per).clamp(self.rows.min(5), self.rows);
        if rows == self.rows {
            return self;
        }
        let hw = rows_height(self.plain, rows);
        let running_y = self.wy + hw + 1;
        Geo { rows, hw, running_y, box_y: running_y + 2, ..self }
    }

    pub fn capacity(&self) -> usize {
        (self.per * self.rows) as usize
    }

    /// Cell rectangle of square `i`.
    pub fn square_rect(&self, i: usize) -> (i32, i32, i32, i32) {
        let (gx, gy) = (i as i32 % self.per, i as i32 / self.per);
        let x = 2 + gx * 5;
        if self.plain {
            return (x, self.wy + gy * 3, 4, 2);
        }
        let py = self.wy * 2 + gy * 5;
        let (r0, r1) = (py / 2, (py + 3) / 2);
        (x, r0, 4, r1 - r0 + 1)
    }

    /// Rows the opened list shows.
    pub fn list_rows(&self) -> i32 {
        (self.list_bottom - self.running_y - 5).max(1)
    }
}

/// Which group a square belongs to: 0 copies, 1 packages, 2 builds, 3 kept.
pub struct Waffle {
    pub unit: u64,
    pub group: Vec<u8>,
    pub owner: Vec<Option<usize>>,
    /// Squares of each item (index into the scan's items).
    pub of_item: std::collections::HashMap<usize, Vec<usize>>,
}

const GB: u64 = 1_073_741_824;
const MB: u64 = 1_048_576;
const UNITS: [u64; 13] = [
    100 * MB,
    250 * MB,
    500 * MB,
    GB,
    2 * GB,
    5 * GB,
    10 * GB,
    20 * GB,
    50 * GB,
    100 * GB,
    200 * GB,
    500 * GB,
    1024 * GB,
];

/// The smallest unit (1 GB unless the total is tiny or huge) that fits.
pub fn pick_unit(group_bytes: &[u64], capacity: usize) -> u64 {
    let total: u64 = group_bytes.iter().sum();
    let start = if total >= 3 * GB { GB } else { 100 * MB };
    for u in UNITS.iter().copied().filter(|u| *u >= start) {
        let n: usize = group_bytes.iter().map(|b| squares_for(*b, u)).sum();
        if n <= capacity {
            return u;
        }
    }
    *UNITS.last().unwrap_or(&GB)
}

fn squares_for(bytes: u64, unit: u64) -> usize {
    if bytes == 0 { 0 } else { ((bytes as f64 / unit as f64).round() as usize).max(1) }
}

/// Bytes an item adds to the waffle (a kept copy without the folders listed inside it).
fn own_bytes(items: &[Item], k: usize) -> u64 {
    let i = &items[k];
    let nested: u64 = items.iter().filter(|x| x.inside.as_deref() == Some(i.id.as_str())).map(|x| x.size_bytes).sum();
    i.size_bytes.saturating_sub(nested)
}

pub fn group_of(i: &Item) -> u8 {
    if !i.safe {
        return 3;
    }
    match i.category {
        Category::Copies => 0,
        Category::Packages => 1,
        _ => 2,
    }
}

pub fn build_waffle(items: &[Item], capacity: usize) -> Waffle {
    let mut groups: [Vec<usize>; 4] = Default::default();
    for (k, i) in items.iter().enumerate() {
        if i.category != Category::Running {
            groups[group_of(i) as usize].push(k);
        }
    }
    groups[3].sort_by_key(|&k| std::cmp::Reverse(own_bytes(items, k)));
    let bytes: Vec<u64> = groups.iter().map(|g| g.iter().map(|&k| own_bytes(items, k)).sum()).collect();
    let unit = pick_unit(&bytes, capacity);
    let mut w = Waffle { unit, group: Vec::new(), owner: Vec::new(), of_item: Default::default() };
    for (gi, g) in groups.iter().enumerate() {
        let n = squares_for(bytes[gi], unit);
        let start = w.group.len();
        w.group.extend(std::iter::repeat_n(gi as u8, n));
        w.owner.extend(std::iter::repeat_n(None, n));
        let mut cum = 0u64;
        for &k in g {
            let b = own_bytes(items, k);
            let a = (cum as f64 / unit as f64).round() as usize;
            let e = ((cum + b) as f64 / unit as f64).round() as usize;
            cum += b;
            let mut sq: Vec<usize> = (a..e.min(n)).map(|q| start + q).collect();
            for &q in &sq {
                w.owner[q] = Some(k);
            }
            if sq.is_empty() && n > 0 {
                sq.push(start + a.min(n - 1));
                if w.owner[start + a.min(n - 1)].is_none() {
                    w.owner[start + a.min(n - 1)] = Some(k);
                }
            }
            w.of_item.insert(k, sq);
        }
    }
    w
}

/// NO_COLOR patterns: copies, packages, builds, kept.
const PATTERN: [&str; 4] = ["█", "▓", "▒", "░"];

/// How a square looks without color.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Look {
    Full(usize),
    Half(usize),
    Focus,
    Empty,
}

/// Reads the square's state back from the color it would have.
fn look_of(c: Rgb) -> Look {
    if c == T1 {
        return Look::Focus;
    }
    for (gi, base) in [VIOLET, ORANGE, TEAL, KEPT].into_iter().enumerate() {
        if c == base {
            return Look::Full(gi);
        }
        if c == dim(base) || c == mix(base, BG, 0.7) || c == mix(dim(base), BG, 0.7) {
            return Look::Half(gi);
        }
    }
    Look::Empty
}

/// A legend swatch: two cells of color, or of the group's pattern without color.
fn swatch(plain: bool, group: usize) -> String {
    if plain { PATTERN[group.min(3)].repeat(2) } else { "██".into() }
}

fn group_color(g: u8) -> Rgb {
    match g {
        0 => VIOLET,
        1 => ORANGE,
        2 => TEAL,
        _ => KEPT,
    }
}

/// Deterministic 0..1 noise per square (the scan's shuffled look).
fn noise(i: usize) -> f64 {
    let mut x = (i as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x5851_F42D_4C95_7F2D;
    x ^= x >> 29;
    x = x.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    x ^= x >> 32;
    (x % 10_000) as f64 / 10_000.0
}

const SPIN: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

fn spin(t: u64) -> &'static str {
    SPIN[(t / 2) as usize % SPIN.len()]
}

struct Ui<'a, 'b> {
    cv: Canvas<'a>,
    g: Geo,
    hits: &'b mut Vec<(Rect, Hit)>,
    /// Last column the "Still running" row may use (it stops before the big number).
    running_right: i32,
}

impl Ui<'_, '_> {
    fn hit(&mut self, x: i32, y: i32, w: i32, h: i32, what: Hit) {
        if w <= 0 || h <= 0 || x < 0 || y < 0 {
            return;
        }
        let a = self.cv.area;
        self.hits.push((Rect::new(a.x + x as u16, a.y + y as u16, w as u16, h as u16), what));
    }

    /// Key chips like ` enter ` + label; each chip is clickable.
    fn keys(&mut self, x: i32, y: i32, items: &[(&str, &str, Act)], key_fg: Rgb, key_bg: Rgb, label_fg: Rgb) -> i32 {
        let mut cx = x;
        for (k, label, act) in items {
            let start = cx;
            cx = self.cv.put(cx, y, &format!(" {k} "), key_fg, Some(key_bg), false);
            cx = self.cv.put(cx, y, &format!(" {label}"), label_fg, None, false);
            self.hit(start, y, cx - start, 1, Hit::Key(*act));
            cx += 3;
        }
        cx
    }

    fn footer(&mut self, items: &[(&str, &str, Act)], right: Option<&str>) {
        let (w, h) = (self.g.w, self.g.h);
        self.cv.hl(2, h - 2, w - 4, RULE);
        let room = w - 4 - right.map_or(0, |r| width(r) as i32 + 2);
        let need = |v: &[(&str, &str, Act)]| v.iter().map(|(k, l, _)| width(k) as i32 + 3 + width(l) as i32 + 3).sum::<i32>() - 3;
        let short: Vec<(&str, &str, Act)> = items.iter().map(|(k, l, a)| (*k, short_label(l), *a)).collect();
        let items = if need(items) <= room { items.to_vec() } else { short };
        self.keys(2, h - 1, &items, T1, SURF2, T3);
        if let Some(r) = right {
            self.cv.put_r(w - 3, h - 1, r, T3, None, false);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn titled_box(&mut self, x: i32, y: i32, w: i32, h: i32, title: &str, border: Rgb, title_c: Rgb, right: Option<&str>) {
        self.cv.boxed(x, y, w, h, border, None);
        self.cv.put(x + 2, y, &format!(" {title} "), title_c, None, true);
        if let Some(r) = right {
            self.cv.put_r(x + w - 3, y, &format!(" {r} "), T3, None, false);
        }
    }

    fn check(&mut self, x: i32, y: i32, on: bool, c: Rgb, muted: bool) {
        self.cv.put(x, y, "[ ]", if muted { KEPT } else if on { T2 } else { T3 }, None, false);
        if on {
            self.cv.set(x + 1, y, "✓", c, None, true);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn path(&mut self, x: i32, y: i32, item: &Item, home: &std::path::Path, w: usize, muted: bool, kc: Rgb) -> i32 {
        let segs = fit(&segments(item, home), w);
        let sep = std::path::MAIN_SEPARATOR.to_string();
        let mut cx = x;
        for (j, s) in segs.iter().enumerate() {
            if j > 0 {
                let both_go = matches!(segs[j - 1].role, Role::Go | Role::GoProj) && matches!(s.role, Role::Go | Role::GoProj);
                cx = self.cv.put(cx, y, &sep, if both_go && !muted { kc } else { T3 }, None, false);
            }
            let (c, b) = seg_color(s.role, kc, muted);
            cx = self.cv.put(cx, y, &s.text, c, None, b);
        }
        cx
    }
}

/// Draws the whole screen for `app` into `buf` and records click areas.
pub fn draw(app: &mut App, area: Rect, buf: &mut Buffer) {
    let mut hits = Vec::new();
    {
        let g = Geo::with_plain(area.width, area.height, app.plain);
        let mut ui = Ui { cv: Canvas::new(buf, area), g, hits: &mut hits, running_right: g.w - 3 };
        ui.cv.clear();
        app.big_rect = None;
        if area.width < MIN_W || area.height < MIN_H {
            too_small(&mut ui);
        } else {
            app.list_rows = ui.g.list_rows() as usize;
            draw_main(&mut ui, app);
        }
    }
    app.hits = hits;
}

/// One-word labels for narrow windows.
fn short_label(l: &str) -> &str {
    match l {
        "pick all safe" => "all",
        "keep / delete" => "keep",
        "see folders" => "folders",
        "check & clean" => "clean",
        "open folder" => "open",
        "share card" => "card",
        "scan again" => "again",
        "stop safely" => "stop",
        other => other,
    }
}

fn too_small(ui: &mut Ui) {
    let (w, h) = (ui.g.w, ui.g.h);
    let lines = [
        "agent-litter needs a bigger window.".to_string(),
        format!("Make it at least {MIN_W} x {MIN_H}. It is {w} x {h} now."),
        "Press q to quit.".to_string(),
    ];
    for (j, l) in lines.iter().enumerate() {
        let x = ((w - width(l) as i32) / 2).max(0);
        ui.cv.put(x, h / 2 - 1 + j as i32, l, if j == 0 { T1 } else { T2 }, None, j == 0);
    }
}

fn header(ui: &mut Ui, status: &str, status_c: Rgb) {
    ui.cv.set(2, 0, "▄", VIOLET, None, false);
    ui.cv.set(3, 0, "▀", ORANGE, None, false);
    ui.cv.set(4, 0, "▄", TEAL, None, false);
    ui.cv.put(6, 0, "agent-litter", T1, None, true);
    ui.cv.put(22, 0, " Cleanup ", T1, Some(SURF2), true);
    let w = ui.g.w;
    ui.cv.put_r(w - 3, 0, status, status_c, None, false);
    ui.cv.hl(2, 1, w - 4, RULE);
}

fn unit_words(unit: u64) -> String {
    if unit >= GB {
        format!("{} GB", unit / GB)
    } else {
        format!("{} MB", unit / MB)
    }
}

#[allow(clippy::needless_range_loop)]
fn draw_main(ui: &mut Ui, app: &mut App) {
    let home = app.opts.home.clone();
    let items: Vec<Item> = app.items().to_vec();
    let waffle = build_waffle(&items, ui.g.capacity());
    if app.screen != Screen::Scanning {
        // Once the scan is done the grid keeps only the rows its squares fill.
        ui.g = ui.g.fitted(waffle.group.len());
    }
    let g = ui.g;
    app.square_owner = (0..g.capacity()).map(|i| waffle.owner.get(i).copied().flatten()).collect();

    // Ranks of squares that empty while cleaning (picked folders, left to right).
    let going_ids: std::collections::HashSet<usize> = match &app.clean {
        Some(run) => run.going.iter().copied().collect(),
        None => app.going_items().into_iter().collect(),
    };
    let mut rank = vec![usize::MAX; waffle.group.len()];
    let mut n_going = 0;
    for (i, o) in waffle.owner.iter().enumerate() {
        if o.is_some_and(|k| going_ids.contains(&k)) {
            rank[i] = n_going;
            n_going += 1;
        }
    }
    app.going_squares = n_going;

    let screen = app.screen;
    // Small windows: while the list is open the waffle shrinks to one cell per square.
    let mini = g.compact && app.open.is_some() && screen == Screen::Results && app.check.is_none();
    let pm = ((g.legend_x - 3) / 2).max(1);
    let mini_rows = ((waffle.group.len() as i32 + pm - 1) / pm).clamp(1, 4);
    let legend_y = if mini { 3 } else { g.wy };
    let list_top = if mini { 3 + mini_rows.max(4) + 1 } else { g.running_y };
    if app.open.is_some() {
        app.list_rows = (g.list_bottom - list_top - 5).max(1) as usize;
    }
    let scanning = screen == Screen::Scanning;
    let cleaning = screen == Screen::Cleaning;
    let freed = screen == Screen::Freed;
    let snap = app.progress.snapshot();
    let t = app.tick;

    // ---------- header ----------
    let summary = app.scan.as_ref().map(|s| s.summary.clone()).unwrap_or_default();
    let status = if scanning {
        format!("{}  checking your folders   {}", spin(t), thousands(snap.folders_checked))
    } else if cleaning {
        format!("{}  cleaning up", spin(t))
    } else if freed {
        // Frozen when cleaning finished; it never counts on afterwards.
        let secs = app.clean.as_ref().and_then(|r| r.elapsed).map_or(0.0, |d| d.as_secs_f64());
        format!("done in {} s", secs.round().max(1.0))
    } else {
        format!("{} folders checked in {:.1} s", thousands(summary.folders_checked), summary.duration_ms as f64 / 1000.0)
    };
    header(ui, &status, if scanning || cleaning { T2 } else { T3 });

    let found_total: u64 = items.iter().filter(|i| i.category != Category::Running && i.inside.is_none()).map(|i| i.size_bytes).sum();
    let going = app.going_bytes();
    let unit = waffle.unit;
    let report = app.report.clone();
    let freed_bytes = report.as_ref().map_or(0, |r| r.freed_bytes);

    // ---------- headline ----------
    let w = g.w;
    if scanning {
        ui.cv.put(2, 3, "Counting what your agents left behind", T1, None, true);
        let cur = if snap.current.is_empty() { "your folders".to_string() } else { snap.current.clone() };
        ui.cv.put(2, 4, &clip(&format!("Looking in {cur}"), (w - 30) as usize), T3, None, false);
        let x = ui.cv.put_r(w - 3, 3, &size(snap.bytes_found), T1, None, true);
        ui.cv.put_r(x - 2, 3, "found", T3, None, false);
    } else if cleaning {
        ui.cv.put(2, 3, &format!("Cleaning up. Every dark square is {} back.", if unit == GB { "a gigabyte".into() } else { unit_words(unit) }), T1, None, true);
        if let Some(run) = &app.clean {
            let cur = run.progress.snapshot().current;
            ui.cv.put(2, 4, &clip(&format!("Deleting {cur}"), (w - 30) as usize), T3, None, false);
        }
    } else if freed {
        ui.cv.put(2, 3, &format!("Done. {} back on your disk.", round_size(freed_bytes)), T1, None, true);
        ui.cv.put(2, 4, &clip("Your projects still work. Open one, run npm install, and it rebuilds what it needs.", (w - 4) as usize), T2, None, false);
    } else if !mini {
        ui.cv.put(2, 3, &format!("Your agents left {} lying around.", round_size(found_total)), T1, None, true);
        let sub = if app.open.is_some() {
            format!("Every square is {}. The {} squares are the folder you are on.", unit_words(unit), if g.plain { "framed" } else { "white" })
        } else {
            format!("Every square is {}. Pick what goes. Nothing is deleted before you have seen every folder.", unit_words(unit))
        };
        if !g.compact || w > 100 {
            ui.cv.put(2, 4, &clip(&sub, (w - 22) as usize), T2, None, false);
        } else {
            ui.cv.put(2, 4, &format!("Every square is {}.", unit_words(unit)), T2, None, false);
        }
    }
    if !scanning && !mini {
        let (v, label) = if cleaning {
            let shown = app.clean.as_ref().map_or(0.0, |r| r.shown);
            let f = if n_going == 0 { 0 } else { (shown / n_going as f64 * going as f64) as u64 };
            (size(f), "freed")
        } else if freed {
            (size(freed_bytes), "freed")
        } else {
            (size(going), "picked")
        };
        let x = ui.cv.put_r(w - 3, 3, &v, if going > 0 || cleaning || freed { T1 } else { T3 }, None, true);
        ui.cv.put_r(x - 2, 3, label, T3, None, false);
    }

    // ---------- waffle ----------
    let focused = app.selected().filter(|_| app.open.is_some());
    let focused_cat = app.open.map(|o| o.cat);
    let sort_p = app.sorted_at.map_or(1.0, |s| ((t.saturating_sub(s)) as f64 / super::app::SORT_FRAMES as f64).min(1.0));
    let scan_bytes = [snap.category_bytes[0], snap.category_bytes[1], snap.category_bytes[2], 0];
    let scan_unit = pick_unit(&scan_bytes, g.capacity());
    let scan_n: usize = scan_bytes.iter().map(|b| squares_for(*b, scan_unit)).sum();
    let scan_total: u64 = scan_bytes.iter().sum::<u64>().max(1);
    let shuffled = |i: usize, total: [u64; 4], tot: u64| -> Rgb {
        let r = noise(i) * tot as f64;
        let mut acc = 0.0;
        for (gi, b) in total.iter().enumerate() {
            acc += *b as f64;
            if r < acc {
                return if gi == 3 { KEPT } else { dim(group_color(gi as u8)) };
            }
        }
        dim(TEAL)
    };
    let final_bytes = {
        let mut b = [0u64; 4];
        for (i, gr) in waffle.group.iter().enumerate() {
            let _ = i;
            b[*gr as usize] += unit;
        }
        b
    };
    let shown_empty = app.clean.as_ref().map_or(0.0, |r| r.shown);
    for i in 0..g.capacity() {
        let c = if scanning {
            if i >= scan_n { EMPTY } else { shuffled(i, scan_bytes, scan_total) }
        } else if i >= waffle.group.len() {
            EMPTY
        } else if (i as f64) >= sort_p * waffle.group.len() as f64 {
            shuffled(i, final_bytes, final_bytes.iter().sum::<u64>().max(1))
        } else {
            let gr = waffle.group[i];
            let owner = waffle.owner[i];
            let mut c = if gr == 3 {
                KEPT
            } else if cleaning || freed {
                if rank[i] != usize::MAX && (rank[i] as f64) < shown_empty.floor() {
                    EMPTY
                } else if owner.is_some_and(|k| going_ids.contains(&k)) {
                    group_color(gr)
                } else {
                    dim(group_color(gr))
                }
            } else if owner.is_some_and(|k| app.going(&items[k])) {
                group_color(gr)
            } else {
                dim(group_color(gr))
            };
            if let Some(fk) = focused {
                if waffle.of_item.get(&fk).is_some_and(|v| v.contains(&i)) {
                    c = T1;
                } else {
                    let same = match focused_cat {
                        Some(0) => gr == 0 || gr == 3,
                        Some(cat) => gr as usize == cat,
                        None => true,
                    };
                    // Fading the other groups only works with color; without it, it would read as "not picked".
                    if !same && !g.plain {
                        c = mix(c, BG, 0.7);
                    }
                }
            }
            c
        };
        if mini {
            if i < waffle.group.len() && (i as i32) < pm * mini_rows {
                let (x, y) = (2 + (i as i32 % pm) * 2, 3 + i as i32 / pm);
                let ch = if !g.plain {
                    "▄"
                } else {
                    match look_of(c) {
                        Look::Full(gi) => PATTERN[gi],
                        Look::Half(_) => "·",
                        Look::Focus => "*",
                        Look::Empty => " ",
                    }
                };
                ui.cv.set(x, y, ch, c, None, false);
                ui.hit(x, y, 1, 1, Hit::Square(i));
            }
            continue;
        }
        let (x, y0, _, _) = g.square_rect(i);
        if g.plain {
            // Without color: picked = full pattern, not picked = top half, focused = a frame.
            let (top, bottom) = match look_of(c) {
                Look::Full(gi) => (PATTERN[gi].repeat(4), PATTERN[gi].repeat(4)),
                Look::Half(gi) => (PATTERN[gi].repeat(4), "    ".to_string()),
                Look::Focus => ("▛▀▀▜".to_string(), "▙▄▄▟".to_string()),
                Look::Empty => ("····".to_string(), "    ".to_string()),
            };
            ui.cv.put(x, y0, &top, c, None, false);
            ui.cv.put(x, y0 + 1, &bottom, c, None, false);
            continue;
        }
        let py = g.wy * 2 + (i as i32 / g.per) * 5;
        ui.cv.px_rect(x, py, 4, 4, c);
    }
    ui.cv.flush_px();
    if !scanning && !cleaning && !freed && !mini {
        for i in 0..waffle.group.len().min(g.capacity()) {
            let (x, y, ww, hh) = g.square_rect(i);
            ui.hit(x, y, ww, hh, Hit::Square(i));
        }
    }

    // ---------- legend, or the big number ----------
    let lx = g.legend_x;
    if cleaning || freed {
        let n = if freed {
            freed_bytes
        } else if n_going == 0 {
            0
        } else {
            (shown_empty / n_going as f64 * going as f64) as u64
        };
        let (num, unit_s) = big_value(n);
        // Two digits and the unit fit side by side; three digits sit tighter, the unit below.
        let wide = big_width(&num, 10) + 5 <= w - 2 - (lx + 2);
        let pitch = if wide { 10 } else { 9 };
        let bw = big_width(&num, pitch);
        let bx = if wide { lx + 2 } else { (lx + 2).min(w - 2 - bw) };
        let num_top = g.wy + 2;
        let unit_y = if wide { num_top + 6 } else { num_top + 7 };
        let rect_bottom = unit_y.max(num_top + 6);
        let rect_right = if wide { bx + bw + 1 + width(unit_s) as i32 } else { w - 3 };
        app.big_rect = Some(Rect::new(bx as u16, num_top as u16, (rect_right - bx + 1) as u16, (rect_bottom - num_top + 1) as u16));
        let kept: u64 = items.iter().filter(|i| !i.safe && i.category != Category::Running).map(|i| i.size_bytes).sum();
        // The box below starts after everything on the right; it keeps at least 6 rows.
        let latest_box = g.box_bottom - 5;
        let kept_y = rect_bottom + 2;
        let show_kept = kept > 0 && kept_y + 2 <= latest_box;
        let reserved_bottom = if show_kept { kept_y } else { rect_bottom };
        ui.g.box_y = ui.g.box_y.max(reserved_bottom + 2).min(latest_box);
        if (g.wy..=reserved_bottom).contains(&g.running_y) {
            ui.running_right = bx - 3;
        }
        ui.cv.put(bx, g.wy, if freed { "back on your disk" } else { "freed so far" }, T3, None, false);
        if !app.hide_big_number {
            let e = big_number(&mut ui.cv, bx, num_top, &num, T1, pitch);
            if wide {
                ui.cv.put(e + 2, unit_y, unit_s, T1, None, true);
            } else {
                ui.cv.put_r(w - 3, unit_y, unit_s, T1, None, true);
            }
        }
        if show_kept {
            ui.cv.put(bx, kept_y, &swatch(g.plain, 3), KEPT, None, false);
            ui.cv.put(bx + 3, kept_y, &format!("{} kept", size(kept)), T3, None, false);
        }
    } else {
        let room = g.running_y - g.wy;
        let pitch = if mini { 1 } else if room >= 12 { 3 } else if room >= 8 { 2 } else { 1 };
        for li in 0..4usize {
            let y = legend_y + li as i32 * pitch;
            let is_kept = li == 3;
            let cat = li;
            let col = if is_kept { KEPT } else { cat_color(CATS[cat]) };
            let focused_here = !scanning && !is_kept && (app.focus == cat) && app.focus < 3;
            if focused_here {
                ui.cv.bg_rect(lx, y, 26, pitch.min(2), SURF);
                ui.cv.set(lx, y, "▌", col, None, false);
                if pitch >= 2 {
                    ui.cv.set(lx, y + 1, "▌", col, None, false);
                }
            }
            let (bytes, n_cat) = if scanning {
                (if is_kept { 0 } else { snap.category_bytes[cat] }, 0)
            } else if is_kept {
                (items.iter().filter(|i| !i.safe && i.category != Category::Running).map(|i| own_bytes_of(&items, i)).sum(), 0)
            } else {
                let list = app.list(cat);
                (list.iter().map(|&k| &items[k]).filter(|i| i.safe && !app.is_dropped(i)).map(|i| i.size_bytes).sum::<u64>(), list.len())
            };
            if !is_kept {
                let on = !scanning && app.cat_going(cat) > 0;
                ui.check(lx + 1, y, on, col, false);
                if !scanning {
                    ui.hit(lx + 1, y, 3, 1, Hit::CategoryCheck(cat));
                }
            }
            let sw = if is_kept {
                KEPT
            } else if !scanning && app.cat_going(cat) > 0 {
                col
            } else {
                dim(col)
            };
            let sw_text = if g.plain && !is_kept && !scanning && app.cat_going(cat) == 0 { "··".to_string() } else { swatch(g.plain, cat) };
            ui.cv.put(lx + 5, y, &sw_text, sw, None, false);
            ui.cv.put(lx + 8, y, if is_kept { "Kept" } else { cat_short(CATS[cat]) }, T1, None, focused_here);
            if !(scanning && is_kept) {
                let name_w = width(if is_kept { "Kept" } else { cat_short(CATS[cat]) }) as i32;
                let mut amount = short_gb(bytes);
                if lx + 8 + name_w + 1 + width(&amount) as i32 > w - 2 {
                    amount = format!("{:.0} GB", bytes as f64 / GB as f64);
                }
                ui.cv.put_r(w - 3, y, &amount, T2, None, false);
            }
            if pitch >= 2 {
                let note = if is_kept {
                    let all_copies = items.iter().filter(|i| !i.safe && i.category != Category::Running).all(|i| i.kind == Kind::AgentCopy);
                    (if all_copies { "unsaved work" } else { "in use or unsaved" }).to_string()
                } else {
                    let list = app.list(cat);
                    let dropped = list.iter().filter(|&&k| app.is_dropped(&items[k])).count();
                    let recent = list.iter().filter(|&&k| items[k].safe && !items[k].preselect && !app.going(&items[k])).count();
                    if scanning || n_cat == 0 {
                        cat_note(CATS[cat]).to_string()
                    } else if dropped > 0 {
                        format!("{dropped} kept by you")
                    } else if recent > 0 && cat != 3 {
                        format!("{recent} used this week")
                    } else {
                        cat_note(CATS[cat]).to_string()
                    }
                };
                ui.cv.put(lx + 8, y + 1, &note, T3, None, false);
            }
            if !scanning && !is_kept {
                ui.hit(lx + 4, y, 26 - 4, pitch.min(2), Hit::Category(cat));
            }
        }
    }

    // ---------- lower part ----------
    if let (Some(o), Screen::Results) = (app.open, screen) {
        draw_list(ui, app, &items, &home, o, list_top);
    } else {
        running_line(ui, app, &items, scanning, cleaning, freed, report.as_ref());
        if scanning {
            what_is_happening(ui);
        } else if cleaning {
            deleted_box(ui, app, &items, &home);
        } else if freed {
            what_happened(ui, app, &items);
        } else {
            explain_box(ui, app, &items);
        }
    }

    // ---------- message, hint and footer ----------
    if let Some(m) = app.message.as_ref().filter(|_| screen != Screen::Freed || app.card_path.is_none()) {
        ui.cv.put(4, g.h - 3, &clip(m, (g.w - 8) as usize), T1, None, false);
    } else if screen == Screen::Results && app.open.is_none() && !g.compact {
        let hint = if going > 0 {
            "Press c to check what will happen. Nothing is deleted before that."
        } else {
            "Press a to pick everything safe, or move with ↑↓ and pick with space."
        };
        ui.cv.put(4, g.h - 4, hint, T3, None, false);
    }
    match screen {
        Screen::Scanning => ui.footer(&[("esc", "stop", Act::Back), ("q", "quit", Act::Quit)], Some("Nothing is deleted while scanning.")),
        Screen::Cleaning => ui.footer(&[("esc", "stop safely", Act::StopCleaning)], None),
        Screen::Freed => ui.footer(&[("s", "share card", Act::Share), ("r", "scan again", Act::Rescan), ("q", "quit", Act::Quit)], None),
        Screen::Results if app.open.is_some() => ui.footer(
            &[
                ("↑↓", "move", Act::Down),
                ("space", "keep / delete", Act::Toggle),
                ("←", "back", Act::Back),
                ("o", "open folder", Act::OpenFolder),
                ("enter", "check & clean", Act::LastLook),
                ("q", "quit", Act::Quit),
            ],
            None,
        ),
        Screen::Results => ui.footer(
            &[
                ("a", "pick all safe", Act::PickAll),
                ("space", "pick", Act::Toggle),
                ("↑↓", "move", Act::Down),
                ("→", "see folders", Act::Open),
                ("c", "check & clean", Act::LastLook),
                ("q", "quit", Act::Quit),
            ],
            None,
        ),
    }

    if app.check.is_some() && screen == Screen::Results {
        // Everything behind the dialog fades and stops being clickable.
        ui.hits.clear();
        ui.cv.dim_all(0.74);
        last_look(ui, app, &items, &home);
    }
}

fn own_bytes_of(items: &[Item], i: &Item) -> u64 {
    let nested: u64 = items.iter().filter(|x| x.inside.as_deref() == Some(i.id.as_str())).map(|x| x.size_bytes).sum();
    i.size_bytes.saturating_sub(nested)
}

/// "90 GB" or "350 MB", rounded, for headlines.
fn round_size(b: u64) -> String {
    if b >= GB { format!("{} GB", (b as f64 / GB as f64).round()) } else { size(b) }
}

/// The legend's right column: "32 GB", or one decimal below 10 GB.
fn short_gb(b: u64) -> String {
    let gb = b as f64 / GB as f64;
    if gb >= 10.0 {
        format!("{gb:.0} GB")
    } else if gb >= 0.1 {
        format!("{gb:.1} GB")
    } else if b > 0 {
        format!("{} MB", (b as f64 / 1_048_576.0).round())
    } else {
        "0 GB".into()
    }
}

/// The big number and its unit.
fn big_value(b: u64) -> (String, &'static str) {
    if b >= 1000 * GB {
        (format!("{}", (b as f64 / (1024.0 * GB as f64)).round()), "TB")
    } else if b >= GB {
        (format!("{}", (b as f64 / GB as f64).round()), "GB")
    } else {
        (format!("{}", (b as f64 / 1_048_576.0).round()), "MB")
    }
}

fn running_line(ui: &mut Ui, app: &App, items: &[Item], scanning: bool, cleaning: bool, freed: bool, report: Option<&crate::model::CleanReport>) {
    let g = ui.g;
    let y = g.running_y;
    let servers: Vec<&Item> = items.iter().filter(|i| i.category == Category::Running).collect();
    let mem: u64 = servers.iter().filter_map(|i| i.server.as_ref()).map(|s| s.memory_bytes).sum();
    let focused = !scanning && !cleaning && !freed && app.focus == 3;
    if focused {
        ui.cv.bg_rect(2, y, ui.running_right - 1, 1, SURF);
        ui.cv.set(2, y, "▌", PINK, None, false);
    }
    let stopped = report.map_or(0, |r| r.stopped);
    if freed && stopped > 0 {
        ui.check(4, y, true, PINK, false);
        ui.cv.put(10, y, &format!("{} stopped", plural(stopped as usize, "preview server", "preview servers")), T2, None, false);
        ui.cv.put_r(ui.running_right, y, "memory back", T3, None, false);
        return;
    }
    if !scanning {
        ui.check(4, y, app.cat_going(3) > 0, PINK, false);
        if !cleaning && !freed {
            ui.hit(4, y, 3, 1, Hit::CategoryCheck(3));
        }
    }
    if !servers.is_empty() {
        ui.cv.set(8, y, spin(app.tick), PINK, None, false);
    }
    let text = if scanning {
        "looking for preview servers your agents forgot".to_string()
    } else if servers.is_empty() {
        "no preview servers your agents forgot.".to_string()
    } else {
        let ports: Vec<String> = servers.iter().filter_map(|i| i.server.as_ref()).map(|s| s.port.to_string()).collect();
        let list = match ports.len() {
            1 => format!("port {}", ports[0]),
            n => format!("ports {} and {}", ports[..n - 1].join(", "), ports[n - 1]),
        };
        format!("{} your agents forgot, on {list}", plural(servers.len(), "preview server", "preview servers"))
    };
    let right = if servers.is_empty() { String::new() } else { format!("{} memory", size(mem)) };
    let x = ui.cv.put(10, y, "Still running: ", T1, None, focused);
    let room = (ui.running_right - width(&right) as i32 - 1 - x).max(0) as usize;
    ui.cv.put(x, y, &clip(&text, room), T2, None, false);
    if ui.running_right - width(&right) as i32 > x {
        ui.cv.put_r(ui.running_right, y, &right, T3, None, false);
    }
    if !scanning && !cleaning && !freed {
        ui.hit(8, y, g.w - 12, 1, Hit::Category(3));
    }
}

fn what_is_happening(ui: &mut Ui) {
    let g = ui.g;
    let h = g.box_bottom - g.box_y + 1;
    ui.titled_box(2, g.box_y, g.w - 4, h, "What is happening", T3, T2, None);
    let lines = [
        ("agent-litter is looking through your folders for what AI coding agents leave behind:", T1),
        ("copies of your projects, downloaded packages, build files and servers nobody stopped.", T1),
        ("", T1),
        ("Nothing is deleted while it looks. You will see every folder first.", T2),
    ];
    for (j, (l, c)) in lines.iter().enumerate() {
        let y = g.box_y + 2 + j as i32;
        if y < g.box_bottom {
            ui.cv.put(5, y, &clip(l, (g.w - 10) as usize), *c, None, false);
        }
    }
}

/// Short project summary: "linkbin 4.2 GB · tiny-crm 3.6 GB · 18 more".
fn biggest(app: &App, items: &[Item], cat: usize, room: usize) -> String {
    let mut by: Vec<(String, u64)> = Vec::new();
    for &k in &app.list(cat) {
        let i = &items[k];
        if !i.safe {
            continue;
        }
        let name = i.project.as_ref().map_or_else(|| i.label.clone(), |p| p.name.clone());
        match by.iter_mut().find(|(n, _)| *n == name) {
            Some(e) => e.1 += i.size_bytes,
            None => by.push((name, i.size_bytes)),
        }
    }
    by.sort_by_key(|e| std::cmp::Reverse(e.1));
    let mut out = String::new();
    for (j, (n, b)) in by.iter().enumerate() {
        let part = format!("{n} {}", size(*b));
        let rest = by.len() - j - 1;
        let tail = if rest > 0 { format!("   ·   {rest} more") } else { String::new() };
        let cand = if out.is_empty() { part.clone() } else { format!("{out}   ·   {part}") };
        if width(&cand) + width(&tail) > room || j >= 3 {
            let rest = by.len() - j;
            if out.is_empty() {
                return clip(&cand, room);
            }
            return format!("{out}   ·   {rest} more");
        }
        out = cand;
    }
    out
}

fn names(list: &[String]) -> String {
    match list.len() {
        0 => String::new(),
        1 => list[0].clone(),
        2 => format!("{} and {}", list[0], list[1]),
        n => format!("{}, {} and {} more", list[0], list[1], n - 2),
    }
}

fn explain_box(ui: &mut Ui, app: &App, items: &[Item]) {
    let g = ui.g;
    let cat = app.focus;
    let c = CATS[cat];
    let col = cat_color(c);
    let h = g.box_bottom - g.box_y + 1;
    ui.titled_box(2, g.box_y, g.w - 4, h, cat_title(c), dim(col), col, None);
    let room = (g.w - 10) as usize;
    let (l1, l2) = cat_lines(c);
    let mut lines: Vec<(Option<&str>, String, Rgb)> = vec![(None, l1.into(), T1), (None, l2.into(), col)];
    let list = app.list(cat);
    let mut extra: Vec<(Option<&str>, String, Rgb)> = Vec::new();
    if c == Category::Running {
        let ports: Vec<String> = list
            .iter()
            .filter_map(|&k| {
                let i = &items[k];
                let s = i.server.as_ref()?;
                let p = i.project.as_ref().map_or("unknown project", |p| p.name.as_str());
                Some(format!("{} {} ({})", s.port, p, running_for(s.started_at, app.now)))
            })
            .collect();
        extra.push((Some("Ports"), if ports.is_empty() { "none right now".into() } else { ports.join("   ·   ") }, T2));
    } else if !list.is_empty() {
        extra.push((Some("Biggest"), biggest(app, items, cat, room - 14), T2));
    } else {
        extra.push((Some("Found"), "nothing of this kind. Your agents left none here.".into(), T2));
    }
    let kept: Vec<&Item> = list.iter().map(|&k| &items[k]).filter(|i| !i.safe).collect();
    if !kept.is_empty() {
        let kn: Vec<String> = kept.iter().map(|i| i.project.as_ref().map_or_else(|| i.label.clone(), |p| p.name.clone())).collect();
        let text = if c == Category::Copies && kept.iter().all(|i| i.copy.is_some()) {
            format!("{} {} work that exists only in their copy. Those stay.", names(&kn), if kn.len() == 1 { "has" } else { "have" })
        } else {
            format!("{} stay: {}", names(&kn), kept[0].kept_reason.clone().unwrap_or_default())
        };
        extra.push((Some(if g.plain { "░░ squares" } else { "Grey squares" }), text, T2));
    }
    let dropped: Vec<String> = list
        .iter()
        .map(|&k| &items[k])
        .filter(|i| app.is_dropped(i))
        .map(|i| i.project.as_ref().map_or_else(|| i.label.clone(), |p| p.name.clone()))
        .collect();
    if !dropped.is_empty() {
        extra.push((Some("Kept by you"), names(&dropped), T2));
    }
    let recent = list.iter().filter(|&&k| items[k].safe && !items[k].preselect && !app.going(&items[k]) && items[k].recent).count();
    if recent > 0 {
        extra.push((
            Some("Not picked"),
            format!("{} you used this week. Pick them in the list if you want.", cat_count(c, recent)),
            T2,
        ));
    }
    let mut y = g.box_y + 2;
    let last = g.box_bottom - 1;
    let chip_y = last;
    for (label, text, c2) in lines.drain(..) {
        if y >= chip_y {
            break;
        }
        let _ = label;
        ui.cv.put(5, y, &clip(&text, room), c2, None, false);
        y += 1;
    }
    y += 1;
    for (label, text, c2) in extra {
        if y >= chip_y {
            break;
        }
        ui.cv.put(5, y, label.unwrap_or(""), T3, None, false);
        ui.cv.put(19, y, &clip(&text, room - 14), c2, None, false);
        y += 1;
    }
    let n = list.len();
    let chip = if c == Category::Running {
        format!("See all {} and what they belong to", cat_count(c, n))
    } else {
        format!("See all {} and where they are", cat_count(c, n))
    };
    let x = ui.keys(5, chip_y, &[("→", &chip, Act::Open)], T1, SURF2, T1);
    ui.cv.put(x, chip_y, &clip("every path, its size, and when you last used it", (g.w - 3 - x).max(0) as usize), T3, None, false);
}

fn draw_list(ui: &mut Ui, app: &mut App, items: &[Item], home: &std::path::Path, o: super::app::Open, y0: i32) {
    let g = ui.g;
    let c = CATS[o.cat];
    let col = cat_color(c);
    let list = app.list(o.cat);
    let yb = g.list_bottom;
    let vis = app.list_rows.max(1);
    let top = o.top.min(list.len().saturating_sub(vis));
    let going: Vec<usize> = list.iter().copied().filter(|&k| app.going(&items[k])).collect();
    let going_bytes: u64 = going.iter().map(|&k| items[k].size_bytes).sum();
    let title = if c == Category::Running {
        format!("Still running · {}", cat_count(c, list.len()))
    } else {
        format!("{} · {} · {}", cat_title(c), cat_count(c, going.len()), size(going_bytes))
    };
    let shown = vis.min(list.len());
    let right = if list.is_empty() { String::new() } else { format!("{}–{} of {}", top + 1, top + shown, list.len()) };
    ui.titled_box(2, y0, g.w - 4, yb - y0 + 1, &title, dim(col), col, Some(&right));

    // Columns from the right: sentence, size, last used; the path gets the rest.
    // Wide windows show the long sentences; narrow ones drop "Last used" (it is in the line below).
    let sent_w = (((g.w - 14) as f32 * 0.36) as i32).clamp(18, 46);
    let sent_x = g.w - 4 - sent_w;
    let size_r = sent_x - 2;
    let show_used = g.w >= 100;
    let used_w = if show_used { 13 } else { 0 };
    let used_x = size_r - 8 - 1 - used_w;
    let path_x = 9;
    let path_w = (used_x - 2 - path_x).max(10) as usize;
    let server = c == Category::Running;
    ui.cv.put(path_x, y0 + 1, if server { "Server" } else { "Folder" }, T3, None, false);
    if show_used {
        ui.cv.put(used_x, y0 + 1, if server { "Running for" } else { "Last used" }, T3, None, false);
    }
    ui.cv.put_r(size_r, y0 + 1, if server { "Memory" } else { "Size" }, T3, None, false);
    ui.cv.put(sent_x, y0 + 1, if server { "If you stop it" } else { "If you delete it" }, T3, None, false);

    if list.is_empty() {
        ui.cv.put(path_x, y0 + 3, "Nothing of this kind was found.", T2, None, false);
    }
    for j in 0..shown {
        let li = top + j;
        let k = list[li];
        let it = &items[k];
        let y = y0 + 2 + j as i32;
        let f = li == o.sel;
        let kept = !it.safe;
        let is_going = app.going(it);
        let dropped = app.is_dropped(it);
        let muted = kept || !is_going;
        if f {
            ui.cv.bg_rect(3, y, g.w - 6, 1, SURF);
            ui.cv.set(3, y, "▌", if kept { T3 } else { col }, None, false);
        }
        ui.check(5, y, is_going, col, kept);
        if server {
            let s = it.server.as_ref();
            let x = ui.cv.put(path_x, y, &format!("localhost:{}", s.map_or(0, |s| s.port)), if muted { T2 } else { T1 }, None, !muted);
            let pname = it.project.as_ref().map_or("unknown project", |p| p.name.as_str());
            ui.cv.put(x + 2, y, &clip(&format!("{} for {pname}", s.map_or("", |s| s.process_name.as_str())), (used_x - x - 4).max(0) as usize), T3, None, false);
            if show_used {
                ui.cv.put(used_x, y, &running_for(it.last_used, app.now), T2, None, false);
            }
            ui.cv.put_r(size_r, y, &size(s.map_or(0, |s| s.memory_bytes)), if muted { T3 } else { T1 }, None, false);
        } else {
            ui.path(path_x, y, it, home, path_w, muted, col);
            let recent = it.recent && !muted;
            if show_used {
                ui.cv.put(used_x, y, &ago(it.last_used, app.now), if recent { T1 } else { T2 }, None, recent);
            }
            ui.cv.put_r(size_r, y, &size(it.size_bytes), if muted { T3 } else { T1 }, None, false);
        }
        let (options, sc, b) = row_sentence(it, is_going, dropped);
        ui.cv.put(sent_x, y, &fit_sentence(&options, sent_w as usize), sc, None, b);
        ui.hit(3, y, g.w - 6, 1, Hit::Row(li));
        ui.hit(5, y, 3, 1, Hit::RowCheck(li));
    }
    // Scrollbar.
    if list.len() > vis {
        let x = g.w - 4;
        for j in 0..vis as i32 {
            ui.cv.set(x, y0 + 2 + j, "│", RULE, None, false);
        }
        let th = ((vis * vis) as f64 / list.len() as f64).round().max(1.0) as i32;
        let ty = ((vis as i32 - th) as f64 * top as f64 / (list.len() - vis).max(1) as f64).round() as i32;
        for j in 0..th {
            ui.cv.set(x, y0 + 2 + ty + j, "┃", T3, None, false);
        }
    }
    // The focused folder in full, and what it is.
    ui.cv.hl(4, yb - 3, g.w - 8, RULE);
    if let Some(&k) = list.get(o.sel) {
        let it = &items[k];
        let muted = !app.going(it);
        let extra = match &it.server {
            Some(s) => format!("·  port {}, {}", s.port, s.command),
            None if it.kind == Kind::AgentCopy => format!("·  {}  ·  {} files", agent_label(it), thousands(it.files)),
            None if show_used => format!("·  {} files", thousands(it.files)),
            None => format!("·  {}  ·  {} files", ago(it.last_used, app.now), thousands(it.files)),
        };
        let room = (g.w - 10 - width(&extra) as i32 - 2).max(20) as usize;
        let x = if it.path.as_os_str().is_empty() {
            ui.cv.put(5, yb - 2, &it.display_path, T2, None, false)
        } else {
            ui.path(5, yb - 2, it, home, room, muted, col)
        };
        ui.cv.put(x + 2, yb - 2, &clip(&extra, (g.w - 6 - x - 2).max(0) as usize), T3, None, false);
        ui.cv.put(5, yb - 1, &clip(&detail_sentence(it), (g.w - 10) as usize), T2, None, false);
    }
}

fn agent_label(i: &Item) -> String {
    match i.agent {
        Some(crate::model::Agent::Unknown) => "copy (unknown tool)".into(),
        Some(a) => format!("made by {}", a.name()),
        None => "copy".into(),
    }
}

fn kind_word(i: &Item) -> &'static str {
    match i.category {
        Category::Copies => "agent copy",
        Category::Packages => "packages",
        Category::Builds => "build files",
        Category::Running => "server",
    }
}

fn deleted_box(ui: &mut Ui, app: &App, items: &[Item], home: &std::path::Path) {
    let g = ui.g;
    let h = g.box_bottom - g.box_y + 1;
    ui.titled_box(2, g.box_y, g.w - 4, h, "Deleted", T3, T2, None);
    let Some(run) = &app.clean else { return };
    let done = run.progress.finished();
    let room = (h - 3).max(1) as usize;
    for (j, (id, outcome)) in done.iter().rev().take(room).enumerate() {
        let Some(it) = items.iter().find(|i| &i.id == id) else { continue };
        let y = g.box_y + 2 + j as i32;
        let first = j == 0;
        let col = cat_color(it.category);
        let (mark, mc) = match outcome {
            Outcome::Deleted | Outcome::Stopped => ("✓", if first { col } else { dim(col) }),
            _ => ("·", T3),
        };
        ui.cv.set(5, y, mark, mc, None, false);
        let size_r = g.w - 26;
        if it.category == Category::Running {
            let port = it.server.as_ref().map_or(0, |s| s.port);
            ui.cv.put(8, y, &format!("localhost:{port}  stopped"), if first { T1 } else { T3 }, None, false);
        } else {
            ui.path(8, y, it, home, (size_r - 10 - 8).max(10) as usize, !first, col);
            ui.cv.put_r(size_r, y, &size(it.size_bytes), if first { T1 } else { T3 }, None, false);
        }
        let note = match outcome {
            Outcome::Deleted | Outcome::Stopped => kind_word(it).to_string(),
            Outcome::Failed => "could not delete".into(),
            _ => "left alone".into(),
        };
        ui.cv.put(size_r + 4, y, &note, T3, None, false);
    }
}

fn what_happened(ui: &mut Ui, app: &App, items: &[Item]) {
    let g = ui.g;
    let h = g.box_bottom - g.box_y + 1;
    ui.titled_box(2, g.box_y, g.w - 4, h, "What happened", T3, T2, None);
    let Some(r) = &app.report else { return };
    let count = |c: Category, o: Outcome| r.results.iter().filter(|x| x.category == Some(c) && x.outcome == o).count();
    let mut parts: Vec<(String, Rgb, bool)> = Vec::new();
    for (c, one, many) in [
        (Category::Copies, "agent copy", "agent copies"),
        (Category::Packages, "package folder", "package folders"),
        (Category::Builds, "build folder", "build folders"),
    ] {
        let n = count(c, Outcome::Deleted);
        if n > 0 {
            parts.push(("✓".into(), cat_color(c), false));
            parts.push((format!(" {}   ", plural(n, one, many)), T1, true));
        }
    }
    if parts.is_empty() {
        parts.push(("Nothing was deleted.   ".into(), T2, false));
    } else {
        parts.push(("deleted.   ".into(), T2, false));
    }
    let stopped = count(Category::Running, Outcome::Stopped);
    if stopped > 0 {
        parts.push(("✓".into(), PINK, false));
        parts.push((format!(" {}.", plural(stopped, "server stopped", "servers stopped")), T1, true));
    }
    let y = g.box_y + 2;
    let runs: Vec<(&str, Rgb, bool)> = parts.iter().map(|(s, c, b)| (s.as_str(), *c, *b)).collect();
    ui.cv.runs(5, y, &runs);
    let kept: Vec<String> = items
        .iter()
        .filter(|i| !i.safe && i.category != Category::Running)
        .map(|i| i.project.as_ref().map_or_else(|| i.label.clone(), |p| p.name.clone()))
        .collect();
    let yours = r.results.len() as u64 - r.deleted - r.stopped - r.failed - r.skipped;
    let _ = yours;
    let mut still = Vec::new();
    if !kept.is_empty() {
        still.push(format!("{} (work that exists only there, or still in use)", names(&kept)));
    }
    let not_picked = items.iter().filter(|i| i.safe && i.category != Category::Running && !app.clean.as_ref().is_some_and(|c| c.going.iter().any(|&k| items[k].id == i.id))).count();
    if not_picked > 0 {
        still.push(format!("the {} you did not pick", plural(not_picked, "folder", "folders")));
    }
    let mut yy = y + 1;
    // Text never runs into the row of the card key (the last row inside the box).
    let last_text = g.box_bottom - 2;
    for (j, line) in still.iter().enumerate() {
        if yy > last_text {
            break;
        }
        let text = if j == 0 { format!("Still there: {line}.") } else { format!("And {line}.") };
        ui.cv.put(5, yy, &clip(&text, (g.w - 10) as usize), T2, None, false);
        yy += 1;
    }
    if r.failed > 0 && yy <= last_text {
        ui.cv.put(5, yy, &clip(&format!("{} could not be removed completely. A program may still use them; try again later.", plural(r.failed as usize, "folder", "folders")), (g.w - 10) as usize), ORANGE, None, false);
        yy += 1;
    }
    let ky = (yy + 1).min(g.box_bottom - 1);
    let x = ui.keys(5, ky, &[("s", "Make a card for X", Act::Share)], T1, SURF2, T1);
    let note = match &app.card_path {
        Some(p) => format!("saved: {}", p.display()),
        None => "your squares as an image, ready to post".into(),
    };
    ui.cv.put(x, ky, &clip(&note, (g.w - 3 - x).max(0) as usize), if app.card_path.is_some() { T2 } else { T3 }, None, false);
}

fn last_look(ui: &mut Ui, app: &mut App, items: &[Item], home: &std::path::Path) {
    let g = ui.g;
    let Some(chk) = app.check else { return };
    let going = app.going_items();
    let going_bytes = app.going_bytes();
    let w = 86.min(g.w - 4);
    let h = if chk.all { g.h - 4 } else { 17.min(g.h - 2) };
    let x = (g.w - w) / 2;
    let y = (g.h - h) / 2;
    ui.cv.boxed(x, y, w, h, T3, Some(SURF));
    ui.cv.put(x + 2, y, " Last look. Nothing is gone yet. ", T1, Some(SURF), true);
    let folders = going.iter().filter(|&&k| items[k].category != Category::Running).count();
    if chk.all {
        ui.cv.put(x + 3, y + 2, &format!("Every folder that will be deleted ({}):", thousands(folders as u64)), T1, None, false);
        let rows = (h - 8).max(1) as usize;
        let top = chk.top.min(going.len().saturating_sub(rows));
        if let Some(c) = &mut app.check {
            c.top = top;
        }
        for (j, &k) in going.iter().skip(top).take(rows).enumerate() {
            let it = &items[k];
            let yy = y + 4 + j as i32;
            let col = cat_color(it.category);
            ui.cv.put(x + 3, yy, &swatch(g.plain, group_of(it) as usize), col, None, false);
            if it.category == Category::Running {
                let port = it.server.as_ref().map_or(0, |s| s.port);
                ui.cv.put(x + 7, yy, &format!("localhost:{port}  stop"), T1, None, false);
            } else {
                ui.path(x + 7, yy, it, home, (w - 22) as usize, false, col);
                ui.cv.put_r(x + w - 3, yy, &size(it.size_bytes), T1, None, false);
            }
        }
        ui.cv.hl(x + 2, y + h - 4, w - 4, RULE);
        let kx = ui.keys(x + 3, y + h - 3, &[("enter", &format!("Clean up {}", size(going_bytes)), Act::CleanNow)], BG, T1, T1);
        ui.keys(kx + 4, y + h - 3, &[("esc", "Back to the summary", Act::Back), ("↑↓", "scroll", Act::Down)], T1, SURF2, T3);
        return;
    }
    if going.is_empty() {
        ui.cv.put(x + 3, y + 2, "Nothing is picked. Go back and pick what should go.", T1, None, false);
        ui.keys(x + 3, y + h - 4, &[("esc", "Back", Act::Back)], T1, SURF2, T3);
        return;
    }
    ui.cv.put(x + 3, y + 2, "Here is the plan. It only runs when you press enter.", T1, None, false);
    let mut row = y + 4;
    for (ci, c) in CATS.iter().enumerate() {
        let g_items: Vec<&Item> = going.iter().map(|&k| &items[k]).filter(|i| i.category == *c).collect();
        if g_items.is_empty() {
            continue;
        }
        let (label, note, amount) = match c {
            Category::Copies => (plural(g_items.len(), "agent copy", "agent copies"), "your real projects stay as they are", size(g_items.iter().map(|i| i.size_bytes).sum())),
            Category::Packages => (plural(g_items.len(), "package folder", "package folders"), "come back when you install again", size(g_items.iter().map(|i| i.size_bytes).sum())),
            Category::Builds => (plural(g_items.len(), "build folder", "build folders"), "come back on the next build", size(g_items.iter().map(|i| i.size_bytes).sum())),
            Category::Running => (plural(g_items.len(), "preview server", "preview servers"), "start again with npm run dev", "stop".into()),
        };
        ui.cv.put(x + 3, row, &swatch(g.plain, ci.min(3)), cat_color(*c), None, false);
        ui.cv.put(x + 7, row, &label, T1, None, false);
        ui.cv.put_r(x + 37, row, &amount, T1, None, true);
        ui.cv.put(x + 40, row, &clip(note, (w - 43) as usize), T3, None, false);
        row += 1;
    }
    row += 1;
    let kept: Vec<&Item> = items.iter().filter(|i| !i.safe && i.category != Category::Running).collect();
    let stays = if kept.is_empty() {
        "your code, .env files and git history.".to_string()
    } else if kept.iter().all(|i| i.kind == Kind::AgentCopy) {
        format!("your code, .env files, git history and the {} with unsaved work.", plural(kept.len(), "copy", "copies"))
    } else {
        format!("your code, .env files, git history and the {} that are in use or unsaved.", plural(kept.len(), "folder", "folders"))
    };
    let kept_sw = swatch(g.plain, 3);
    let sx = ui.cv.runs(x + 3, row, &[(&kept_sw, KEPT, false), (" Stays: ", T2, false)]);
    ui.cv.put(sx, row, &clip(&stays, (x + w - 3 - sx).max(0) as usize), T3, None, false);
    row += 1;
    let yours: Vec<&Item> = items
        .iter()
        .filter(|i| i.safe && i.category != Category::Running && !app.going(i))
        .collect();
    if !yours.is_empty() {
        let keep_sw = if g.plain { "··".to_string() } else { "██".to_string() };
        ui.cv.runs(x + 3, row, &[(&keep_sw, dim(ORANGE), false), (" You keep: ", T2, false)]);
        let first = yours.iter().max_by_key(|i| i.size_bytes).copied();
        if let Some(it) = first {
            let e = ui.path(x + 16, row, it, home, 44, true, ORANGE);
            let more = if yours.len() > 1 { format!(" and {} more", yours.len() - 1) } else { String::new() };
            ui.cv.put(e + 2, row, &clip(&format!("{}{more}", size(it.size_bytes)), (x + w - 3 - e - 2).max(0) as usize), T3, None, false);
        }
    }
    let ry = y + h - 5;
    ui.cv.hl(x + 2, ry, w - 4, RULE);
    let kx = ui.keys(x + 3, ry + 1, &[("enter", &format!("Clean up {}", size(going_bytes)), Act::CleanNow)], BG, T1, T1);
    ui.keys(kx + 4, ry + 1, &[("esc", "Back", Act::Back), ("l", &format!("Show all {} folders", thousands(folders as u64)), Act::ShowAll)], T1, SURF2, T3);
    ui.cv.put(x + 3, ry + 3, "Only folders the scan found itself can be deleted. Nothing else.", T3, None, false);
}
