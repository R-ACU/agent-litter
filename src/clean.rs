//! Cleaning: deletes only items the scan produced, re-checks each one with
//! [`crate::guard::verdict`] right before acting, and stops servers by PID.

use crate::copies;
use crate::guard::{self, GuardEnv};
use crate::model::*;
use crate::procs::ProcSnapshot;
use crate::servers;
use crate::SCHEMA_VERSION;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

/// What to clean.
#[derive(Clone, Debug)]
pub struct CleanOptions {
    /// Only report what would happen. On by default.
    pub dry_run: bool,
    /// Exactly these item ids. `None` means every safe item in `categories`.
    pub ids: Option<Vec<String>>,
    /// Categories to act on. `None` means copies, packages and builds when
    /// no ids are given (servers only when asked for), and any category for ids.
    pub categories: Option<Vec<Category>>,
    /// Without ids: also take safe items used in the last 7 days (not picked by default).
    pub include_recent: bool,
}

impl Default for CleanOptions {
    fn default() -> CleanOptions {
        CleanOptions { dry_run: true, ids: None, categories: None, include_recent: false }
    }
}

/// Live progress of a clean, for a front end to poll.
#[derive(Debug, Default)]
pub struct CleanProgress {
    total: AtomicU64,
    done: AtomicU64,
    freed: AtomicU64,
    current: Mutex<String>,
    cancel: AtomicBool,
    finished: Mutex<Vec<(String, Outcome)>>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct CleanSnapshot {
    pub total_items: u64,
    pub done_items: u64,
    pub freed_bytes: u64,
    /// Display path of the item being worked on.
    pub current: String,
}

impl CleanProgress {
    pub fn new() -> CleanProgress {
        CleanProgress::default()
    }

    pub fn snapshot(&self) -> CleanSnapshot {
        CleanSnapshot {
            total_items: self.total.load(Ordering::Relaxed),
            done_items: self.done.load(Ordering::Relaxed),
            freed_bytes: self.freed.load(Ordering::Relaxed),
            current: self.current.lock().map(|c| c.clone()).unwrap_or_default(),
        }
    }

    /// Stops after the folders being deleted right now; the rest is skipped.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    /// Items that are done, in order, with what happened to them.
    pub fn finished(&self) -> Vec<(String, Outcome)> {
        self.finished.lock().map(|f| f.clone()).unwrap_or_default()
    }

    /// Records progress by hand, for previews of the cleaning screen.
    #[doc(hidden)]
    pub fn set_preview(&self, freed: u64, current: &str, finished: Vec<(String, Outcome)>) {
        self.freed.store(freed, Ordering::Relaxed);
        if let Ok(mut c) = self.current.lock() {
            *c = current.to_string();
        }
        if let Ok(mut f) = self.finished.lock() {
            *f = finished;
        }
    }

