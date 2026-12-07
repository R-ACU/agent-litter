//! Data the engine hands to front ends. Everything here serializes to the
//! JSON documented in `JSON.md`; field names are part of that contract.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::PathBuf;

/// The four groups the UI shows.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum Category {
    /// Worktrees and checkouts that agents made.
    Copies,
    /// `node_modules`, Python virtual environments.
    Packages,
    /// Compiler and framework output.
    Builds,
    /// Preview servers still listening on a local port.
    Running,
}

impl Category {
    pub const ALL: [Category; 4] = [Category::Copies, Category::Packages, Category::Builds, Category::Running];

    pub fn title(self) -> &'static str {
        match self {
            Category::Copies => "Agent copies",
            Category::Packages => "Downloaded packages",
            Category::Builds => "Build output",
            Category::Running => "Still running",
        }
    }

    pub fn parse(s: &str) -> Option<Category> {
        match s.trim().to_ascii_lowercase().as_str() {
            "copies" | "copy" | "worktrees" => Some(Category::Copies),
            "packages" | "package" | "deps" => Some(Category::Packages),
            "builds" | "build" => Some(Category::Builds),
            "running" | "servers" | "server" => Some(Category::Running),
            _ => None,
        }
    }

    fn id_prefix(self) -> &'static str {
        match self {
            Category::Copies => "cpy",
            Category::Packages => "pkg",
            Category::Builds => "bld",
            Category::Running => "srv",
        }
    }
}

/// What exactly an item is.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    AgentCopy,
    NodeModules,
    PythonVenv,
    CargoTarget,
    /// `target/release` (or `target/<triple>/release`) split off a Cargo target
    /// while it was built in the last 30 days.
    CargoRelease,
    NextBuild,
    NuxtBuild,
    SvelteKitBuild,
    TurboCache,
    ParcelCache,
    ViteCache,
    ExpoCache,
    PyCache,
    JsDist,
    JsBuild,
    DevServer,
}

impl Kind {
    pub fn category(self) -> Category {
        match self {
            Kind::AgentCopy => Category::Copies,
            Kind::NodeModules | Kind::PythonVenv => Category::Packages,
            Kind::DevServer => Category::Running,
            _ => Category::Builds,
        }
    }

    /// Short plain name, as the UI shows it next to a path.
    pub fn label(self) -> &'static str {
        match self {
            Kind::AgentCopy => "agent copy",
            Kind::NodeModules => "npm packages",
            Kind::PythonVenv => "Python packages",
            Kind::CargoTarget => "Rust build files",
            Kind::CargoRelease => "Rust release build",
            Kind::NextBuild => "Next.js build files",
            Kind::NuxtBuild => "Nuxt build files",
            Kind::SvelteKitBuild => "SvelteKit build files",
            Kind::TurboCache => "Turborepo cache",
            Kind::ParcelCache => "Parcel cache",
            Kind::ViteCache => "Vite cache",
            Kind::ExpoCache => "Expo cache",
            Kind::PyCache => "Python cache",
            Kind::JsDist => "finished build (dist)",
            Kind::JsBuild => "finished build (build)",
            Kind::DevServer => "preview server",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Kind::AgentCopy => "agent_copy",
            Kind::NodeModules => "node_modules",
            Kind::PythonVenv => "python_venv",
            Kind::CargoTarget => "cargo_target",
            Kind::CargoRelease => "cargo_release",
            Kind::NextBuild => "next_build",
            Kind::NuxtBuild => "nuxt_build",
            Kind::SvelteKitBuild => "svelte_kit_build",
            Kind::TurboCache => "turbo_cache",
            Kind::ParcelCache => "parcel_cache",
            Kind::ViteCache => "vite_cache",
            Kind::ExpoCache => "expo_cache",
            Kind::PyCache => "pycache",
            Kind::JsDist => "js_dist",
            Kind::JsBuild => "js_build",
            Kind::DevServer => "dev_server",
        }
    }

    /// Stable id for a path-based item of this kind.
    pub fn id_for(self, path: &std::path::Path) -> String {
        crate::paths::make_id(self.category().id_prefix(), &format!("{}|{}", self.as_str(), path.display()))
    }
}

