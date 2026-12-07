//! The parallel, read-only scan. Never follows links, never descends into
//! a folder it already recognized (it measures it instead), and skips system
//! areas and tool caches.

use crate::copies;
use crate::detect;
use crate::guard::{self, GuardEnv};
use crate::model::*;
use crate::paths::{body_parts, display_path, key_parts, name_of, plain, real_home, same_or_inside, same_path};
use crate::procs::ProcSnapshot;
use crate::servers;
use crate::SCHEMA_VERSION;
use rayon::prelude::*;
use serde::Serialize;
use std::collections::HashMap;
#[cfg(unix)]
use std::collections::HashSet;
use std::fs::{self, FileType, Metadata};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// What to scan.
#[derive(Clone, Debug)]
pub struct ScanOptions {
    /// Folders to walk. Empty means the home folder.
    pub roots: Vec<PathBuf>,
    /// Home folder: agent locations live here and display paths start with `~`.
    pub home: PathBuf,
    /// Also walk the agents' own copy folders in `home` (`~/.codex/worktrees`, …).
    pub agent_locations: bool,
    /// Walk folders for copies, packages and build output.
    pub files: bool,
    /// Look for running preview servers.
    pub servers: bool,
    /// Worker threads; `None` picks a default.
    pub threads: Option<usize>,
}

impl ScanOptions {
    /// Home folder of the current user, everything on.
    pub fn for_home() -> ScanOptions {
        let home = real_home().unwrap_or_else(|| PathBuf::from("."));
        ScanOptions { roots: Vec::new(), home, agent_locations: true, files: true, servers: true, threads: None }
    }
}

/// Live progress, shared with a front end that polls [`Progress::snapshot`].
#[derive(Debug, Default)]
pub struct Progress {
    folders: AtomicU64,
    items: AtomicU64,
    bytes: AtomicU64,
    /// Bytes found so far per category: copies, packages, builds.
    cat_bytes: [AtomicU64; 3],
    phase: AtomicU8,
    current: Mutex<String>,
    cancel: AtomicBool,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Starting,
    Walking,
    Checking,
    Done,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct ProgressSnapshot {
    pub phase: Phase,
    pub folders_checked: u64,
    pub items_found: u64,
    pub bytes_found: u64,
    /// Bytes found so far per category: `[copies, packages, builds]`.
    pub category_bytes: [u64; 3],
    /// A recent folder, for a scrolling "now looking at" line.
    pub current: String,
}

impl Progress {
    pub fn new() -> Progress {
        Progress::default()
    }

    pub fn snapshot(&self) -> ProgressSnapshot {
        ProgressSnapshot {
            phase: match self.phase.load(Ordering::Relaxed) {
                0 => Phase::Starting,
                1 => Phase::Walking,
                2 => Phase::Checking,
                _ => Phase::Done,
            },
            folders_checked: self.folders.load(Ordering::Relaxed),
            items_found: self.items.load(Ordering::Relaxed),
            bytes_found: self.bytes.load(Ordering::Relaxed),
            category_bytes: [0, 1, 2].map(|i| self.cat_bytes[i].load(Ordering::Relaxed)),
            current: self.current.lock().map(|c| c.clone()).unwrap_or_default(),
        }
    }

    /// Sets the counters by hand, for previews of the scanning screen.
    #[doc(hidden)]
    pub fn set_preview(&self, folders: u64, category_bytes: [u64; 3], current: &str) {
        self.folders.store(folders, Ordering::Relaxed);
        self.bytes.store(category_bytes.iter().sum(), Ordering::Relaxed);
        for (a, b) in self.cat_bytes.iter().zip(category_bytes) {
            a.store(b, Ordering::Relaxed);
        }
        if let Ok(mut c) = self.current.lock() {
            *c = current.to_string();
        }
    }

    /// Asks a running scan to stop soon. The result is marked `cancelled`.
    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Relaxed);
    }

    fn cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// Byte, file and newest-change counters of one measured thing.
#[derive(Debug, Default)]
struct Acc {
    bytes: AtomicU64,
    files: AtomicU64,
    newest: AtomicI64,
}

