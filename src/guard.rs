//! The one place that decides whether a folder may be deleted.
//!
//! [`verdict`] is called by the scanner (to set `safe` and `kept_reason`)
//! and again by `clean` right before each deletion, with fresh facts. Rules,
//! strictest first:
//! 1. Path rules, string only: never system folders, drive or volume roots,
//!    home folders, their main folders (Desktop, Documents, …), AppData or
//!    Library, key stores (`.ssh`, `.aws`, …), agent settings (`.claude`,
//!    `.codex`, …) or a folder that holds agent copies.
//! 2. It must exist, be a real folder (never a link or junction) and still
//!    look like what the scan said it is.
//! 3. Only agent copies may contain `.git`; any other folder with its own
//!    history is a project.
//! 4. Nothing a running program starts from or works in, agent-litter
//!    itself and the folder it was started from included.
//! 5. Agent copies must have no uncommitted changes and no commits that
//!    exist only there, and must not be locked.
//! 6. Packages and build files stay while the project's preview server
//!    runs; `dist`/`build` stay if they are saved in git.

use crate::copies;
use crate::detect;
use crate::git;
use crate::model::{CopyInfo, Kind};
use crate::paths::{key_parts, real_home};
use crate::procs::ProcSnapshot;
use crate::servers;
use std::fs;
use std::path::{Path, PathBuf};

/// Facts the guard needs about the machine.
#[derive(Clone, Debug)]
pub struct GuardEnv {
    /// Home folder used for the scan (a fake one in tests).
    pub home: PathBuf,
    /// The real home folder, always protected as well.
    pub real_home: Option<PathBuf>,
    pub procs: ProcSnapshot,
    /// Project roots with a running preview server.
    pub busy_roots: Vec<PathBuf>,
}

impl GuardEnv {
    /// Reads running processes and preview servers now.
    pub fn capture(home: &Path) -> GuardEnv {
        let procs = ProcSnapshot::capture();
        let found = servers::find(&procs, home);
        GuardEnv { home: home.to_path_buf(), real_home: real_home(), busy_roots: servers::busy_roots(&found), procs }
    }

    /// Knows only about this process; no servers.
    pub fn offline(home: &Path) -> GuardEnv {
        GuardEnv { home: home.to_path_buf(), real_home: real_home(), procs: ProcSnapshot::self_only(), busy_roots: Vec::new() }
    }

    fn homes(&self) -> Vec<&Path> {
        let mut v = vec![self.home.as_path()];
        if let Some(h) = &self.real_home {
            v.push(h);
        }
        v
    }
}

/// The decision about one folder.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verdict {
    pub allowed: bool,
    /// Plain reason when not allowed.
    pub reason: Option<String>,
    /// Git facts, for agent copies that could be inspected.
    pub copy: Option<CopyInfo>,
}

impl Verdict {
    fn no(reason: impl Into<String>) -> Verdict {
        Verdict { allowed: false, reason: Some(reason.into()), copy: None }
    }
}

const WIN_SYSTEM: &[&str] = &[
    "windows", "program files", "program files (x86)", "programdata", "$recycle.bin", "system volume information",
    "recovery", "$winreagent", "perflogs", "boot", "config.msi", "$sysreset", "msocache",
];
const UNIX_SYSTEM: &[&str] = &[
    "bin", "sbin", "usr", "etc", "dev", "proc", "sys", "boot", "lib", "lib32", "lib64", "libx32", "run", "snap", "system",
    "library", "applications", "opt", "cores", "root", "nix",
];
const HOME_MAIN: &[&str] = &[
    "desktop", "documents", "downloads", "pictures", "videos", "movies", "music", "public", "appdata", "library",
    "applications", "dropbox", "google drive", "icloud drive", "creative cloud files", "favorites", "contacts",
    "links", "saved games", "searches", "3d objects", "projects", "code", "dev", "src", "repos", "github",
];
const KEY_STORES: &[&str] = &[
    ".ssh", ".gnupg", ".aws", ".azure", ".kube", ".password-store", ".docker", ".pki", ".terraform.d", ".gcloud",
];
const AGENT_HOMES: &[&str] = &[
    ".codex", ".cursor", ".zeron", ".config", ".local", ".vscode", ".gemini", ".windsurf", ".continue", ".aider",
    ".copilot", "conductor", ".codeium", ".opencode", ".agents",
];

