//! Everything the screen says in words, and how paths are cut to fit.
//! The audience is a vibe coder: whole sentences, no bare commands.

use super::canvas::{clip, width, Rgb, ORANGE, PINK, T1, T2, T3, TEAL, VIOLET};
use crate::model::{Category, Item, Kind};
use std::path::MAIN_SEPARATOR;

pub const CATS: [Category; 4] = [Category::Copies, Category::Packages, Category::Builds, Category::Running];

pub fn cat_color(c: Category) -> Rgb {
    match c {
        Category::Copies => VIOLET,
        Category::Packages => ORANGE,
        Category::Builds => TEAL,
        Category::Running => PINK,
    }
}

pub fn cat_short(c: Category) -> &'static str {
    match c {
        Category::Copies => "Agent copies",
        Category::Packages => "Packages",
        Category::Builds => "Build files",
        Category::Running => "Running",
    }
}

pub fn cat_title(c: Category) -> &'static str {
    match c {
        Category::Copies => "Agent copies",
        Category::Packages => "Downloaded packages",
        Category::Builds => "Build files",
        Category::Running => "Still running",
    }
}

/// Two lines that explain a category.
pub fn cat_lines(c: Category) -> (&'static str, &'static str) {
    match c {
        Category::Copies => (
            "Copies of your projects that Claude Code, Codex and Cursor made so they could work on several things at once.",
            "Deleting a copy never touches your real project.",
        ),
        Category::Packages => (
            "Code your projects downloaded from the internet: the node_modules and .venv folders.",
            "Nothing is lost. It all comes back when you run npm install (or pip install) in that project.",
        ),
        Category::Builds => (
            "Files your projects make by themselves when you build or run them: .next, dist and Rust's target.",
            "Nothing is lost. They come back the next time you build.",
        ),
        Category::Running => (
            "Preview servers your agents started and never stopped. They keep running in the background.",
            "Stopping one is safe for your files. Start it again any time with npm run dev.",
        ),
    }
}

/// The small note under a legend entry.
pub fn cat_note(c: Category) -> &'static str {
    match c {
        Category::Copies => "spare copies",
        Category::Packages => "back on install",
        Category::Builds => "back on build",
        Category::Running => "preview servers",
    }
}

/// Words for "N things" of a category.
pub fn cat_count(c: Category, n: usize) -> String {
    let (one, many) = match c {
        Category::Copies => ("copy", "copies"),
        Category::Packages | Category::Builds => ("folder", "folders"),
        Category::Running => ("server", "servers"),
    };
    plural(n, one, many)
}

pub fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{} {many}", thousands(n as u64)) }
}

pub fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `4.2 GB`, `310 MB`: one decimal for GB.
pub fn size(b: u64) -> String {
    let gb = b as f64 / 1_073_741_824.0;
    if gb >= 0.95 {
        format!("{gb:.1} GB")
    } else if b >= 1_048_576 {
        format!("{} MB", (b as f64 / 1_048_576.0).round())
    } else if b >= 1024 {
        format!("{} KB", (b as f64 / 1024.0).round())
    } else {
        format!("{b} B")
    }
}

/// The install command an item comes back with, short enough for a sentence.
fn install_word(i: &Item) -> String {
    let cmd = i.restore_command.clone().unwrap_or_else(|| "npm install".into());
    if cmd.starts_with("python -m venv") { "pip install".into() } else { cmd }
}

fn project_name(i: &Item) -> String {
    i.project.as_ref().map_or_else(|| "the project".into(), |p| p.name.clone())
}

/// What one row says about an item, given whether it is picked. Returns
/// sentences from longest to shortest (the widest that fits is shown), a
/// color and bold.
pub fn row_sentence(i: &Item, going: bool, dropped: bool) -> (Vec<String>, Rgb, bool) {
    let (long, short, c, b) = row_sentence_pair(i, going, dropped);
    if matches!(i.kind, Kind::NodeModules | Kind::PythonVenv) && i.safe && !dropped && (going || !i.recent) {
        let w = install_word(i);
        return (vec![long, format!("Safe. Comes back with {w}."), short, "Safe. Comes back.".into()], c, b);
    }
    if i.kind == Kind::AgentCopy && i.safe && !dropped && (going || !i.recent) {
        let p = project_name(i);
        let v = vec![
            long,
            format!("Copy of {p}. All of it is already in {p}."),
            format!("Copy. All of it is already in {p}."),
            short,
            "Copy. Nothing new.".into(),
        ];
        return (v, c, b);
    }
    if !i.safe {
        return (vec![long, short], c, b);
    }
    let tiny = if dropped {
        "You keep it.".into()
    } else if !going && i.recent {
        "Used this week".into()
    } else if i.kind == Kind::DevServer {
        "Safe to stop.".into()
    } else {
        "Safe. Comes back.".into()
    };
    (vec![long, short, tiny], c, b)
}

