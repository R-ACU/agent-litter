//! Agent copies: where agents put them, and the git facts that decide
//! whether a copy holds work that exists nowhere else.

use crate::git;
use crate::model::{Agent, CopyInfo};
use crate::paths::{key_parts, same_path};
use std::fs;
use std::path::{Path, PathBuf};

/// Folders in the home directory where agents keep their copies, and how
/// deep below them a copy sits at most.
pub fn home_locations(home: &Path) -> Vec<(PathBuf, Agent)> {
    vec![
        (home.join(".codex").join("worktrees"), Agent::Codex),
        (home.join(".cursor").join("worktrees"), Agent::Cursor),
        (home.join("conductor").join("workspaces"), Agent::Conductor),
        (home.join(".zeron").join("worktrees"), Agent::Zeron),
    ]
}

/// Max depth of a copy below its location (`~/.codex/worktrees/<id>/<repo>` is 2).
pub const MAX_DEPTH: usize = 3;

/// The agent location `path` lies in (strictly below), if any:
/// a home location, or a repo's `.claude/worktrees` (copy directly inside).
pub fn location_of(path: &Path, home: &Path) -> Option<Agent> {
    let parts = key_parts(path)?;
    for (loc, agent) in home_locations(home) {
        let Some(l) = key_parts(&loc) else { continue };
        if parts.len() > l.len() && parts.len() <= l.len() + MAX_DEPTH && parts[..l.len()] == l[..] {
            return Some(agent);
        }
    }
    let n = parts.len();
    if n >= 3 && parts[n - 2] == "worktrees" && parts[n - 3] == ".claude" {
        return Some(Agent::ClaudeCode);
    }
    None
}

/// Where the copy's git data lives.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GitLink {
    /// `.git` is a file pointing into another repo's `worktrees/` folder.
    Worktree { gitdir: PathBuf, common: PathBuf },
    /// `.git` is a folder: a full clone of its own.
    Clone { dotgit: PathBuf },
}

/// Reads the copy's `.git`. Err is a plain reason to keep it.
pub fn link_of(copy: &Path) -> Result<GitLink, String> {
    let dotgit = copy.join(".git");
    let md = fs::symlink_metadata(&dotgit).map_err(|_| "It has no git data, so it is not an agent copy.".to_string())?;
    if md.is_dir() {
        return Ok(GitLink::Clone { dotgit });
    }
    let text = fs::read_to_string(&dotgit).map_err(|_| "Could not read its git data.".to_string())?;
    let rel = text
        .lines()
        .find_map(|l| l.strip_prefix("gitdir:"))
        .map(str::trim)
        .ok_or_else(|| "Its git data is damaged, so agent-litter can't check it for unsaved work.".to_string())?;
    let gitdir = if Path::new(rel).is_absolute() { PathBuf::from(rel) } else { copy.join(rel) };
    if !gitdir.is_dir() {
        return Err("The project it was copied from is gone, so agent-litter can't check it for unsaved work.".into());
    }
    let common = match fs::read_to_string(gitdir.join("commondir")) {
        Ok(c) => {
            let c = c.trim();
            if Path::new(c).is_absolute() { PathBuf::from(c) } else { gitdir.join(c) }
        }
        Err(_) => gitdir.clone(),
    };
    Ok(GitLink::Worktree { gitdir, common })
}

/// True if `dir` is a linked git worktree (its `.git` file points into
/// another repo's `.git/worktrees/`), not a submodule or a normal repo.
pub fn is_linked_worktree(dir: &Path) -> bool {
    match link_of(dir) {
        Ok(GitLink::Worktree { gitdir, .. }) => {
            gitdir.parent().and_then(|p| p.file_name()).is_some_and(|n| n == "worktrees")
        }
        _ => false,
    }
}

/// True if this folder's own `.git` folder hosts other worktrees.
pub fn hosts_worktrees(dir: &Path) -> bool {
    fs::read_dir(dir.join(".git").join("worktrees")).is_ok_and(|mut r| r.next().is_some())
}

fn norm(p: &Path) -> PathBuf {
    // `gitdir`, `commondir` may contain `..`; canonicalize when possible.
    fs::canonicalize(p).map(|c| crate::paths::plain(&c)).unwrap_or_else(|_| p.to_path_buf())
}