/// Plain reason if the path itself is off limits, judged on the string only.
pub fn protected_reason(path: &Path, homes: &[&Path]) -> Option<String> {
    let Some(parts) = key_parts(path) else {
        return Some("It is not a full, plain path.".into());
    };
    let body: Vec<String> = if cfg!(windows) { parts[1..].to_vec() } else { parts.clone() };
    if body.len() < 2 {
        return Some("It is too close to the top of the drive.".into());
    }
    let first = body[0].to_lowercase();
    if cfg!(windows) {
        if WIN_SYSTEM.contains(&first.as_str()) {
            return Some("It is part of Windows or installed programs.".into());
        }
        if first == "users" && body.len() <= 2 {
            return Some("It is a home folder.".into());
        }
    } else {
        if UNIX_SYSTEM.contains(&first.as_str()) {
            return Some("It is part of the system or installed programs.".into());
        }
        if (first == "var" || first == "private") && body.len() <= 3 {
            return Some("It is part of the system.".into());
        }
        if (first == "home" || first == "users") && body.len() <= 2 {
            return Some("It is a home folder.".into());
        }
        if matches!(first.as_str(), "volumes" | "mnt" | "media") && body.len() <= 2 {
            return Some("It is a whole drive.".into());
        }
    }
    for h in homes {
        let Some(hp) = key_parts(h) else { continue };
        if parts.len() <= hp.len() && parts.iter().zip(&hp).all(|(a, b)| a == b) {
            return Some("It is your home folder, or contains it.".into());
        }
        if parts.len() > hp.len() && parts[..hp.len()] == hp[..] {
            let rel: Vec<String> = parts[hp.len()..].iter().map(|s| s.to_lowercase()).collect();
            let top = rel[0].as_str();
            if rel.len() == 1 && (HOME_MAIN.contains(&top) || top.starts_with("onedrive")) {
                return Some("It is one of your main folders.".into());
            }
            if KEY_STORES.contains(&top) {
                return Some("It holds keys or sign-ins.".into());
            }
            if top == "library" {
                return Some("It is inside your Library folder, where apps keep their data.".into());
            }
            if top == "appdata" && rel.len() <= 3 {
                return Some("It is part of AppData, where programs keep their data.".into());
            }
            if (top.starts_with(".claude") || AGENT_HOMES.contains(&top)) && rel.len() <= 2 {
                return Some("An AI agent or tool keeps its settings and history here.".into());
            }
        }
    }
    if parts.last().is_some_and(|l| l == "worktrees") {
        return Some("It holds agent copies. Only single copies inside it can go.".into());
    }
    None
}

/// Newest modification (Unix seconds) of anything inside `dir`, links not followed.
fn newest_change(dir: &Path) -> i64 {
    let mut newest = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        let Ok(rd) = fs::read_dir(&d) else { continue };
        for e in rd.flatten() {
            let Ok(md) = e.metadata() else { continue };
            if let Ok(t) = md.modified() {
                if let Ok(t) = t.duration_since(std::time::UNIX_EPOCH) {
                    newest = newest.max(t.as_secs() as i64);
                }
            }
            if md.is_dir() && !md.file_type().is_symlink() {
                stack.push(e.path());
            }
        }
    }
    newest
}

fn tracked_in_git(dir: &Path) -> bool {
    let (Some(parent), Some(name)) = (dir.parent(), dir.file_name()) else { return false };
    git::ok(parent, &["ls-files", "-z", "--", &name.to_string_lossy()]).is_some_and(|s| !s.is_empty())
}