impl Acc {
    fn newer(&self, t: i64) {
        self.newest.fetch_max(t, Ordering::Relaxed);
    }
    fn add(&self, bytes: u64) {
        self.bytes.fetch_add(bytes, Ordering::Relaxed);
        self.files.fetch_add(1, Ordering::Relaxed);
    }
    fn newest(&self) -> Option<i64> {
        let n = self.newest.load(Ordering::Relaxed);
        (n > 0).then_some(n)
    }
}

type Chain = Arc<Vec<Arc<Acc>>>;

#[derive(Clone, Copy, Debug)]
enum Mode {
    Normal,
    /// Inside an agent location, looking for copies `depth` levels down.
    AgentLoc { agent: Agent, depth: usize },
}

#[derive(Clone)]
struct Ctx {
    /// Repos and copies around the current folder; file sizes go to all of them.
    chain: Chain,
    /// Nearest repo (or copy) root.
    repo: Option<Arc<PathBuf>>,
    /// Enclosing agent copy.
    copy: Option<Arc<PathBuf>>,
    mode: Mode,
    /// Inside a hidden folder (tool data rather than projects).
    hidden: bool,
}

/// Index into `Progress::cat_bytes`.
fn cat_index(kind: Kind) -> usize {
    match kind.category() {
        Category::Copies => 0,
        Category::Packages => 1,
        _ => 2,
    }
}

struct Found {
    path: PathBuf,
    kind: Kind,
    /// Subfolders measured on their own and kept out of this item.
    excludes: Vec<PathBuf>,
    agent: Option<Agent>,
    acc: Arc<Acc>,
    repo: Option<Arc<PathBuf>>,
    copy: Option<Arc<PathBuf>>,
}

struct RepoFound {
    path: PathBuf,
    acc: Arc<Acc>,
    tool_or_copy: bool,
}

struct Walk<'a> {
    home: PathBuf,
    agent_locs: Vec<PathBuf>,
    progress: &'a Progress,
    found: Mutex<Vec<Found>>,
    repos: Mutex<Vec<RepoFound>>,
    #[cfg(unix)]
    inodes: Mutex<HashSet<(u64, u64)>>,
}

/// Unix seconds of a modification time.
fn mtime(md: &Metadata) -> i64 {
    md.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs() as i64)
}

pub(crate) fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

impl Walk<'_> {
    /// Bytes a file uses on disk. Unix: allocated blocks, hard links counted
    /// once. Windows: size rounded up to 4 KiB clusters.
    fn file_bytes(&self, md: &Metadata) -> u64 {
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if md.nlink() > 1 {
                let mut set = self.inodes.lock().expect("inode set");
                if !set.insert((md.dev(), md.ino())) {
                    return 0;
                }
            }
            md.blocks() * 512
        }
        #[cfg(not(unix))]
        {
            let len = md.len();
            if len == 0 { 0 } else { (len + 4095) & !4095 }
        }
    }

    fn tick(&self, dir: &Path) {
        let n = self.progress.folders.fetch_add(1, Ordering::Relaxed);
        if n % 256 == 0 {
            if let Ok(mut c) = self.progress.current.try_lock() {
                *c = display_path(dir, &self.home);
            }
        }
    }
}

/// Names never walked into, anywhere.
const SKIP_ANYWHERE: &[&str] = &[
    ".git", ".hg", ".svn", "node_modules", ".cache", ".npm", ".pnpm-store", ".yarn", ".cargo", ".rustup", ".gradle",
    ".m2", ".nuget", ".Trash", ".Trashes", "$RECYCLE.BIN", "System Volume Information", "AppData", ".tox", ".nox",
    ".mypy_cache", ".pytest_cache", ".ruff_cache", ".venv", "venv", "site-packages", ".idea", ".vs",
];

/// Names skipped directly below a drive or file-system root.
const SKIP_AT_ROOT: &[&str] = &[
    "Windows", "Program Files", "Program Files (x86)", "ProgramData", "$Recycle.Bin", "Recovery", "PerfLogs",
    "$WinREAgent", "$SysReset", "Config.Msi", "proc", "sys", "dev", "run", "usr", "bin", "sbin", "lib", "lib32",
    "lib64", "libx32", "etc", "boot", "var", "opt", "snap", "System", "Library", "private", "cores", "Volumes", "nix",
    "lost+found",
];