fn row_sentence_pair(i: &Item, going: bool, dropped: bool) -> (String, String, Rgb, bool) {
    if !i.safe {
        let r = i.kept_reason.clone().unwrap_or_else(|| "agent-litter leaves it alone.".into());
        return (format!("Kept. {}", r.trim()), kept_short(&r), T3, false);
    }
    if dropped {
        return ("Stays. You keep it.".into(), "Stays. You keep it.".into(), T1, false);
    }
    if !going && i.recent {
        return ("You used this this week. Not picked.".into(), "Used this week. Not picked.".into(), T2, false);
    }
    let c = if going { T2 } else { T3 };
    let (long, short) = match i.kind {
        Kind::NodeModules | Kind::PythonVenv => {
            let w = install_word(i);
            (format!("Safe. Comes back when you run {w}."), format!("Safe. {w} brings it back."))
        }
        Kind::PyCache => ("Safe. Python makes it again by itself.".into(), "Safe. Python makes it again.".into()),
        Kind::CargoRelease => ("Safe. Comes back with cargo build --release.".into(), "Safe. Comes back when you build.".into()),
        Kind::JsDist | Kind::JsBuild => {
            let w = i.restore_command.clone().unwrap_or_else(|| "npm run build".into());
            (format!("Safe. Comes back when you run {w}."), "Safe. Comes back when you build.".into())
        }
        Kind::AgentCopy => {
            let p = project_name(i);
            (format!("Copy of {p}. Everything in it is already in {p}."), format!("Copy. All of it is in {p}."))
        }
        Kind::DevServer => {
            let w = i.restore_command.clone().unwrap_or_else(|| "npm run dev".into());
            (format!("Safe to stop. Start it again with {w}."), "Safe to stop.".into())
        }
        _ => ("Safe. Comes back the next time you build.".into(), "Safe. Comes back when you build.".into()),
    };
    (long, short, c, false)
}

/// A short version of a kept reason that fits a list column.
pub fn kept_short(reason: &str) -> String {
    let r = reason.to_lowercase();
    let s = if r.contains("may still run from here") {
        "Kept. A program may run from here."
    } else if r.contains("itself runs from here") {
        "Kept. agent-litter runs from here."
    } else if r.contains("running program") {
        "Kept. A running program uses it."
    } else if r.contains("started agent-litter from inside") {
        "Kept. You are working in it."
    } else if r.contains("preview server") {
        "Kept. Its preview server is running."
    } else if r.contains("saved in git") {
        "Kept. It is saved in git."
    } else if r.contains("locked") {
        "Kept. Its agent locked it."
    } else if r.contains("could not") || r.contains("can't check") || r.contains("damaged") || r.contains("is gone") {
        "Kept. git could not check it."
    } else if r.contains("only here") {
        return format!("Kept. {}", reason.trim());
    } else {
        return format!("Kept. {}", reason.split(". ").next().unwrap_or(reason).trim_end_matches('.'));
    };
    s.to_string()
}

/// The longest sentence that fits, else the shortest one cut to fit.
pub fn fit_sentence(options: &[String], w: usize) -> String {
    options
        .iter()
        .find(|s| width(s) <= w)
        .cloned()
        .unwrap_or_else(|| clip(options.last().map_or("", String::as_str), w))
}

/// Two sentences about the focused item for the line under the list.
pub fn detail_sentence(i: &Item) -> String {
    if !i.safe {
        return format!(
            "{} agent-litter never offers it. {}",
            i.kept_reason.clone().unwrap_or_default(),
            if i.kind == Kind::AgentCopy { "Open it and save or throw away the work yourself." } else { "" }
        )
        .trim()
        .to_string();
    }
    if i.recent && i.kind != Kind::DevServer {
        return format!("{} You used it this week, so it is not picked. {}", i.what, i.comes_back);
    }
    format!("{} {}", i.what, i.comes_back)
}