/// May `path`, found as `kind`, be deleted right now? See the module docs.
pub fn verdict(path: &Path, kind: Kind, env: &GuardEnv) -> Verdict {
    if kind == Kind::DevServer {
        return Verdict::no("Servers are stopped, never deleted.");
    }
    if let Some(r) = protected_reason(path, &env.homes()) {
        return Verdict::no(r);
    }
    let Ok(md) = fs::symlink_metadata(path) else {
        return Verdict::no("It is not there any more.");
    };
    if md.file_type().is_symlink() {
        return Verdict::no("It is a link to another place. agent-litter never follows links.");
    }
    if !md.is_dir() {
        return Verdict::no("It is not a folder.");
    }
    let has_git = fs::symlink_metadata(path.join(".git")).is_ok();
    let mut copy = None;
    if kind == Kind::AgentCopy {
        // A copy lives in a known agent folder, or is a git worktree git itself lists.
        let in_location = env.homes().iter().any(|h| copies::location_of(path, h).is_some());
        if !in_location && !copies::is_linked_worktree(path) {
            return Verdict::no("It is not in a folder where agents keep their copies.");
        }
        if !has_git {
            return Verdict::no("It has no git data, so it is not an agent copy.");
        }
        if copies::hosts_worktrees(path) {
            return Verdict::no("Other copies depend on this folder.");
        }
        match copies::inspect(path) {
            Ok(info) if !in_location && !info.registered => {
                return Verdict::no("git does not list it as a worktree, so agent-litter leaves it alone.");
            }
            Ok(info) => copy = Some(info),
            Err(r) => return Verdict::no(r),
        }
    } else {
        if detect::classify(path) != Some(kind) {
            return Verdict::no(format!("It no longer looks like {}.", kind.label()));
        }
        if has_git {
            return Verdict::no("It has its own git history, so it is a project, not leftovers.");
        }
    }
    let kept = |r: String| Verdict { allowed: false, reason: Some(r), copy: copy.clone() };
    if let Some(r) = env.procs.user_of(path) {
        return kept(r);
    }
    if let Some(info) = &copy {
        if let Some(r) = copies::kept_reason(info) {
            return kept(r);
        }
    } else {
        let project = path.parent().unwrap_or(path);
        if servers::in_busy_project(project, &env.busy_roots) {
            return kept("A preview server for this project is running. Stop it first, then this can go.".into());
        }
        if kind == Kind::CargoRelease && newest_change(path) >= crate::scan::now() - crate::scan::RELEASE_FRESH_DAYS * 86_400 {
            return kept("A program you built may still run from here. It was built in the last 30 days.".into());
        }
        if matches!(kind, Kind::JsDist | Kind::JsBuild) && tracked_in_git(path) {
            return kept("It is saved in git, so it counts as code, not leftovers.".into());
        }
    }
    Verdict { allowed: true, reason: None, copy }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Fictional paths only: these checks never touch the disk.
    #[cfg(windows)]
    #[test]
    fn windows_paths() {
        let home = Path::new(r"C:\Users\tester");
        let h = [home];
        for p in [
            r"C:\", r"C:\x", r"C:\Windows\Temp\node_modules", r"C:\Program Files\app\node_modules", r"C:\Users\tester",
            r"C:\Users\other", r"C:\Users\tester\Desktop", r"C:\Users\tester\OneDrive - Firma", r"C:\Users\tester\.ssh\keys",
            r"C:\Users\tester\.claude", r"C:\Users\tester\.claude-work\projects", r"C:\Users\tester\.codex\worktrees",
            r"C:\Users\tester\AppData\Local\x", r"D:\p\.claude\worktrees", r"relative\node_modules", r"\\srv\share\a\b",
            r"C:\Users\tester\p\..\..\other\node_modules", r"C:\ProgramData\x\y",
        ] {
            assert!(protected_reason(Path::new(p), &h).is_some(), "{p} must be protected");
        }
        for p in [
            r"C:\Users\tester\projects\app\node_modules", r"C:\Users\tester\.codex\worktrees\a41f\app",
            r"D:\work\app\target", r"C:\Users\tester\AppData\Local\Temp\fixture\app\node_modules",
            r"D:\p\.claude\worktrees\fix-login",
        ] {
            assert!(protected_reason(Path::new(p), &h).is_none(), "{p} should pass the path rules");
        }
    }

    #[cfg(unix)]
    #[test]
    fn unix_paths() {
        let home = Path::new("/home/tester");
        let h = [home];
        for p in [
            "/", "/x", "/usr/lib/node_modules", "/etc/x/y", "/home/tester", "/home/other", "/Users/other",
            "/home/tester/Desktop", "/home/tester/.ssh/x", "/home/tester/.claude", "/home/tester/.codex/worktrees",
            "/home/tester/Library/Caches/x", "/var/folders/ab", "/Volumes/Disk", "/home/tester/p/../../x/node_modules",
            "/opt/homebrew/lib/node_modules",
        ] {
            assert!(protected_reason(Path::new(p), &h).is_some(), "{p} must be protected");
        }
        for p in [
            "/home/tester/projects/app/node_modules", "/home/tester/.codex/worktrees/a41f/app", "/srv/work/app/target",
            "/var/folders/ab/cd/T/fixture/app/node_modules", "/tmp/fixture/app/.next",
        ] {
            assert!(protected_reason(Path::new(p), &h).is_none(), "{p} should pass the path rules");
        }
    }
}