/// Names skipped directly in the home folder (app data, not projects).
/// Hidden folders in home are skipped too; agent locations are walked separately.
const SKIP_AT_HOME: &[&str] = &["Library", "AppData", "Applications", "snap", "scoop", "go", "miniconda3", "anaconda3"];

fn skip_dir(name: &str, at_root: bool, at_home: bool) -> bool {
    let eq = |list: &[&str]| list.iter().any(|n| n.eq_ignore_ascii_case(name));
    eq(SKIP_ANYWHERE) || (at_root && eq(SKIP_AT_ROOT)) || (at_home && (name.starts_with('.') || eq(SKIP_AT_HOME)))
}

/// A custom CARGO_HOME (`registry/` and `git/checkouts/` of downloaded crates).
fn is_cargo_home(name: &str, dir: &Path) -> bool {
    name.to_ascii_lowercase().contains("cargo") && (dir.join("registry").join("index").is_dir() || dir.join("git").join("checkouts").is_dir())
}

fn visit<'s>(s: &rayon::Scope<'s>, w: &'s Walk<'s>, dir: PathBuf, mut ctx: Ctx) {
    if w.progress.cancelled() {
        return;
    }
    w.tick(&dir);
    let Ok(rd) = fs::read_dir(&dir) else { return };
    let entries: Vec<(String, FileType, fs::DirEntry)> = rd
        .flatten()
        .filter_map(|e| {
            let ft = e.file_type().ok()?;
            Some((e.file_name().to_string_lossy().into_owned(), ft, e))
        })
        .collect();
    let has_git = entries.iter().any(|(n, ft, _)| n == ".git" && !ft.is_symlink());

    if let Mode::AgentLoc { agent, depth } = ctx.mode {
        if !has_git {
            if depth < copies::MAX_DEPTH {
                for (_, ft, e) in &entries {
                    if ft.is_dir() && !ft.is_symlink() {
                        let child = e.path();
                        let next = Ctx { mode: Mode::AgentLoc { agent, depth: depth + 1 }, ..ctx.clone() };
                        s.spawn(move |s| visit(s, w, child, next));
                    }
                }
            }
            return;
        }
        // A copy: measure it whole and look inside it like in any project.
        let acc = Arc::new(Acc::default());
        let me = Arc::new(dir.clone());
        w.found.lock().expect("found").push(Found {
            path: dir.clone(),
            kind: Kind::AgentCopy,
            excludes: Vec::new(),
            agent: Some(agent),
            acc: acc.clone(),
            repo: ctx.repo.clone(),
            copy: ctx.copy.clone(),
        });
        w.progress.items.fetch_add(1, Ordering::Relaxed);
        let mut chain: Vec<Arc<Acc>> = ctx.chain.as_ref().clone();
        chain.push(acc);
        ctx = Ctx { chain: Arc::new(chain), repo: Some(me.clone()), copy: Some(me), mode: Mode::Normal, hidden: ctx.hidden };
    } else if has_git && ctx.copy.is_none() && copies::is_linked_worktree(&dir) {
        // A git worktree outside the known agent folders: a copy, made by some tool.
        let acc = Arc::new(Acc::default());
        let me = Arc::new(dir.clone());
        w.found.lock().expect("found").push(Found {
            path: dir.clone(),
            kind: Kind::AgentCopy,
            excludes: Vec::new(),
            agent: Some(Agent::Unknown),
            acc: acc.clone(),
            repo: ctx.repo.clone(),
            copy: None,
        });
        w.progress.items.fetch_add(1, Ordering::Relaxed);
        let mut chain: Vec<Arc<Acc>> = ctx.chain.as_ref().clone();
        chain.push(acc);
        ctx = Ctx { chain: Arc::new(chain), repo: Some(me.clone()), copy: Some(me), mode: Mode::Normal, hidden: ctx.hidden };
    } else if has_git {
        let acc = Arc::new(Acc::default());
        if let Ok(md) = fs::metadata(dir.join(".git").join("logs").join("HEAD")) {
            acc.newer(mtime(&md));
        }
        // `.git` as a file: a worktree or submodule of another repo, not a project of its own.
        let linked = entries.iter().any(|(n, ft, _)| n == ".git" && ft.is_file());
        let shallow = dir.join(".git").join("shallow").exists();
        w.repos.lock().expect("repos").push(RepoFound {
            path: dir.clone(),
            acc: acc.clone(),
            tool_or_copy: ctx.copy.is_some() || ctx.hidden || linked || shallow,
        });
        let mut chain: Vec<Arc<Acc>> = ctx.chain.as_ref().clone();
        chain.push(acc);
        ctx.chain = Arc::new(chain);
        ctx.repo = Some(Arc::new(dir.clone()));
    }

    let at_root = body_parts(&dir).is_some_and(|b| b.is_empty());
    let at_home = same_path(&dir, &w.home);
    let in_repo = !ctx.chain.is_empty();
    for (name, ft, e) in entries {
        if ft.is_symlink() {
            continue;
        }
        if ft.is_file() {
            if in_repo {
                if let Ok(md) = e.metadata() {
                    let b = w.file_bytes(&md);
                    let t = mtime(&md);
                    for a in ctx.chain.iter() {
                        a.add(b);
                        a.newer(t);
                    }
                    if ctx.copy.is_some() {
                        w.progress.cat_bytes[0].fetch_add(b, Ordering::Relaxed);
                        w.progress.bytes.fetch_add(b, Ordering::Relaxed);
                    }
                }
            }
            continue;
        }
        if !ft.is_dir() {
            continue;
        }
        let child = e.path();
        if detect::ITEM_NAMES.contains(&name.as_str()) {
            if let Some(kind) = detect::classify(&child) {
                let acc = Arc::new(Acc::default());
                if let Ok(md) = e.metadata() {
                    acc.newer(mtime(&md));
                }
                // A Cargo target's release builds are measured on their own:
                // a program may run from there (see `merge_old_releases`).
                let excludes = if kind == Kind::CargoTarget { release_dirs(&child) } else { Vec::new() };
                for r in &excludes {
                    let racc = Arc::new(Acc::default());
                    w.found.lock().expect("found").push(Found {
                        path: r.clone(),
                        kind: Kind::CargoRelease,
                        excludes: Vec::new(),
                        agent: None,
                        acc: racc.clone(),
                        repo: ctx.repo.clone(),
                        copy: ctx.copy.clone(),
                    });
                    let (chain, r) = (ctx.chain.clone(), r.clone());
                    s.spawn(move |s| measure(s, w, r, racc, chain, cat_index(Kind::CargoRelease), Arc::new(Vec::new())));
                }
                w.found.lock().expect("found").push(Found {
                    path: child.clone(),
                    kind,
                    excludes: excludes.clone(),
                    agent: None,
                    acc: acc.clone(),
                    repo: ctx.repo.clone(),
                    copy: ctx.copy.clone(),
                });
                w.progress.items.fetch_add(1, Ordering::Relaxed);
                let chain = ctx.chain.clone();
                let skip = Arc::new(excludes);
                s.spawn(move |s| measure(s, w, child, acc, chain, cat_index(kind), skip));
                continue;
            }
        }
        if in_repo {
            if let Ok(md) = e.metadata() {
                let t = mtime(&md);
                for a in ctx.chain.iter() {
                    a.newer(t);
                }
            }
        }
        if name == ".claude" {
            let wt = child.join("worktrees");
            if !at_home && fs::symlink_metadata(&wt).is_ok_and(|m| m.is_dir()) {
                let next = Ctx { mode: Mode::AgentLoc { agent: Agent::ClaudeCode, depth: copies::MAX_DEPTH - 1 }, ..ctx.clone() };
                s.spawn(move |s| visit(s, w, wt, next));
            }
            continue;
        }
        if skip_dir(&name, at_root, at_home) || is_cargo_home(&name, &child) {
            continue;
        }
        if (name == "worktrees" || name == "workspaces") && w.agent_locs.iter().any(|l| same_path(l, &child)) {
            // Walked on its own as an agent location.
            continue;
        }
        let next = Ctx { hidden: ctx.hidden || name.starts_with('.'), ..ctx.clone() };
        s.spawn(move |s| visit(s, w, child, next));
    }
}

