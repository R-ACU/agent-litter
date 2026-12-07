//! State of the screen and everything the user can do. Rendering lives in
//! `view.rs`; this file has no drawing in it.

use super::words::CATS;
use crate::clean::{CleanOptions, CleanProgress};
use crate::model::{CleanReport, Item, ScanResult};
use crate::scan::{Progress, ScanOptions};
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::layout::Rect;
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Screen {
    Scanning,
    Results,
    Cleaning,
    Freed,
}

/// The list of folders of one category, opened from the explanation box.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Open {
    pub cat: usize,
    pub sel: usize,
    pub top: usize,
}

/// The "last look" dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Check {
    /// Shows every folder instead of the summary.
    pub all: bool,
    pub top: usize,
}

/// Things that can be clicked. `view.rs` records where each one was drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Hit {
    /// A waffle square (its index).
    Square(usize),
    /// A category entry (0..4: copies, packages, builds, running).
    Category(usize),
    /// The checkbox of a category.
    CategoryCheck(usize),
    /// A row of the open list (index into the list).
    Row(usize),
    /// The checkbox of a row.
    RowCheck(usize),
    /// A key shown on screen.
    Key(Act),
}

/// Actions, shared by keys, footer chips and dialog buttons.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Act {
    Up,
    Down,
    PageUp,
    PageDown,
    Open,
    Back,
    Toggle,
    PickAll,
    LastLook,
    CleanNow,
    ShowAll,
    OpenFolder,
    StopCleaning,
    Share,
    Rescan,
    Quit,
}

pub struct CleanRun {
    pub progress: Arc<CleanProgress>,
    handle: Option<JoinHandle<CleanReport>>,
    /// Items being cleaned (indices into the scan's items).
    pub going: Vec<usize>,
    pub going_bytes: u64,
    /// Squares shown empty so far (eases towards the real progress).
    pub shown: f64,
    pub started: std::time::Instant,
    /// How long the clean took, set once when it finished.
    pub elapsed: Option<std::time::Duration>,
}

impl CleanRun {
    /// A clean that is only shown, never run (previews).
    #[doc(hidden)]
    pub fn preview(progress: Arc<CleanProgress>, going: Vec<usize>, going_bytes: u64, shown: f64) -> CleanRun {
        CleanRun { progress, handle: None, going, going_bytes, shown, started: std::time::Instant::now(), elapsed: None }
    }
}

pub struct App {
    pub screen: Screen,
    pub opts: ScanOptions,
    pub scan: Option<Arc<ScanResult>>,
    pub progress: Arc<Progress>,
    scan_handle: Option<JoinHandle<ScanResult>>,
    /// Category switches (copies, packages, builds, running).
    pub picked: [bool; 4],
    /// Items the user took out although they would be picked.
    pub dropped: HashSet<String>,
    /// Items the user put in although they are not picked by default.
    pub added: HashSet<String>,
    /// Focused category (0..4).
    pub focus: usize,
    pub open: Option<Open>,
    pub check: Option<Check>,
    pub clean: Option<CleanRun>,
    pub report: Option<CleanReport>,
    /// Clickable areas of the last frame.
    pub hits: Vec<(Rect, Hit)>,
    /// Rows the open list showed in the last frame.
    pub list_rows: usize,
    pub message: Option<String>,
    pub card_path: Option<PathBuf>,
    /// Frame counter (spinners, animations).
    pub tick: u64,
    /// Frame when the scan finished (the waffle sorts itself after it).
    pub sorted_at: Option<u64>,
    /// "Now" for ages, in Unix seconds.
    pub now: i64,
    pub quit: bool,
    /// Opens a folder in the file manager (replaced in tests).
    pub opener: fn(&Path),
    /// Folder for the share card (default: Downloads or home).
    pub card_dir: Option<PathBuf>,
    /// NO_COLOR is set: patterns instead of colors.
    pub plain: bool,
    /// Where the big freed number was drawn in the last frame.
    pub big_rect: Option<Rect>,
    /// Leaves the big number out (tests check nothing else draws there).
    #[doc(hidden)]
    pub hide_big_number: bool,
    /// Owner item of each waffle square in the last frame.
    pub square_owner: Vec<Option<usize>>,
    /// Squares that belong to picked folders (they empty while cleaning).
    pub going_squares: usize,
}