/// What part a path segment plays.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// Context (grey).
    Dim,
    /// The project's name (white, bold).
    Proj,
    /// The part that gets deleted (category color).
    Go,
    /// Deleted and also the project's name (category color, bold).
    GoProj,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seg {
    pub text: String,
    pub role: Role,
    /// Before the project (home and folders above it), may be folded first.
    pub outer: bool,
}

/// Path string as shown: full on Windows, `~/...` elsewhere.
pub fn shown_path(i: &Item) -> String {
    if cfg!(windows) {
        crate::paths::plain(&i.path).display().to_string()
    } else {
        i.display_path.clone()
    }
}

fn shown_project(i: &Item, home: &std::path::Path) -> Option<String> {
    let p = i.project.as_ref()?;
    Some(if cfg!(windows) { crate::paths::plain(&p.path).display().to_string() } else { crate::paths::display_path(&p.path, home) })
}

/// Splits an item's path into colored segments.
pub fn segments(i: &Item, home: &std::path::Path) -> Vec<Seg> {
    let full = shown_path(i);
    let parts: Vec<&str> = full.split(MAIN_SEPARATOR).collect();
    let mut segs: Vec<Seg> = parts.iter().map(|p| Seg { text: (*p).to_string(), role: Role::Dim, outer: true }).collect();
    let n = segs.len();
    if n == 0 {
        return segs;
    }
    let fold = |s: &str| if cfg!(any(windows, target_os = "macos")) { s.to_lowercase() } else { s.to_string() };
    let proj_name = i.project.as_ref().map(|p| p.name.clone()).unwrap_or_default();
    let proj_parts: Vec<String> = shown_project(i, home)
        .map(|p| p.split(MAIN_SEPARATOR).map(fold).collect())
        .unwrap_or_default();
    let lower: Vec<String> = parts.iter().map(|p| fold(p)).collect();
    let prefix = !proj_parts.is_empty() && proj_parts.len() < n && lower[..proj_parts.len()] == proj_parts[..];
    if prefix {
        let pi = proj_parts.len() - 1;
        segs[pi].role = Role::Proj;
        for s in segs.iter_mut().skip(pi) {
            s.outer = false;
        }
        segs[n - 1].role = Role::Go;
    } else if i.kind == Kind::AgentCopy {
        // A copy made outside the project: everything after `worktrees` goes.
        let k = lower.iter().rposition(|p| p == "worktrees" || p == "workspaces").map_or(n - 1, |k| k + 1);
        for (j, s) in segs.iter_mut().enumerate() {
            if j >= k {
                s.outer = false;
                s.role = if !proj_name.is_empty() && fold(&s.text) == fold(&proj_name) { Role::GoProj } else { Role::Go };
            } else if j >= k.saturating_sub(2) && j > 0 {
                s.outer = false;
            }
        }
    } else {
        segs[n - 1].role = Role::Go;
        segs[n - 1].outer = false;
        if n >= 2 {
            segs[n - 2].role = Role::Proj;
            segs[n - 2].outer = false;
        }
    }
    segs
}

fn seg_len(s: &[Seg]) -> usize {
    s.iter().map(|x| width(&x.text)).sum::<usize>() + s.len().saturating_sub(1)
}

fn ell(outer: bool) -> Seg {
    Seg { text: "…".into(), role: Role::Dim, outer }
}