/// Adds up everything inside a recognized folder.
fn measure<'s>(s: &rayon::Scope<'s>, w: &'s Walk<'s>, dir: PathBuf, item: Arc<Acc>, chain: Chain, cat: usize, skip: Arc<Vec<PathBuf>>) {
    if w.progress.cancelled() {
        return;
    }
    w.tick(&dir);
    let Ok(rd) = fs::read_dir(&dir) else { return };
    let mut local = 0u64;
    for e in rd.flatten() {
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let Ok(md) = e.metadata() else { continue };
        item.newer(mtime(&md));
        if ft.is_dir() {
            let child = e.path();
            if skip.iter().any(|x| x == &child) {
                continue;
            }
            let (item, chain, skip) = (item.clone(), chain.clone(), skip.clone());
            s.spawn(move |s| measure(s, w, child, item, chain, cat, skip));
        } else {
            let b = w.file_bytes(&md);
            item.add(b);
            for a in chain.iter() {
                a.add(b);
            }
            local += b;
        }
    }
    w.progress.bytes.fetch_add(local, Ordering::Relaxed);
    w.progress.cat_bytes[cat].fetch_add(local, Ordering::Relaxed);
}

/// `target/release` and `target/<triple>/release` folders of a Cargo target.
fn release_dirs(target: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let direct = target.join("release");
    if fs::symlink_metadata(&direct).is_ok_and(|m| m.is_dir()) {
        out.push(direct);
    }
    if let Ok(rd) = fs::read_dir(target) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if name.matches('-').count() >= 2 && e.file_type().is_ok_and(|t| t.is_dir()) {
                let r = e.path().join("release");
                if fs::symlink_metadata(&r).is_ok_and(|m| m.is_dir()) {
                    out.push(r);
                }
            }
        }
    }
    out
}