/// Frames the waffle takes to sort itself after the scan.
pub const SORT_FRAMES: u64 = 24;

impl App {
    /// Starts scanning in the background.
    pub fn start(opts: ScanOptions) -> App {
        let mut app = App::empty(opts);
        app.begin_scan();
        app
    }

    /// A scanning screen with no scan running (previews).
    #[doc(hidden)]
    pub fn preview_scanning(opts: ScanOptions) -> App {
        App::empty(opts)
    }

    fn empty(opts: ScanOptions) -> App {
        App {
            screen: Screen::Scanning,
            opts,
            scan: None,
            progress: Arc::new(Progress::new()),
            scan_handle: None,
            picked: [true; 4],
            dropped: HashSet::new(),
            added: HashSet::new(),
            focus: 0,
            open: None,
            check: None,
            clean: None,
            report: None,
            hits: Vec::new(),
            list_rows: 9,
            message: None,
            card_path: None,
            tick: 0,
            sorted_at: None,
            now: crate::scan::now(),
            quit: false,
            opener: open_in_file_manager,
            card_dir: None,
            plain: std::env::var_os("NO_COLOR").is_some_and(|v| !v.is_empty()),
            big_rect: None,
            hide_big_number: false,
            square_owner: Vec::new(),
            going_squares: 0,
        }
    }

    /// An app that already has a scan (tests, or a front end that scanned itself).
    pub fn with_scan(opts: ScanOptions, scan: ScanResult) -> App {
        let mut app = App::empty(opts);
        app.now = scan.scanned_at;
        app.scan = Some(Arc::new(scan));
        app.screen = Screen::Results;
        app.sorted_at = None;
        app
    }

    fn begin_scan(&mut self) {
        self.progress = Arc::new(Progress::new());
        let (opts, progress) = (self.opts.clone(), self.progress.clone());
        self.scan_handle = Some(std::thread::spawn(move || crate::scan::scan(&opts, &progress)));
        self.screen = Screen::Scanning;
        self.scan = None;
        self.report = None;
        self.clean = None;
        self.open = None;
        self.check = None;
        self.dropped.clear();
        self.added.clear();
        self.picked = [true; 4];
        self.card_path = None;
        self.message = None;
    }

    /// Called once per frame: picks up finished background work.
    pub fn update(&mut self) {
        self.tick += 1;
        if self.scan_handle.as_ref().is_some_and(JoinHandle::is_finished) {
            if let Some(h) = self.scan_handle.take() {
                if let Ok(scan) = h.join() {
                    self.now = scan.scanned_at;
                    self.scan = Some(Arc::new(scan));
                }
                self.screen = Screen::Results;
                self.sorted_at = Some(self.tick);
            }
        }
        if let Some(run) = &mut self.clean {
            if run.handle.as_ref().is_some_and(JoinHandle::is_finished) {
                if let Some(h) = run.handle.take() {
                    self.report = h.join().ok();
                    run.elapsed = Some(run.started.elapsed());
                }
            }
        }
        if self.screen == Screen::Cleaning {
            let gs = self.going_squares as f64;
            let freed = match &self.report {
                Some(r) => r.freed_bytes,
                None => self.clean.as_ref().map_or(0, |r| r.progress.snapshot().freed_bytes),
            };
            let finished = self.report.is_some();
            if let Some(run) = &mut self.clean {
                let target = if run.going_bytes == 0 { gs } else { (freed as f64 / run.going_bytes as f64 * gs).min(gs).round() };
                // Squares empty one after another, never faster than the real deletion.
                let step = ((target - run.shown) * 0.12).max(0.5);
                run.shown = (run.shown + step).min(target);
                if finished && run.shown >= target {
                    self.screen = Screen::Freed;
                }
            }
        }
    }

    pub fn items(&self) -> &[Item] {
        self.scan.as_ref().map_or(&[], |s| s.items.as_slice())
    }