/// Shortens a path to `w` cells: first the folders between the drive/home
/// and the project fold into `…`, then the start itself, then grey folders
/// inside the project; the project name and the part that goes always stay.
pub fn fit(segs: &[Seg], w: usize) -> Vec<Seg> {
    if seg_len(segs) <= w {
        return segs.to_vec();
    }
    let outer = segs.iter().take_while(|s| s.outer).count();
    let mut a: Vec<Seg> = segs.to_vec();
    if outer > 1 {
        a = std::iter::once(segs[0].clone()).chain(std::iter::once(ell(true))).chain(segs[outer..].iter().cloned()).collect();
        if seg_len(&a) <= w {
            return a;
        }
    }
    let k = a.iter().take_while(|s| s.outer).count();
    a = std::iter::once(ell(true)).chain(a[k..].iter().cloned()).collect();
    if seg_len(&a) <= w {
        return a;
    }
    let mut b: Vec<Seg> = vec![a[0].clone()];
    for s in &a[1..] {
        if s.role == Role::Dim {
            if b.last().is_some_and(|l| l.text == "…") {
                continue;
            }
            b.push(ell(false));
        } else {
            b.push(s.clone());
        }
    }
    if seg_len(&b) <= w {
        return b;
    }
    // Only the project and the part that goes.
    let keep: Vec<Seg> = b.iter().filter(|s| s.role != Role::Dim).cloned().collect();
    if keep.len() >= 2 {
        if seg_len(&keep) <= w {
            return keep;
        }
        let last_w = width(&keep[keep.len() - 1].text) + keep.len() - 1;
        let rest: usize = keep[..keep.len() - 1].iter().map(|s| width(&s.text)).sum();
        if last_w + 4 <= w {
            let room = w - last_w;
            let per = (room / (keep.len() - 1)).max(2);
            let _ = rest;
            return keep
                .iter()
                .enumerate()
                .map(|(j, s)| if j + 1 < keep.len() { Seg { text: clip(&s.text, per), ..s.clone() } } else { s.clone() })
                .collect();
        }
    }
    // Last resort: the end of the path, cut.
    let last = b.last().cloned().unwrap_or_else(|| ell(false));
    vec![ell(false), Seg { text: clip(&last.text, w.saturating_sub(2)), ..last }]
}

/// Colors for a segment; `muted` greys a folder that stays.
pub fn seg_color(role: Role, kind_color: Rgb, muted: bool) -> (Rgb, bool) {
    match (role, muted) {
        (Role::Dim, _) => (T3, false),
        (Role::Proj, false) => (T1, true),
        (Role::Proj, true) | (Role::Go, true) | (Role::GoProj, true) => (T2, false),
        (Role::Go, false) => (kind_color, false),
        (Role::GoProj, false) => (kind_color, true),
    }
}

/// "3 weeks ago" etc.
pub fn ago(t: Option<i64>, now: i64) -> String {
    t.map_or_else(|| "unknown".into(), |t| crate::fmt::ago(t, now))
}

/// "2 days" for how long a server has run.
pub fn running_for(t: Option<i64>, now: i64) -> String {
    let Some(t) = t else { return "unknown".into() };
    let a = crate::fmt::ago(t, now);
    a.trim_end_matches(" ago").replace("just now", "a minute").replace("yesterday", "1 day")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn s(t: &str, role: Role, outer: bool) -> Seg {
        Seg { text: t.into(), role, outer }
    }

    #[test]
    fn fitting_keeps_project_and_target() {
        let segs = vec![
            s("C:", Role::Dim, true),
            s("Users", Role::Dim, true),
            s("kim", Role::Dim, true),
            s("projects", Role::Dim, true),
            s("habit-buddy", Role::Proj, false),
            s("apps", Role::Dim, false),
            s("web", Role::Dim, false),
            s("node_modules", Role::Go, false),
        ];
        let text = |v: &[Seg]| v.iter().map(|x| x.text.clone()).collect::<Vec<_>>().join("\\");
        assert_eq!(text(&fit(&segs, 200)), "C:\\Users\\kim\\projects\\habit-buddy\\apps\\web\\node_modules");
        assert_eq!(text(&fit(&segs, 40)), "C:\\…\\habit-buddy\\apps\\web\\node_modules");
        assert_eq!(text(&fit(&segs, 35)), "…\\habit-buddy\\apps\\web\\node_modules");
        assert_eq!(text(&fit(&segs, 30)), "…\\habit-buddy\\…\\node_modules");
        assert!(seg_len(&fit(&segs, 12)) <= 12);
    }

    #[test]
    fn sentences_fit() {
        let v = vec!["Safe. Comes back when you run npm install.".to_string(), "Safe. npm install brings it back.".to_string()];
        assert_eq!(fit_sentence(&v, 50), "Safe. Comes back when you run npm install.");
        assert_eq!(fit_sentence(&v, 35), "Safe. npm install brings it back.");
        assert_eq!(width(&fit_sentence(&v, 5)), 5);
        assert_eq!(size(4_509_715_660), "4.2 GB");
        assert_eq!(size(310 * 1_048_576), "310 MB");
    }
}