    fn start(&self, item: &Item) {
        if let Ok(mut c) = self.current.lock() {
            c.clone_from(&item.display_path);
        }
    }
}

fn result(item: &Item, outcome: Outcome, freed: u64, message: Option<String>) -> CleanResult {
    CleanResult {
        id: item.id.clone(),
        category: Some(item.category),
        kind: Some(item.kind),
        path: Some(item.path.clone()),
        display_path: Some(item.display_path.clone()),
        size_bytes: item.size_bytes,
        outcome,
        freed_bytes: freed,
        message,
    }
}

fn unknown(id: &str) -> CleanResult {
    CleanResult {
        id: id.to_string(),
        category: None,
        kind: None,
        path: None,
        display_path: None,
        size_bytes: 0,
        outcome: Outcome::Skipped,
        freed_bytes: 0,
        message: Some("Not part of this scan. Scan again and pick it from the new list.".into()),
    }
}

/// Cleans the chosen items of `scan`. Only ids this scan produced are
/// accepted; every path is re-checked right before it is deleted.
pub fn clean(scan: &ScanResult, opts: &CleanOptions, progress: &CleanProgress) -> CleanReport {
    let default_cats = [Category::Copies, Category::Packages, Category::Builds];
    let cats: Vec<Category> = match (&opts.categories, &opts.ids) {
        (Some(c), _) => c.clone(),
        (None, Some(_)) => Category::ALL.to_vec(),
        (None, None) => default_cats.to_vec(),
    };
    let mut results: Vec<CleanResult> = Vec::new();
    let mut chosen: Vec<&Item> = Vec::new();
    match &opts.ids {
        Some(ids) => {
            let mut seen = HashSet::new();
            for id in ids {
                if !seen.insert(id.as_str()) {
                    continue;
                }
                match (scan.item(id), scan.issued.get(id)) {
                    (Some(item), Some(_)) if cats.contains(&item.category) => chosen.push(item),
                    (Some(item), Some(_)) => {
                        results.push(result(item, Outcome::Skipped, 0, Some("Not in the categories you picked.".into())))
                    }
                    _ => results.push(unknown(id)),
                }
            }
        }
        None => chosen.extend(
            scan.items
                .iter()
                .filter(|i| i.safe && cats.contains(&i.category))
                .filter(|i| i.preselect || opts.include_recent || i.category == Category::Running),
        ),
    }
    let (ready, kept): (Vec<&Item>, Vec<&Item>) = chosen.into_iter().partition(|i| i.safe);
    for i in kept {
        results.push(result(i, Outcome::Skipped, 0, i.kept_reason.clone().or(Some("It is kept.".into()))));
    }
    progress.total.store(ready.len() as u64, Ordering::Relaxed);

    let env = GuardEnv::capture(&scan.home);
    let done = |r: CleanResult| {
        progress.done.fetch_add(1, Ordering::Relaxed);
        progress.freed.fetch_add(r.freed_bytes, Ordering::Relaxed);
        if let Ok(mut f) = progress.finished.lock() {
            f.push((r.id.clone(), r.outcome));
        }
        r
    };

    // Servers first, so their projects' files are free; then copies one by
    // one (git keeps one record per repo); then everything else in parallel.
    for i in ready.iter().filter(|i| i.category == Category::Running) {
        progress.start(i);
        results.push(done(stop_item(scan, i, opts.dry_run, progress)));
    }
    for i in ready.iter().filter(|i| i.category == Category::Copies) {
        progress.start(i);
        results.push(done(clean_path(scan, i, &env, opts.dry_run, progress)));
    }
    let rest: Vec<&&Item> = ready.iter().filter(|i| !matches!(i.category, Category::Running | Category::Copies)).collect();
    let mut par: Vec<CleanResult> = rest
        .par_iter()
        .map(|i| {
            progress.start(i);
            done(clean_path(scan, i, &env, opts.dry_run, progress))
        })
        .collect();
    results.append(&mut par);

    let mut report = CleanReport {
        schema: SCHEMA_VERSION,
        dry_run: opts.dry_run,
        results,
        freed_bytes: 0,
        planned_bytes: 0,
        deleted: 0,
        stopped: 0,
        skipped: 0,
        failed: 0,
    };
    for r in &report.results {
        match r.outcome {
            Outcome::Deleted => report.deleted += 1,
            Outcome::Stopped => report.stopped += 1,
            Outcome::Skipped => report.skipped += 1,
            Outcome::Failed => report.failed += 1,
            Outcome::WouldDelete | Outcome::WouldStop => {}
        }
        if matches!(r.outcome, Outcome::WouldDelete | Outcome::Deleted | Outcome::Failed) {
            report.planned_bytes += r.size_bytes;
        }
        report.freed_bytes += r.freed_bytes;
    }
    report
}

fn clean_path(scan: &ScanResult, item: &Item, env: &GuardEnv, dry: bool, progress: &CleanProgress) -> CleanResult {
    if progress.cancelled() {
        return result(item, Outcome::Skipped, 0, Some("Stopped before this one.".into()));
    }
    let Some(Issued::Path { path, kind, excludes }) = scan.issued.get(&item.id) else {
        return unknown(&item.id);
    };
    let v = guard::verdict(path, *kind, env);
    if !v.allowed {
        return result(item, Outcome::Skipped, 0, v.reason);
    }
    if dry {
        return result(item, Outcome::WouldDelete, 0, None);
    }
    let freed = AtomicU64::new(0);
    // Folders that stay inside (a fresh release build) must still be inside this item.
    if excludes.iter().any(|x| !crate::paths::same_or_inside(x, path) || crate::paths::same_path(x, path)) {
        return result(item, Outcome::Skipped, 0, Some("Its parts changed since the scan.".into()));
    }
    let delete = |p: &Path| -> Result<(), String> {
        remove_tree(p, excludes, &freed, &progress.cancel);
        let left = if excludes.is_empty() {
            fs::symlink_metadata(p).is_ok()
        } else {
            only_kept_left(p, excludes).is_err()
        };
        if left {
            Err(if progress.cancelled() {
                "Stopped halfway. What is left can be cleaned next time.".into()
            } else {
                "Some files could not be removed. A program may still be using them.".into()
            })
        } else {
            Ok(())
        }
    };
    let outcome = match (*kind, &v.copy) {
        (Kind::AgentCopy, Some(info)) => copies::remove(path, info, &delete),
        (Kind::AgentCopy, None) => Err("Could not check it with git.".into()),
        _ => delete(path),
    };
    match outcome {
        Ok(()) => result(item, Outcome::Deleted, item.size_bytes, None),
        Err(e) => result(item, Outcome::Failed, freed.load(Ordering::Relaxed).min(item.size_bytes), Some(e)),
    }
}

/// Stops the server behind a scan item after checking it is still the same
/// process, still listening on that port, and still a preview server.
fn stop_item(scan: &ScanResult, item: &Item, dry: bool, progress: &CleanProgress) -> CleanResult {
    if progress.cancelled() {
        return result(item, Outcome::Skipped, 0, Some("Stopped before this one.".into()));
    }
    let Some(Issued::Server { pid, start, port }) = scan.issued.get(&item.id) else {
        return unknown(&item.id);
    };
    let snap = ProcSnapshot::capture();
    let Some(p) = snap.procs.get(pid).filter(|p| p.start_time == *start) else {
        return result(item, Outcome::Skipped, 0, Some("It already stopped.".into()));
    };
    if !servers::listeners().iter().any(|l| l.pid == *pid && l.port == *port) {
        return result(item, Outcome::Skipped, 0, Some(format!("It no longer listens on port {port}.")));
    }
    match servers::judge(p, &snap, &scan.home) {
        Some(j) if j.safe => {}
        Some(j) => return result(item, Outcome::Skipped, 0, j.kept_reason),
        None => return result(item, Outcome::Skipped, 0, Some("It no longer looks like a preview server.".into())),
    }
    if dry {
        return result(item, Outcome::WouldStop, 0, None);
    }
    match servers::stop_process(*pid, *start) {
        Ok(()) => result(item, Outcome::Stopped, 0, None),
        Err(e) => result(item, Outcome::Failed, 0, Some(e)),
    }
}

/// Stops the preview server on `port` from `scan`. Kept servers are refused.
pub fn stop_port(scan: &ScanResult, port: u16, dry_run: bool) -> CleanResult {
    let mut on_port: Vec<&Item> =
        scan.items.iter().filter(|i| i.server.as_ref().is_some_and(|s| s.port == port)).collect();
    on_port.sort_by_key(|i| !i.safe);
    let Some(item) = on_port.first() else {
        return CleanResult {
            message: Some(format!("No preview server agent-litter knows is listening on port {port}.")),
            ..unknown(&format!("port:{port}"))
        };
    };
    if !item.safe {
        return result(item, Outcome::Skipped, 0, item.kept_reason.clone());
    }
    stop_item(scan, item, dry_run, &CleanProgress::new())
}

/// Deletes a real folder tree. Links and junctions inside are removed as
/// links, never followed. Read-only files are made writable first.
pub(crate) fn remove_tree(dir: &Path, keep: &[std::path::PathBuf], freed: &AtomicU64, cancel: &AtomicBool) {
    if cancel.load(Ordering::Relaxed) {
        return;
    }
    if keep.iter().any(|k| k == dir) {
        return;
    }
    let Ok(rd) = fs::read_dir(dir) else { return };
    let mut subdirs = Vec::new();
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        let p = e.path();
        if ft.is_symlink() {
            if fs::remove_file(&p).is_err() {
                let _ = fs::remove_dir(&p);
            }
        } else if ft.is_dir() {
            subdirs.push(p);
        } else {
            let size = e.metadata().map_or(0, |m| m.len());
            if retry(&p, |q| fs::remove_file(q)) {
                freed.fetch_add(size, Ordering::Relaxed);
            }
        }
    }
    subdirs.par_iter().for_each(|d| remove_tree(d, keep, freed, cancel));
    if keep.iter().any(|k| crate::paths::same_or_inside(k, dir)) {
        return; // something it holds stays
    }
    retry(dir, |q| fs::remove_dir(q));
}