/// Which coding agent made a copy.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Agent {
    #[serde(rename = "Claude Code")]
    ClaudeCode,
    #[serde(rename = "Codex")]
    Codex,
    #[serde(rename = "Cursor")]
    Cursor,
    #[serde(rename = "Conductor")]
    Conductor,
    #[serde(rename = "Zeron")]
    Zeron,
    /// A git worktree outside the known agent folders.
    #[serde(rename = "unknown tool")]
    Unknown,
}

impl Agent {
    pub fn name(self) -> &'static str {
        match self {
            Agent::ClaudeCode => "Claude Code",
            Agent::Codex => "Codex",
            Agent::Cursor => "Cursor",
            Agent::Conductor => "Conductor",
            Agent::Zeron => "Zeron",
            Agent::Unknown => "an unknown tool",
        }
    }
}

/// The project an item belongs to.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Project {
    pub name: String,
    pub path: PathBuf,
    pub display_path: String,
}

/// Git facts about an agent copy.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CopyInfo {
    /// The project the copy was made from, when git knows it.
    pub main_repo: Option<PathBuf>,
    /// Branch checked out in the copy (`None` when detached).
    pub branch: Option<String>,
    /// Registered with `git worktree` in the main project.
    pub registered: bool,
    /// Locked with `git worktree lock`.
    pub locked: bool,
    /// Files with changes that were never committed (untracked included).
    pub changed_files: u32,
    /// Commits that are on no other branch, tag or remote.
    pub unique_commits: u32,
    /// Unix seconds of the newest commit in the copy.
    pub last_commit: Option<i64>,
}

/// Facts about a running preview server.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct ServerInfo {
    pub port: u16,
    pub pid: u32,
    /// Local address it listens on, e.g. `127.0.0.1` or `::`.
    pub address: String,
    pub url: String,
    pub process_name: String,
    /// Shortened command line.
    pub command: String,
    /// Unix seconds when the process started.
    pub started_at: Option<i64>,
    pub memory_bytes: u64,
}

/// One thing agent-litter found.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// Stable across scans while the path (or server process) stays the same.
    pub id: String,
    pub category: Category,
    pub kind: Kind,
    /// Plain short name of the kind ("npm packages").
    pub label: String,
    /// Absolute path. For servers: the project folder (or the process's working folder).
    pub path: PathBuf,
    /// Path for people, with `~` for the home folder.
    pub display_path: String,
    /// Bytes on disk the item uses (0 for servers).
    pub size_bytes: u64,
    /// Files inside (0 for servers).
    pub files: u64,
    pub project: Option<Project>,
    /// Unix seconds: newest change inside, or when the server started.
    pub last_used: Option<i64>,
    /// What it is, in one plain sentence.
    pub what: String,
    /// Whether and how it comes back after cleaning.
    pub comes_back: String,
    /// Command that brings it back (`npm install`), when there is one.
    pub restore_command: Option<String>,
    /// True when agent-litter offers it for cleaning.
    pub safe: bool,
    /// Why it is kept, in plain words. Set exactly when `safe` is false.
    pub kept_reason: Option<String>,
    /// Changed or used in the last 7 days. Shown, but not picked by default.
    pub recent: bool,
    /// Picked when the user says "everything safe": safe, not recent, not a server.
    pub preselect: bool,
    /// A short note for people, e.g. "You used this this week."
    pub hint: Option<String>,
    /// Folders inside that stay when this item goes (a fresh `target/release`).
    pub excludes: Vec<PathBuf>,
    /// Agent that made it (copies only).
    pub agent: Option<Agent>,
    /// Id of a kept agent copy this item lies inside (its bytes are part of the copy's size).
    pub inside: Option<String>,
    pub copy: Option<CopyInfo>,
    pub server: Option<ServerInfo>,
}