    /// Indices of a category's items, biggest first (the scan's order).
    pub fn list(&self, cat: usize) -> Vec<usize> {
        let c = CATS[cat];
        self.items().iter().enumerate().filter(|(_, i)| i.category == c).map(|(k, _)| k).collect()
    }

    /// Will this item be cleaned with the current picks?
    pub fn going(&self, i: &Item) -> bool {
        let cat = CATS.iter().position(|c| *c == i.category).unwrap_or(0);
        i.safe
            && self.picked[cat]
            && if i.preselect { !self.dropped.contains(&i.id) } else { self.added.contains(&i.id) }
    }

    /// Taken out by the user (it would be picked otherwise).
    pub fn is_dropped(&self, i: &Item) -> bool {
        i.safe && i.preselect && self.dropped.contains(&i.id)
    }

    pub fn going_items(&self) -> Vec<usize> {
        self.items().iter().enumerate().filter(|(_, i)| self.going(i)).map(|(k, _)| k).collect()
    }

    pub fn going_bytes(&self) -> u64 {
        self.items().iter().filter(|i| self.going(i)).map(|i| i.size_bytes).sum()
    }

    pub fn cat_going(&self, cat: usize) -> usize {
        self.list(cat).iter().filter(|&&k| self.going(&self.items()[k])).count()
    }

    // ---------- actions ----------

    pub fn toggle_category(&mut self, cat: usize) {
        if self.cat_going(cat) > 0 {
            self.picked[cat] = false;
        } else {
            self.picked[cat] = true;
            if self.cat_going(cat) == 0 {
                // Nothing picked by default here (servers, or all used this week): pick every safe one.
                let ids: Vec<String> = self.list(cat).iter().map(|&k| &self.items()[k]).filter(|i| i.safe).map(|i| i.id.clone()).collect();
                for id in ids {
                    self.dropped.remove(&id);
                    self.added.insert(id);
                }
            }
        }
    }

    /// Keeps or takes a single folder.
    pub fn toggle_item(&mut self, k: usize) {
        let Some(item) = self.items().get(k).cloned() else { return };
        if !item.safe {
            self.message = Some(format!("This one stays: {}", item.kept_reason.clone().unwrap_or_default()));
            return;
        }
        let cat = CATS.iter().position(|c| *c == item.category).unwrap_or(0);
        if self.going(&item) {
            if item.preselect {
                self.dropped.insert(item.id.clone());
            } else {
                self.added.remove(&item.id);
            }
        } else {
            if !self.picked[cat] {
                // Picking one folder of an unpicked group picks only that folder.
                self.picked[cat] = true;
                let others: Vec<String> =
                    self.list(cat).iter().map(|&j| self.items()[j].id.clone()).filter(|id| *id != item.id).collect();
                for id in others {
                    self.dropped.insert(id.clone());
                    self.added.remove(&id);
                }
            }
            self.dropped.remove(&item.id);
            if !item.preselect {
                self.added.insert(item.id.clone());
            }
        }
    }

    pub fn pick_all(&mut self) {
        self.picked = [true; 4];
        self.dropped.clear();
    }

    pub fn open_list(&mut self, cat: usize) {
        self.focus = cat;
        self.open = Some(Open { cat, sel: 0, top: 0 });
    }

    /// Opens the list at an item and selects it.
    pub fn focus_item(&mut self, k: usize) {
        let Some(item) = self.items().get(k) else { return };
        let Some(cat) = CATS.iter().position(|c| *c == item.category) else { return };
        let list = self.list(cat);
        let sel = list.iter().position(|&j| j == k).unwrap_or(0);
        self.focus = cat;
        let mut o = Open { cat, sel, top: 0 };
        o.top = sel.saturating_sub(self.list_rows.saturating_sub(2));
        self.open = Some(o);
    }