/// Git facts for a copy. Err is a plain reason to keep it.
pub fn inspect(copy: &Path) -> Result<CopyInfo, String> {
    let link = link_of(copy)?;
    let mut info = CopyInfo::default();
    match &link {
        GitLink::Worktree { gitdir, common } => {
            let common = norm(common);
            if common.file_name().is_some_and(|n| n == ".git") {
                info.main_repo = common.parent().map(Path::to_path_buf);
            }
            info.locked = gitdir.join("locked").exists();
            info.registered = fs::read_to_string(gitdir.join("gitdir"))
                .ok()
                .map(|s| PathBuf::from(s.trim()))
                .is_some_and(|back| same_path(&norm(&back), &norm(&copy.join(".git"))));
        }
        GitLink::Clone { .. } => {}
    }

    let fail = |what: &str, e: Option<String>| {
        let detail = e.filter(|s| !s.is_empty()).map(|s| format!(" (git said: {})", first_line(&s))).unwrap_or_default();
        format!("Could not {what} with git, so it stays{detail}.")
    };
    let status = git::run(copy, &["status", "--porcelain=v2", "--branch", "-z", "--untracked-files=normal"])
        .ok_or_else(|| fail("check it", Some("git is not installed".into())))?;
    if !status.ok {
        return Err(fail("check it", Some(status.stderr)));
    }
    for rec in status.stdout.split('\0') {
        if let Some(b) = rec.strip_prefix("# branch.head ") {
            if b != "(detached)" {
                info.branch = Some(b.to_string());
            }
        } else if rec.starts_with("1 ") || rec.starts_with("2 ") || rec.starts_with("u ") || rec.starts_with("? ") {
            info.changed_files += 1;
        }
    }

    let has_head = git::ok(copy, &["rev-parse", "--verify", "-q", "HEAD"]).is_some();
    if has_head {
        let mut args: Vec<String> = ["rev-list", "--count", "HEAD", "--not", "--remotes", "--tags"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        if let Some(b) = &info.branch {
            args.push(format!("--exclude={b}"));
        }
        args.push("--branches".into());
        let refs: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = git::run(copy, &refs).ok_or_else(|| fail("count its commits", None))?;
        if !out.ok {
            return Err(fail("count its commits", Some(out.stderr)));
        }
        info.unique_commits = out.stdout.trim().parse().map_err(|_| fail("count its commits", None))?;
        info.last_commit = git::ok(copy, &["log", "-1", "--format=%ct"]).and_then(|s| s.trim().parse().ok());
    }
    Ok(info)
}

fn first_line(s: &str) -> &str {
    s.lines().next().unwrap_or("").trim()
}

/// Plain reason a copy must stay, from its git facts.
pub fn kept_reason(info: &CopyInfo) -> Option<String> {
    let mut parts = Vec::new();
    if info.changed_files > 0 {
        parts.push(plural(info.changed_files, "changed file", "changed files"));
    }
    if info.unique_commits > 0 {
        parts.push(plural(info.unique_commits, "commit", "commits"));
    }
    if !parts.is_empty() {
        let verb = if parts.len() == 1 && (info.changed_files == 1 || info.unique_commits == 1) && parts[0].starts_with("1 ") {
            "exists"
        } else {
            "exist"
        };
        return Some(format!("{} {verb} only here.", parts.join(" and ")));
    }
    if info.locked {
        return Some("Its agent locked it (git worktree lock).".into());
    }
    None
}

fn plural(n: u32, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

/// Removes a copy. Registered worktrees go through `git worktree remove`
/// (never forced) and `git worktree prune`; if git can't remove the folder,
/// it is deleted by `delete` and git's records are pruned. Returns Err with a
/// plain reason.
pub(crate) fn remove(copy: &Path, info: &CopyInfo, delete: &dyn Fn(&Path) -> Result<(), String>) -> Result<(), String> {
    if let (true, Some(main)) = (info.registered, info.main_repo.as_deref()) {
        if main.is_dir() {
            let out = git::run(main, &["worktree", "remove", &copy.to_string_lossy()]);
            if !copy.exists() {
                let _ = git::run(main, &["worktree", "prune"]);
                return Ok(());
            }
            // Only fall back to deleting it ourselves when git failed on the
            // file system (long paths, files in use); any other refusal stands.
            let msg = out.as_ref().map(|o| o.stderr.to_lowercase()).unwrap_or_default();
            let fs_trouble = ["permission denied", "too long", "not empty", "failed to delete", "unable to unlink", "invalid argument"]
                .iter()
                .any(|w| msg.contains(w));
            if !fs_trouble {
                let said = out.as_ref().map(|o| first_line(&o.stderr).to_string()).unwrap_or_else(|| "git did not run".into());
                return Err(format!("git would not remove it: {said}"));
            }
            delete(copy)?;
            let _ = git::run(main, &["worktree", "prune"]);
            return Ok(());
        }
    }
    delete(copy)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locations() {
        let home = if cfg!(windows) { PathBuf::from(r"C:\Users\tester") } else { PathBuf::from("/home/tester") };
        assert_eq!(location_of(&home.join(".codex/worktrees/a41f/tiny-crm"), &home), Some(Agent::Codex));
        assert_eq!(location_of(&home.join(".codex/worktrees"), &home), None);
        assert_eq!(location_of(&home.join(".cursor/worktrees/app/1"), &home), Some(Agent::Cursor));
        assert_eq!(location_of(&home.join("conductor/workspaces/app/paris"), &home), Some(Agent::Conductor));
        assert_eq!(location_of(&home.join("p/app/.claude/worktrees/fix"), &home), Some(Agent::ClaudeCode));
        assert_eq!(location_of(&home.join("p/app/.claude/worktrees/fix/sub"), &home), None);
        assert_eq!(location_of(&home.join("p/app"), &home), None);
        assert_eq!(location_of(&home.join(".codex/worktrees/a/b/c/d"), &home), None);
    }

    #[test]
    fn reasons() {
        let mut i = CopyInfo { changed_files: 7, ..CopyInfo::default() };
        assert_eq!(kept_reason(&i).as_deref(), Some("7 changed files exist only here."));
        i.unique_commits = 2;
        assert_eq!(kept_reason(&i).as_deref(), Some("7 changed files and 2 commits exist only here."));
        let one = CopyInfo { unique_commits: 1, ..CopyInfo::default() };
        assert_eq!(kept_reason(&one).as_deref(), Some("1 commit exists only here."));
        assert_eq!(kept_reason(&CopyInfo::default()), None);
    }
}
