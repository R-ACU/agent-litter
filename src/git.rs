//! Runs the `git` command line. Read-only calls set `GIT_OPTIONAL_LOCKS=0`
//! so `git status` never rewrites the index.

use std::path::Path;
use std::process::{Command, Stdio};

pub struct Out {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

pub fn run(dir: &Path, args: &[&str]) -> Option<Out> {
    let out = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(["-c", "core.quotepath=off", "-c", "color.ui=false"])
        .args(args)
        .env("GIT_OPTIONAL_LOCKS", "0")
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    Some(Out {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

/// stdout of a successful call, else `None`.
pub fn ok(dir: &Path, args: &[&str]) -> Option<String> {
    run(dir, args).filter(|o| o.ok).map(|o| o.stdout)
}

pub fn available() -> bool {
    Command::new("git").arg("--version").stdin(Stdio::null()).output().is_ok_and(|o| o.status.success())
}