/// Days a release build stays protected after its last change.
pub const RELEASE_FRESH_DAYS: i64 = 30;

/// Release builds nobody touched for 30 days go back into their target:
/// one item, offered whole.
fn merge_old_releases(found: &mut Vec<Found>, now: i64) {
    let cutoff = now - RELEASE_FRESH_DAYS * 86_400;
    let old: Vec<(PathBuf, u64, u64, i64)> = found
        .iter()
        .filter(|f| f.kind == Kind::CargoRelease && f.acc.newest().unwrap_or(0) < cutoff)
        .map(|f| (f.path.clone(), f.acc.bytes.load(Ordering::Relaxed), f.acc.files.load(Ordering::Relaxed), f.acc.newest().unwrap_or(0)))
        .collect();
    for (path, bytes, files, newest) in &old {
        if let Some(t) = found.iter_mut().find(|f| f.kind == Kind::CargoTarget && f.excludes.contains(path)) {
            t.excludes.retain(|x| x != path);
            t.acc.bytes.fetch_add(*bytes, Ordering::Relaxed);
            t.acc.files.fetch_add(*files, Ordering::Relaxed);
            t.acc.newer(*newest);
        }
    }
    found.retain(|f| !(f.kind == Kind::CargoRelease && old.iter().any(|(p, ..)| p == &f.path)));
}

/// The roots scanned when none are given: the home folder, plus on Windows
/// every fixed drive that is not the system drive.
pub fn default_roots(home: &Path) -> Vec<PathBuf> {
    let mut roots = vec![home.to_path_buf()];
    if cfg!(windows) {
        let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".into()).to_lowercase();
        let disks = sysinfo::Disks::new_with_refreshed_list();
        for d in disks.list() {
            let mount = d.mount_point();
            let m = mount.to_string_lossy().to_lowercase();
            if d.is_removable() || m.starts_with(&system) || m.starts_with(r"\\") {
                continue;
            }
            if !roots.iter().any(|r| same_path(r, mount)) {
                roots.push(mount.to_path_buf());
            }
        }
    }
    roots
}