/// Counts and bytes of one category.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct CategoryTotals {
    pub count: u64,
    pub bytes: u64,
    pub safe_count: u64,
    pub safe_bytes: u64,
    pub kept_count: u64,
    pub kept_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct RunningTotals {
    pub count: u64,
    pub safe_count: u64,
    pub kept_count: u64,
    pub memory_bytes: u64,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Totals {
    pub copies: CategoryTotals,
    pub packages: CategoryTotals,
    pub builds: CategoryTotals,
    pub running: RunningTotals,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    pub folders_checked: u64,
    pub duration_ms: u64,
    /// Bytes of everything found (items inside kept copies counted once).
    pub found_bytes: u64,
    /// Bytes agent-litter would clean with everything safe picked.
    pub safe_bytes: u64,
    pub totals: Totals,
    /// Git repositories seen (input for the graveyard).
    pub repos_seen: u64,
    /// The scan was cancelled before it finished.
    pub cancelled: bool,
}

/// A disk that holds scanned folders.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Disk {
    pub mount: PathBuf,
    pub total_bytes: u64,
    pub available_bytes: u64,
}

/// What a path-based item resolves to, kept privately so `clean` only acts
/// on paths this scan produced.
#[derive(Clone, Debug)]
pub(crate) enum Issued {
    Path { path: PathBuf, kind: Kind, excludes: Vec<PathBuf> },
    Server { pid: u32, start: Option<i64>, port: u16 },
}

/// A git repository the scan walked through (graveyard input).
#[derive(Clone, Debug)]
pub(crate) struct RepoSeen {
    pub path: PathBuf,
    /// Bytes of everything inside, `.git` included.
    pub bytes: u64,
    /// Newest modification outside regenerable folders and `.git`.
    pub newest: Option<i64>,
    /// Not a project of its own: inside an agent copy or a hidden folder, a
    /// worktree or submodule (`.git` is a file), or a shallow clone.
    pub tool_or_copy: bool,
}

/// Result of [`crate::scan`].
#[derive(Serialize, Clone, Debug)]
pub struct ScanResult {
    pub schema: u32,
    pub tool_version: String,
    /// Unix seconds when the scan finished.
    pub scanned_at: i64,
    pub roots: Vec<PathBuf>,
    pub home: PathBuf,
    pub summary: Summary,
    pub disks: Vec<Disk>,
    /// Sorted: category, then biggest first.
    pub items: Vec<Item>,
    #[serde(skip)]
    pub(crate) issued: HashMap<String, Issued>,
    #[serde(skip)]
    pub(crate) repos: Vec<RepoSeen>,
}

impl ScanResult {
    /// A result built from items that no scan produced, for previews and
    /// demos. It holds no registry, so `clean` refuses every item in it.
    pub fn preview(items: Vec<Item>, home: PathBuf, summary: Summary, scanned_at: i64) -> ScanResult {
        ScanResult {
            schema: crate::SCHEMA_VERSION,
            tool_version: env!("CARGO_PKG_VERSION").to_string(),
            scanned_at,
            roots: vec![home.clone()],
            home,
            summary,
            disks: Vec::new(),
            items,
            issued: HashMap::new(),
            repos: Vec::new(),
        }
    }

    pub fn item(&self, id: &str) -> Option<&Item> {
        self.items.iter().find(|i| i.id == id)
    }

    /// Recomputes `summary` totals from `items` (after a front end removed some).
    pub fn recompute_totals(&mut self) {
        let (totals, found, safe) = totals_of(&self.items);
        self.summary.totals = totals;
        self.summary.found_bytes = found;
        self.summary.safe_bytes = safe;
    }
}

