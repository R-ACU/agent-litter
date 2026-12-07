//! A snapshot of running processes: what they run and where they work.
//! The guard uses it so nothing a running program needs gets deleted.

use crate::paths::{plain, same_or_inside};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use sysinfo::{ProcessRefreshKind, ProcessesToUpdate, System, UpdateKind};

#[derive(Clone, Debug, Default)]
pub struct ProcInfo {
    pub pid: u32,
    pub parent: Option<u32>,
    /// Lowercase name without `.exe`.
    pub name: String,
    pub exe: Option<PathBuf>,
    pub cwd: Option<PathBuf>,
    pub cmd: Vec<String>,
    pub memory: u64,
    /// Unix seconds.
    pub start_time: Option<i64>,
}

#[derive(Clone, Debug, Default)]
pub struct ProcSnapshot {
    pub procs: HashMap<u32, ProcInfo>,
    pub self_pid: u32,
    pub self_exe: Option<PathBuf>,
    pub self_cwd: Option<PathBuf>,
    /// This process and every process above it (the shell, the agent, the terminal).
    pub lineage: HashSet<u32>,
}

pub fn clean_name(n: &str) -> String {
    let n = n.to_lowercase();
    n.strip_suffix(".exe").map(str::to_string).unwrap_or(n)
}

impl ProcSnapshot {
    /// Reads all processes the current user may see.
    pub fn capture() -> ProcSnapshot {
        let mut sys = System::new();
        sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing()
                .with_exe(UpdateKind::Always)
                .with_cwd(UpdateKind::Always)
                .with_cmd(UpdateKind::Always)
                .with_memory(),
        );
        let procs: HashMap<u32, ProcInfo> = sys
            .processes()
            .iter()
            .map(|(pid, p)| {
                let st = p.start_time();
                (
                    pid.as_u32(),
                    ProcInfo {
                        pid: pid.as_u32(),
                        parent: p.parent().map(|x| x.as_u32()),
                        name: clean_name(&p.name().to_string_lossy()),
                        exe: p.exe().filter(|e| e.is_absolute()).map(plain),
                        cwd: p.cwd().filter(|c| c.is_absolute()).map(plain),
                        cmd: p.cmd().iter().map(|a| a.to_string_lossy().into_owned()).collect(),
                        memory: p.memory(),
                        start_time: (st > 0).then_some(st as i64),
                    },
                )
            })
            .collect();
        let mut snap = ProcSnapshot { procs, ..ProcSnapshot::self_only() };
        snap.fill_lineage();
        snap
    }

    /// Knows only about this process (for tests and offline checks).
    pub fn self_only() -> ProcSnapshot {
        let self_pid = std::process::id();
        let mut lineage = HashSet::new();
        lineage.insert(self_pid);
        ProcSnapshot {
            procs: HashMap::new(),
            self_pid,
            self_exe: std::env::current_exe().ok().map(|p| plain(&p)),
            self_cwd: std::env::current_dir().ok().map(|p| plain(&p)),
            lineage,
        }
    }

    fn fill_lineage(&mut self) {
        let mut pid = self.self_pid;
        for _ in 0..64 {
            self.lineage.insert(pid);
            match self.procs.get(&pid).and_then(|p| p.parent) {
                Some(pp) if pp != pid && !self.lineage.contains(&pp) => pid = pp,
                _ => break,
            }
        }
    }

    /// Plain reason if a running program needs `dir`: it runs from there or works inside it.
    pub fn user_of(&self, dir: &Path) -> Option<String> {
        if let Some(e) = &self.self_exe {
            if same_or_inside(e, dir) {
                return Some("agent-litter itself runs from here.".into());
            }
        }
        if let Some(c) = &self.self_cwd {
            if same_or_inside(c, dir) {
                return Some("You started agent-litter from inside this folder.".into());
            }
        }
        let mut hits: Vec<&ProcInfo> = self
            .procs
            .values()
            .filter(|p| p.pid != self.self_pid)
            .filter(|p| {
                p.exe.as_deref().is_some_and(|e| same_or_inside(e, dir))
                    || p.cwd.as_deref().is_some_and(|c| same_or_inside(c, dir))
            })
            .collect();
        hits.sort_by_key(|p| p.pid);
        let p = hits.first()?;
        let runs = p.exe.as_deref().is_some_and(|e| same_or_inside(e, dir));
        Some(if runs {
            format!("A running program ({}, process {}) starts from here.", p.name, p.pid)
        } else {
            format!("A running program ({}, process {}) is working inside this folder.", p.name, p.pid)
        })
    }
}