/// Keeps only roots that exist and are not inside another root.
fn tidy_roots(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    for r in roots {
        let r = fs::canonicalize(r).map(|c| plain(&c)).unwrap_or_else(|_| r.clone());
        if !r.is_dir() || key_parts(&r).is_none() {
            continue;
        }
        if out.iter().any(|o| same_or_inside(&r, o)) {
            continue;
        }
        out.retain(|o| !same_or_inside(o, &r));
        out.push(r);
    }
    out
}

/// Scans for litter. Blocks until done (or cancelled); run it on a thread
/// and poll `progress` for a live view.
pub fn scan(opts: &ScanOptions, progress: &Progress) -> ScanResult {
    let started = Instant::now();
    progress.phase.store(1, Ordering::Relaxed);
    let home = plain(&opts.home);
    let roots = if opts.roots.is_empty() { tidy_roots(std::slice::from_ref(&home)) } else { tidy_roots(&opts.roots) };

    let walk = Walk {
        home: home.clone(),
        agent_locs: if opts.agent_locations { copies::home_locations(&home).into_iter().map(|(l, _)| l).collect() } else { Vec::new() },
        progress,
        found: Mutex::new(Vec::new()),
        repos: Mutex::new(Vec::new()),
        #[cfg(unix)]
        inodes: Mutex::new(HashSet::new()),
    };
    let threads = opts.threads.unwrap_or_else(|| {
        std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(4, 16)
    });

    // Processes and servers are read while the disk walk runs.
    let (procs, found_servers) = std::thread::scope(|sc| {
        let side = sc.spawn(|| {
            let procs = ProcSnapshot::capture();
            let found = if opts.servers { servers::find(&procs, &home) } else { Vec::new() };
            (procs, found)
        });
        if opts.files {
            if let Ok(pool) = rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
                pool.scope(|s| {
                    let base = Ctx { chain: Arc::new(Vec::new()), repo: None, copy: None, mode: Mode::Normal, hidden: false };
                    for r in &roots {
                        let ctx = base.clone();
                        let r = r.clone();
                        let w = &walk;
                        s.spawn(move |s| visit(s, w, r, ctx));
                    }
                    if opts.agent_locations {
                        for (loc, agent) in copies::home_locations(&home) {
                            if loc.is_dir() {
                                let ctx = Ctx { mode: Mode::AgentLoc { agent, depth: 0 }, ..base.clone() };
                                let w = &walk;
                                s.spawn(move |s| visit(s, w, loc, ctx));
                            }
                        }
                    }
                });
            }
        }
        side.join().unwrap_or_default()
    });

    progress.phase.store(2, Ordering::Relaxed);
    let env = GuardEnv {
        home: home.clone(),
        real_home: real_home(),
        busy_roots: servers::busy_roots(&found_servers),
        procs,
    };
    let mut found = walk.found.into_inner().expect("found");
    // Overlapping roots can find a folder twice; keep one.
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found.dedup_by(|a, b| same_path(&a.path, &b.path));
    merge_old_releases(&mut found, now());
    let repos = walk.repos.into_inner().expect("repos");

    let mut items: Vec<Item> = found.par_iter().map(|f| build_item(f, &env, &home)).collect();
    let mut issued: HashMap<String, Issued> = found
        .iter()
        .zip(&items)
        .map(|(f, i)| (i.id.clone(), Issued::Path { path: f.path.clone(), kind: f.kind, excludes: f.excludes.clone() }))
        .collect();

    // Items inside agent copies: dropped when the copy goes as a whole,
    // listed (and linked) when the copy is kept.
    let copy_ids: HashMap<PathBuf, (String, bool)> = items
        .iter()
        .filter(|i| i.kind == Kind::AgentCopy)
        .map(|i| (i.path.clone(), (i.id.clone(), i.safe)))
        .collect();
    for (f, item) in found.iter().zip(items.iter_mut()) {
        if let Some(c) = &f.copy {
            if let Some((id, safe)) = copy_ids.get(c.as_ref()) {
                if *safe {
                    item.id.clear();
                } else {
                    item.inside = Some(id.clone());
                }
            }
        }
    }
    items.retain(|i| !i.id.is_empty());
    issued.retain(|id, _| items.iter().any(|i| &i.id == id));

    for f in &found_servers {
        let item = server_item(f, &home);
        issued.insert(item.id.clone(), Issued::Server { pid: f.info.pid, start: f.info.started_at, port: f.info.port });
        items.push(item);
    }

    items.sort_by(|a, b| a.category.cmp(&b.category).then(b.size_bytes.cmp(&a.size_bytes)).then(a.path.cmp(&b.path)));
    let repos_seen: Vec<RepoSeen> = repos
        .iter()
        .map(|r| RepoSeen {
            path: r.path.clone(),
            bytes: r.acc.bytes.load(Ordering::Relaxed),
            newest: r.acc.newest(),
            tool_or_copy: r.tool_or_copy,
        })
        .collect();

    let (totals, found_bytes, safe_bytes) = totals_of(&items);
    progress.phase.store(3, Ordering::Relaxed);
    ScanResult {
        schema: SCHEMA_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        scanned_at: now(),
        disks: disks_for(&roots),
        roots,
        home,
        summary: Summary {
            folders_checked: progress.folders.load(Ordering::Relaxed),
            duration_ms: started.elapsed().as_millis() as u64,
            found_bytes,
            safe_bytes,
            totals,
            repos_seen: repos_seen.len() as u64,
            cancelled: progress.cancelled(),
        },
        items,
        issued,
        repos: repos_seen,
    }
}