    pub fn move_sel(&mut self, d: i64) {
        if let Some(c) = &mut self.check {
            c.top = (c.top as i64 + d).max(0) as usize;
            return;
        }
        let n = self.open.map_or(0, |o| self.items().iter().filter(|i| i.category == CATS[o.cat]).count());
        let vis = self.list_rows.max(1);
        match &mut self.open {
            Some(o) => {
                if n == 0 {
                    return;
                }
                o.sel = (o.sel as i64 + d).clamp(0, n as i64 - 1) as usize;
                if o.sel < o.top {
                    o.top = o.sel;
                } else if o.sel >= o.top + vis {
                    o.top = o.sel + 1 - vis;
                }
            }
            None => self.focus = (self.focus as i64 + d.signum()).clamp(0, 3) as usize,
        }
    }

    /// The item under the cursor in the open list.
    pub fn selected(&self) -> Option<usize> {
        let o = self.open?;
        self.list(o.cat).get(o.sel).copied()
    }

    pub fn start_clean(&mut self) {
        let Some(scan) = self.scan.clone() else { return };
        let going = self.going_items();
        if going.is_empty() {
            self.check = None;
            self.message = Some("Nothing is picked yet.".into());
            return;
        }
        let ids: Vec<String> = going.iter().map(|&k| scan.items[k].id.clone()).collect();
        let going_bytes = self.going_bytes();
        let progress = Arc::new(CleanProgress::new());
        let p = progress.clone();
        let handle = std::thread::spawn(move || {
            let opts = CleanOptions { dry_run: false, ids: Some(ids), categories: None, include_recent: false };
            crate::clean::clean(&scan, &opts, &p)
        });
        self.clean = Some(CleanRun { progress, handle: Some(handle), going, going_bytes, shown: 0.0, started: std::time::Instant::now(), elapsed: None });
        self.check = None;
        self.open = None;
        self.screen = Screen::Cleaning;
    }

    pub fn share(&mut self) {
        let Some(report) = &self.report else { return };
        let stats = crate::card::CardStats::from_report(report);
        let dir = self.card_dir.clone().unwrap_or_else(|| crate::card::default_dir(&self.opts.home));
        match crate::card::save(&stats, &dir) {
            Ok(p) => {
                // The box on the freed screen shows where it went.
                self.message = None;
                self.card_path = Some(p);
            }
            Err(e) => self.message = Some(format!("Could not save the card: {e}")),
        }
    }

    pub fn act(&mut self, a: Act) {
        self.message = None;
        match (self.screen, a) {
            (_, Act::Quit) => {
                if self.screen == Screen::Cleaning {
                    if let Some(r) = &self.clean {
                        r.progress.cancel();
                    }
                }
                self.quit = true;
            }
            (Screen::Scanning, Act::Back) => self.progress.cancel(),
            (Screen::Cleaning, Act::StopCleaning | Act::Back) => {
                if let Some(r) = &self.clean {
                    r.progress.cancel();
                }
                self.message = Some("Stopping after the folders that are being deleted right now.".into());
            }
            (Screen::Freed, Act::Share) => self.share(),
            (Screen::Freed, Act::Rescan) => self.begin_scan(),
            (Screen::Results, _) => self.results_act(a),
            _ => {}
        }
    }

    fn results_act(&mut self, a: Act) {
        if let Some(c) = self.check {
            match a {
                Act::CleanNow | Act::Open => self.start_clean(),
                Act::Back => {
                    if c.all {
                        self.check = Some(Check { all: false, top: 0 });
                    } else {
                        self.check = None;
                    }
                }
                Act::ShowAll => self.check = Some(Check { all: !c.all, top: 0 }),
                Act::Up => self.move_sel(-1),
                Act::Down => self.move_sel(1),
                Act::PageUp => self.move_sel(-10),
                Act::PageDown => self.move_sel(10),
                _ => {}
            }
            return;
        }
        match a {
            Act::Up => self.move_sel(-1),
            Act::Down => self.move_sel(1),
            Act::PageUp => self.move_sel(-(self.list_rows as i64)),
            Act::PageDown => self.move_sel(self.list_rows as i64),
            Act::Open => match self.open {
                None => self.open_list(self.focus),
                Some(_) => self.check = Some(Check { all: false, top: 0 }),
            },
            Act::Back => self.open = None,
            Act::Toggle => match self.selected() {
                Some(k) => self.toggle_item(k),
                None if self.open.is_none() => self.toggle_category(self.focus),
                None => {}
            },
            Act::PickAll => self.pick_all(),
            Act::LastLook => self.check = Some(Check { all: false, top: 0 }),
            Act::OpenFolder => {
                if let Some(k) = self.selected() {
                    let p = self.items()[k].path.clone();
                    if !p.as_os_str().is_empty() {
                        (self.opener)(&p);
                    }
                }
            }
            _ => {}
        }
    }