/// Ok if nothing is left in `root` but the kept folders and the folders on the way to them.
fn only_kept_left(root: &Path, keep: &[std::path::PathBuf]) -> Result<(), ()> {
    let Ok(rd) = fs::read_dir(root) else { return Ok(()) };
    for e in rd.flatten() {
        let p = e.path();
        if keep.iter().any(|k| k == &p) {
            continue;
        }
        if keep.iter().any(|k| crate::paths::same_or_inside(k, &p)) {
            only_kept_left(&p, keep)?;
            continue;
        }
        return Err(());
    }
    Ok(())
}

fn retry(p: &Path, op: impl Fn(&Path) -> std::io::Result<()>) -> bool {
    match op(p) {
        Ok(()) => true,
        Err(e) if e.kind() == ErrorKind::NotFound => true,
        Err(e) if e.kind() == ErrorKind::PermissionDenied => make_writable(p) && op(p).is_ok(),
        Err(_) => false,
    }
}

/// Windows: clears the read-only flag of a file or folder (never a link).
/// Unix: gives the owner write access to the folder that holds `p`.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn make_writable(p: &Path) -> bool {
    let Ok(md) = fs::symlink_metadata(p) else { return false };
    if md.file_type().is_symlink() || !md.permissions().readonly() {
        return false;
    }
    let mut perm = md.permissions();
    perm.set_readonly(false);
    fs::set_permissions(p, perm).is_ok()
}

#[cfg(unix)]
fn make_writable(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    let Some(parent) = p.parent() else { return false };
    let Ok(md) = fs::symlink_metadata(parent) else { return false };
    if md.file_type().is_symlink() {
        return false;
    }
    let mode = md.permissions().mode();
    if mode & 0o200 != 0 {
        return false;
    }
    fs::set_permissions(parent, fs::Permissions::from_mode(mode | 0o700)).is_ok()
}

#[cfg(not(any(unix, windows)))]
fn make_writable(_: &Path) -> bool {
    false
}