fn project_of(f: &Found, copy_main: Option<&Path>, home: &Path) -> Project {
    let dir: PathBuf = match (f.kind, copy_main) {
        (Kind::AgentCopy, Some(main)) => main.to_path_buf(),
        (Kind::AgentCopy, None) => match f.agent {
            // ~/.cursor/worktrees/<repo>/<n> and ~/conductor/workspaces/<repo>/<name>
            Some(Agent::Cursor | Agent::Conductor) => f.path.parent().map_or(f.path.clone(), Path::to_path_buf),
            _ => f.path.clone(),
        },
        _ => project_dir(f.path.parent().unwrap_or(&f.path), f.repo.as_deref().map(PathBuf::as_path)),
    };
    Project { name: name_of(&dir), display_path: display_path(&dir, home), path: dir }
}

const MARKERS: &[&str] = &["package.json", "Cargo.toml", "pyproject.toml", "go.mod", "deno.json", "requirements.txt", ".git"];

fn has_marker(d: &Path) -> bool {
    MARKERS.iter().any(|m| fs::symlink_metadata(d.join(m)).is_ok())
}

/// The folder people would call "the project" for something found in `parent`:
/// the nearest folder with a project file, climbing through nested project
/// folders (`app/src-tauri` gives `app`), or the repo root when it is close.
pub(crate) fn project_dir(parent: &Path, repo: Option<&Path>) -> PathBuf {
    let at_repo = |d: &Path| repo.is_some_and(|r| same_path(d, r));
    let mut d = parent.to_path_buf();
    for _ in 0..3 {
        if has_marker(&d) || at_repo(&d) {
            break;
        }
        match d.parent() {
            Some(up) => d = up.to_path_buf(),
            None => {
                d = parent.to_path_buf();
                break;
            }
        }
    }
    if !has_marker(&d) && !at_repo(&d) {
        d = parent.to_path_buf();
    }
    for _ in 0..3 {
        if at_repo(&d) {
            break;
        }
        match d.parent() {
            Some(up) if has_marker(up) => d = up.to_path_buf(),
            _ => break,
        }
    }
    if let Some(r) = repo {
        if let (Some(dp), Some(rp)) = (key_parts(&d), key_parts(r)) {
            if dp.len() >= rp.len() && dp.len() - rp.len() <= 2 && dp[..rp.len()] == rp[..] {
                return r.to_path_buf();
            }
        }
    }
    d
}

