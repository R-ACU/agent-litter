//! Throwaway fixture trees. Everything lives in a fresh temp folder that is
//! removed at the end; no test ever points a deleting call anywhere else.

#![allow(dead_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

pub struct Fixture {
    pub tmp: tempfile::TempDir,
    pub home: PathBuf,
    pub projects: PathBuf,
    /// A folder outside every item that links point at. Must survive every clean.
    pub precious: PathBuf,
}

pub fn git(dir: &Path, args: &[&str], date: Option<&str>) -> String {
    let hooks = dir.join(".no-hooks-here");
    let mut c = Command::new("git");
    c.arg("-C")
        .arg(dir)
        .args(["-c", "user.name=Fixture Person", "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false"])
        .arg("-c")
        .arg(format!("core.hooksPath={}", hooks.display()))
        .args(["-c", "init.defaultBranch=main", "-c", "core.autocrlf=false"])
        .args(args)
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null());
    if let Some(d) = date {
        c.env("GIT_AUTHOR_DATE", d).env("GIT_COMMITTER_DATE", d);
    }
    let out = c.output().expect("git runs");
    assert!(out.status.success(), "git {:?} in {} failed: {}", args, dir.display(), String::from_utf8_lossy(&out.stderr));
    String::from_utf8_lossy(&out.stdout).into_owned()
}

pub fn write(p: &Path, text: &str) {
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, text).expect("write");
}

/// A file of `n` bytes.
pub fn blob(p: &Path, n: usize) {
    fs::create_dir_all(p.parent().expect("parent")).expect("mkdir");
    fs::write(p, vec![b'x'; n]).expect("write");
}

pub fn commit_all(dir: &Path, msg: &str, date: Option<&str>) {
    git(dir, &["add", "-A"], None);
    git(dir, &["commit", "-q", "-m", msg], date);
}

pub fn new_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("mkdir");
    git(dir, &["init", "-q"], None);
}

/// Creates a directory link (symlink on Unix, junction on Windows). False if the OS refuses.
pub fn dir_link(link: &Path, target: &Path) -> bool {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).is_ok()
    }
    #[cfg(windows)]
    {
        if std::os::windows::fs::symlink_dir(target, link).is_ok() {
            return true;
        }
        Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }
}

impl Fixture {
    pub fn new() -> Fixture {
        let tmp = tempfile::Builder::new().prefix("agent-litter-selftest-").tempdir().expect("tmp");
        // The scan reports real paths (macOS: /var is /private/var; Windows CI: 8.3 short names).
        let root = agent_litter::paths::plain(&std::fs::canonicalize(tmp.path()).expect("canonical temp dir"));
        let home = root.join("home");
        let projects = home.join("projects");
        let precious = root.join("precious");
        fs::create_dir_all(&projects).expect("mkdir");
        write(&precious.join("keep-me.txt"), "must survive");
        Fixture { tmp, home, projects, precious }
    }

    pub fn root(&self) -> PathBuf {
        agent_litter::paths::plain(&std::fs::canonicalize(self.tmp.path()).expect("canonical temp dir"))
    }

    /// linkbin: npm project in git with three Claude Code worktrees
    /// (clean, dirty, ahead).
    pub fn linkbin(&self) -> PathBuf {
        let p = self.projects.join("linkbin");
        new_repo(&p);
        write(&p.join("package.json"), r#"{"name":"linkbin","scripts":{"dev":"vite","build":"vite build"}}"#);
        write(&p.join("package-lock.json"), "{}");
        write(&p.join(".gitignore"), "node_modules\ndist\n.claude\n");
        write(&p.join("README.md"), "# linkbin");
        write(&p.join("src/main.js"), "console.log('hi')");
        commit_all(&p, "first version", None);
        blob(&p.join("node_modules/left-pad/index.js"), 30_000);
        blob(&p.join("node_modules/left-pad/package.json"), 2_000);
        // Nested node_modules is part of the outer one, not an item of its own.
        blob(&p.join("node_modules/a/node_modules/b/index.js"), 10_000);
        blob(&p.join("dist/index.html"), 4_000);

        let wt = p.join(".claude").join("worktrees");
        fs::create_dir_all(&wt).expect("mkdir");
        git(&p, &["worktree", "add", "-q", "-b", "fix-login", &wt.join("fix-login").to_string_lossy()], None);
        blob(&wt.join("fix-login/node_modules/x/index.js"), 50_000);
        git(&p, &["worktree", "add", "-q", "-b", "dirty", &wt.join("dirty").to_string_lossy()], None);
        write(&wt.join("dirty/src/new-idea.js"), "unsaved work");
        blob(&wt.join("dirty/node_modules/y/index.js"), 20_000);
        git(&p, &["worktree", "add", "-q", "-b", "ahead", &wt.join("ahead").to_string_lossy()], None);
        write(&wt.join("ahead/src/feature.js"), "committed only here");
        commit_all(&wt.join("ahead"), "feature only in the copy", None);
        p
    }

    /// tiny-crm: Rust project with a target folder and a Codex worktree in ~/.codex.
    pub fn tiny_crm(&self) -> (PathBuf, PathBuf) {
        let p = self.projects.join("tiny-crm");
        new_repo(&p);
        write(&p.join("Cargo.toml"), "[package]\nname = \"tiny-crm\"\nversion = \"0.1.0\"\n");
        write(&p.join("src/main.rs"), "fn main() {}");
        write(&p.join(".gitignore"), "target\n");
        commit_all(&p, "crm in rust", None);
        write(&p.join("target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55");
        blob(&p.join("target/debug/tiny-crm.bin"), 80_000);
        let codex = self.home.join(".codex").join("worktrees").join("a41f").join("tiny-crm");
        fs::create_dir_all(codex.parent().expect("parent")).expect("mkdir");
        git(&p, &["worktree", "add", "-q", "--detach", &codex.to_string_lossy()], None);
        (p, codex)
    }

    /// pdf-chat: Python project with a venv and caches, not in git.
    pub fn pdf_chat(&self) -> PathBuf {
        let p = self.projects.join("pdf-chat");
        write(&p.join("pyproject.toml"), "[project]\nname = \"pdf-chat\"\n");
        write(&p.join("uv.lock"), "");
        write(&p.join(".venv/pyvenv.cfg"), "home = /usr/bin");
        blob(&p.join(".venv/lib/site-packages/openai/__init__.py"), 40_000);
        blob(&p.join("app/__pycache__/main.cpython-312.pyc"), 3_000);
        p
    }

    /// Folders that look like items but are not.
    pub fn lookalikes(&self) {
        // "target" with no Cargo project around it.
        blob(&self.projects.join("notes/target/plan.txt"), 1_000);
        // "build" whose package.json has no build script making it.
        write(&self.projects.join("site/package.json"), r#"{"scripts":{"start":"node server.js"}}"#);
        blob(&self.projects.join("site/build/handmade.txt"), 1_000);
        // "node_modules" with no package.json next to it.
        blob(&self.projects.join("loose/node_modules/x.js"), 1_000);
    }
}