    pub fn key(&mut self, k: KeyEvent) {
        if k.kind == KeyEventKind::Release {
            return;
        }
        let ctrl = k.modifiers.contains(KeyModifiers::CONTROL);
        let a = match k.code {
            KeyCode::Char('c') if ctrl => Some(Act::Quit),
            KeyCode::Char('q') => Some(Act::Quit),
            KeyCode::Up | KeyCode::Char('k') => Some(Act::Up),
            KeyCode::Down | KeyCode::Char('j') => Some(Act::Down),
            KeyCode::PageUp => Some(Act::PageUp),
            KeyCode::PageDown => Some(Act::PageDown),
            KeyCode::Right | KeyCode::Char('l') if self.check.is_none() && self.open.is_none() => Some(Act::Open),
            KeyCode::Char('l') if self.check.is_some() => Some(Act::ShowAll),
            KeyCode::Enter => Some(Act::Open),
            KeyCode::Left | KeyCode::Esc | KeyCode::Backspace | KeyCode::Char('h') => {
                Some(if self.screen == Screen::Cleaning { Act::StopCleaning } else { Act::Back })
            }
            KeyCode::Char(' ') => Some(Act::Toggle),
            KeyCode::Char('a') => Some(Act::PickAll),
            KeyCode::Char('c') => Some(if self.screen == Screen::Results { Act::LastLook } else { Act::Quit }),
            KeyCode::Char('o') => Some(Act::OpenFolder),
            KeyCode::Char('s') => Some(Act::Share),
            KeyCode::Char('r') => Some(Act::Rescan),
            _ => None,
        };
        if let Some(a) = a {
            self.act(a);
        }
    }

    /// What is at a screen position in the last frame (last drawn wins).
    pub fn hit_at(&self, x: u16, y: u16) -> Option<Hit> {
        self.hits.iter().rev().find(|(r, _)| x >= r.x && x < r.x + r.width && y >= r.y && y < r.y + r.height).map(|(_, h)| *h)
    }

    pub fn mouse(&mut self, m: MouseEvent) {
        match m.kind {
            MouseEventKind::ScrollDown => self.act(Act::Down),
            MouseEventKind::ScrollUp => self.act(Act::Up),
            MouseEventKind::Down(MouseButton::Left) => {
                if let Some(h) = self.hit_at(m.column, m.row) {
                    self.click(h);
                }
            }
            _ => {}
        }
    }

    pub fn click(&mut self, h: Hit) {
        self.message = None;
        if self.screen != Screen::Results {
            if let Hit::Key(a) = h {
                self.act(a);
            }
            return;
        }
        if self.check.is_some() {
            if let Hit::Key(a) = h {
                self.act(a);
            }
            return;
        }
        match h {
            Hit::Key(a) => self.act(a),
            Hit::Square(i) => {
                if let Some(Some(k)) = self.square_owner.get(i).copied() {
                    self.focus_item(k);
                }
            }
            Hit::Category(c) => {
                if self.open.is_some_and(|o| o.cat == c) {
                    self.open = None;
                } else {
                    self.open_list(c);
                }
            }
            Hit::CategoryCheck(c) => {
                self.focus = c;
                self.toggle_category(c);
            }
            Hit::Row(r) => {
                if let Some(o) = &mut self.open {
                    o.sel = r;
                }
            }
            Hit::RowCheck(r) => {
                if let Some(o) = &mut self.open {
                    o.sel = r;
                }
                if let Some(k) = self.selected() {
                    self.toggle_item(k);
                }
            }
        }
    }
}

/// Opens a folder in Explorer, Finder or the Linux file manager.
pub fn open_in_file_manager(p: &Path) {
    let program = if cfg!(windows) {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let _ = std::process::Command::new(program)
        .arg(p)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn();
}