fn build_item(f: &Found, env: &GuardEnv, home: &Path) -> Item {
    let v = guard::verdict(&f.path, f.kind, env);
    let copy_main = v.copy.as_ref().and_then(|c| c.main_repo.clone());
    let project = project_of(f, copy_main.as_deref(), home);
    let newest = f.acc.newest();
    let (what, comes_back, restore) = if f.kind == Kind::AgentCopy {
        copy_texts(f, v.copy.as_ref(), &project)
    } else {
        detect::texts(f.kind, &f.path, &project.name)
    };
    let last_used = match &v.copy {
        Some(c) => newest.max(c.last_commit),
        None => newest,
    };
    let recent = last_used.is_some_and(|t| t >= now() - RECENT_DAYS * 86_400);
    Item {
        id: f.kind.id_for(&f.path),
        category: f.kind.category(),
        kind: f.kind,
        label: f.kind.label().to_string(),
        display_path: display_path(&f.path, home),
        path: f.path.clone(),
        size_bytes: f.acc.bytes.load(Ordering::Relaxed),
        files: f.acc.files.load(Ordering::Relaxed),
        project: Some(project),
        last_used,
        what,
        comes_back,
        restore_command: restore,
        safe: v.allowed,
        kept_reason: v.reason,
        recent,
        preselect: v.allowed && !recent,
        hint: recent.then(|| "You used this this week.".to_string()),
        excludes: f.excludes.clone(),
        agent: f.agent,
        inside: None,
        copy: v.copy,
        server: None,
    }
}

/// Items changed or used within this many days are shown but not picked.
pub const RECENT_DAYS: i64 = 7;

fn copy_texts(f: &Found, info: Option<&CopyInfo>, project: &Project) -> (String, String, Option<String>) {
    let agent = f.agent.map_or("An agent", Agent::name);
    let p = &project.name;
    let what = format!("A full copy of {p} that {agent} made so it could work on the side without touching your main folder.");
    let back = match info {
        Some(CopyInfo { branch: Some(b), registered: true, .. }) => format!(
            "It does not come back, and it does not need to: every commit in it is also in {p}, and branch {b} stays there."
        ),
        Some(_) => format!("It does not come back, and it does not need to: every commit in it is also somewhere else in {p}."),
        None => "It does not come back by itself.".to_string(),
    };
    (what, back, None)
}

fn server_item(f: &servers::Found, home: &Path) -> Item {
    let j = &f.judgement;
    let dir = j.project_dir.clone().or_else(|| j.project_root.clone());
    let project = j.project_root.as_ref().map(|r| Project { name: name_of(r), display_path: display_path(r, home), path: r.clone() });
    let pname = project.as_ref().map_or("an unknown project".to_string(), |p| p.name.clone());
    let restart = f.restart.clone().unwrap_or_else(|| f.info.command.clone());
    let path = dir.unwrap_or_default();
    Item {
        id: crate::paths::make_id("srv", &format!("dev_server|{}|{}|{}", f.info.pid, f.info.started_at.unwrap_or(0), f.info.port)),
        category: Category::Running,
        kind: Kind::DevServer,
        label: Kind::DevServer.label().to_string(),
        display_path: if path.as_os_str().is_empty() { f.info.url.clone() } else { display_path(&path, home) },
        path,
        size_bytes: 0,
        files: 0,
        project,
        last_used: f.info.started_at,
        what: format!(
            "A preview server for {pname} on port {} ({}). It keeps running in the background and uses memory.",
            f.info.port, f.info.url
        ),
        comes_back: format!("Stopping it is safe. Start it again any time with {restart}."),
        restore_command: Some(restart),
        safe: j.safe,
        kept_reason: j.kept_reason.clone(),
        recent: false,
        preselect: false,
        hint: None,
        excludes: Vec::new(),
        agent: None,
        inside: None,
        copy: None,
        server: Some(f.info.clone()),
    }
}

fn disks_for(roots: &[PathBuf]) -> Vec<Disk> {
    let disks = sysinfo::Disks::new_with_refreshed_list();
    let mut out: Vec<Disk> = Vec::new();
    for r in roots {
        let best = disks
            .list()
            .iter()
            .filter(|d| same_or_inside(r, d.mount_point()))
            .max_by_key(|d| d.mount_point().components().count());
        if let Some(d) = best {
            if !out.iter().any(|o| same_path(&o.mount, d.mount_point())) {
                out.push(Disk { mount: d.mount_point().to_path_buf(), total_bytes: d.total_space(), available_bytes: d.available_space() });
            }
        }
    }
    out
}