pub(crate) fn totals_of(items: &[Item]) -> (Totals, u64, u64) {
    let mut t = Totals::default();
    let mut found = 0;
    let mut safe = 0;
    // Bytes of items inside kept copies, to count them once.
    let mut nested: HashMap<&str, u64> = HashMap::new();
    for i in items {
        if let Some(c) = &i.inside {
            *nested.entry(c.as_str()).or_default() += i.size_bytes;
        }
    }
    for i in items {
        let ct = match i.category {
            Category::Copies => &mut t.copies,
            Category::Packages => &mut t.packages,
            Category::Builds => &mut t.builds,
            Category::Running => {
                t.running.count += 1;
                if i.safe {
                    t.running.safe_count += 1;
                } else {
                    t.running.kept_count += 1;
                }
                t.running.memory_bytes += i.server.as_ref().map_or(0, |s| s.memory_bytes);
                continue;
            }
        };
        let own = i.size_bytes.saturating_sub(nested.get(i.id.as_str()).copied().unwrap_or(0));
        ct.count += 1;
        ct.bytes += own;
        found += own;
        if i.safe {
            ct.safe_count += 1;
            ct.safe_bytes += own;
            safe += own;
        } else {
            ct.kept_count += 1;
            ct.kept_bytes += own;
        }
    }
    (t, found, safe)
}

/// What happened to one item during `clean` or `stop`.
#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    WouldDelete,
    Deleted,
    WouldStop,
    Stopped,
    Skipped,
    Failed,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CleanResult {
    pub id: String,
    pub category: Option<Category>,
    pub kind: Option<Kind>,
    pub path: Option<PathBuf>,
    pub display_path: Option<String>,
    pub size_bytes: u64,
    pub outcome: Outcome,
    pub freed_bytes: u64,
    /// Plain reason for `skipped` and `failed`, or a note.
    pub message: Option<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct CleanReport {
    pub schema: u32,
    pub dry_run: bool,
    pub results: Vec<CleanResult>,
    /// Bytes actually freed (0 in a dry run).
    pub freed_bytes: u64,
    /// Bytes a real run would free (dry run) or tried to free.
    pub planned_bytes: u64,
    pub deleted: u64,
    pub stopped: u64,
    pub skipped: u64,
    pub failed: u64,
}

/// A clue about why a project died.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Clue {
    /// Machine name, e.g. `one_commit`, `night`, `fix_streak`.
    pub code: String,
    pub text: String,
}

/// One tombstone.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Grave {
    pub name: String,
    pub path: PathBuf,
    pub display_path: String,
    /// Unix seconds of the first commit.
    pub born: Option<i64>,
    /// Unix seconds of the last commit.
    pub last_commit: Option<i64>,
    /// Unix seconds of the last activity of any kind (commit or file change).
    pub last_touched: i64,
    /// Days between first and last commit.
    pub lifespan_days: Option<i64>,
    pub commits: u64,
    pub first_words: Option<String>,
    /// Subject of the last commit.
    pub last_words: Option<String>,
    /// The most telling clue, as one sentence.
    pub cause: Clue,
    /// Every clue that matched, most telling first.
    pub clues: Vec<Clue>,
    pub has_readme: bool,
    /// Share of commits (0..1) made by or with an AI agent, among the newest 200.
    pub agent_share: f64,
    /// Regenerable bytes still inside: packages + builds + copies.
    pub comes_back_bytes: u64,
    pub packages_bytes: u64,
    pub builds_bytes: u64,
    pub copies_bytes: u64,
    /// Everything else (the code and its git history).
    pub code_bytes: u64,
    /// Ids of the scan items inside, so a front end can clean "what comes back".
    pub item_ids: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Graveyard {
    pub schema: u32,
    /// Days without activity after which a repo counts as dead.
    pub days: u32,
    /// Newest death first.
    pub graves: Vec<Grave>,
    pub alive: u64,
    /// Repos skipped because nothing in them was made by you (clones of other people's code).
    pub not_yours: u64,
    pub comes_back_bytes: u64,
    pub longest_lifespan_days: Option<i64>,
}
