//! agent-litter engine.
//!
//! Finds what AI coding agents and fast "vibe coding" leave on disk (agent
//! copies, downloaded packages, build output, forgotten preview servers),
//! explains each find in plain words, and cleans it safely.
//!
//! The flow for a front end (CLI or TUI):
//! 1. [`scan`] with [`ScanOptions`] and a shared [`Progress`] the UI polls.
//! 2. Show [`ScanResult::items`]; each has a stable `id`, a `safe` flag and,
//!    when it is kept, the reason.
//! 3. [`clean`] with the chosen ids. It only acts on items this very scan
//!    produced and re-checks every path with [`guard::verdict`] right before
//!    it deletes anything. Dry run is the default.
//! 4. [`graveyard`] turns the repos the scan saw into tombstones.

pub mod card;
pub mod clean;
pub mod copies;
pub mod detect;
pub mod fmt;
mod git;
/// The graveyard is not shown in v1 (it ships as its own update later); the
/// engine stays so the CLI can keep it behind a hidden command.
pub mod graveyard;
pub mod guard;
pub mod model;
pub mod paths;
pub mod procs;
pub mod scan;
pub mod servers;
pub mod tui;

pub use clean::{clean, stop_port, CleanOptions, CleanProgress};
pub use graveyard::{graveyard, GraveOptions};
pub use model::*;
pub use scan::{scan, Progress, ProgressSnapshot, ScanOptions};

/// True if the `git` command can be run (needed for agent copies and the graveyard).
pub fn git_available() -> bool {
    git::available()
}

/// Version of the JSON layout. Bumped only on breaking changes.
pub const SCHEMA_VERSION: u32 = 1;
