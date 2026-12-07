//! Preview servers left running on local ports: find them, tie them to a
//! project, stop them by PID.

use crate::model::ServerInfo;
use crate::paths::{body_parts, same_or_inside, same_path};
use crate::procs::{ProcInfo, ProcSnapshot};
use std::collections::BTreeMap;
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// A listening socket: port, address, owning process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Listener {
    pub port: u16,
    pub address: String,
    pub pid: u32,
}

/// Local TCP listeners on loopback or all interfaces, one per (pid, port).
#[cfg(any(windows, target_os = "linux", target_os = "android"))]
pub fn listeners() -> Vec<Listener> {
    use netstat2::{get_sockets_info, AddressFamilyFlags, ProtocolFlags, ProtocolSocketInfo, TcpState};
    let Ok(socks) = get_sockets_info(AddressFamilyFlags::IPV4 | AddressFamilyFlags::IPV6, ProtocolFlags::TCP) else {
        return Vec::new();
    };
    let mut found = Vec::new();
    for s in socks {
        let ProtocolSocketInfo::Tcp(t) = s.protocol_socket_info else { continue };
        if t.state != TcpState::Listen {
            continue;
        }
        for pid in s.associated_pids {
            found.push((pid, t.local_port, t.local_addr));
        }
    }
    merge(found)
}

/// macOS: asks `lsof`, which ships with the system.
#[cfg(target_os = "macos")]
pub fn listeners() -> Vec<Listener> {
    let Ok(out) = std::process::Command::new("lsof")
        .args(["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return Vec::new();
    };
    merge(parse_lsof(&String::from_utf8_lossy(&out.stdout)))
}

#[cfg(not(any(windows, target_os = "linux", target_os = "android", target_os = "macos")))]
pub fn listeners() -> Vec<Listener> {
    Vec::new()
}

/// Parses `lsof -F pn` output into (pid, port, address).
#[cfg_attr(not(any(target_os = "macos", test)), allow(dead_code))]
fn parse_lsof(text: &str) -> Vec<(u32, u16, IpAddr)> {
    let mut out = Vec::new();
    let mut pid = None;
    for line in text.lines() {
        if let Some(p) = line.strip_prefix('p') {
            pid = p.trim().parse().ok();
        } else if let (Some(n), Some(pid)) = (line.strip_prefix('n'), pid) {
            let Some((host, port)) = n.rsplit_once(':') else { continue };
            let Ok(port) = port.parse::<u16>() else { continue };
            let host = host.trim_start_matches('[').trim_end_matches(']');
            let addr: IpAddr = match host {
                "*" => IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED),
                "localhost" => IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
                h => match h.parse() {
                    Ok(a) => a,
                    Err(_) => continue,
                },
            };
            out.push((pid, port, addr));
        }
    }
    out
}

/// Keeps loopback and all-interfaces listeners, one per (pid, port), IPv4 preferred.
fn merge(found: Vec<(u32, u16, IpAddr)>) -> Vec<Listener> {
    let mut out: BTreeMap<(u32, u16), Listener> = BTreeMap::new();
    for (pid, port, addr) in found {
        if !(addr.is_loopback() || addr.is_unspecified()) {
            continue;
        }
        let address = addr.to_string();
        out.entry((pid, port))
            .and_modify(|l| {
                if addr.is_ipv4() {
                    l.address = address.clone();
                }
            })
            .or_insert(Listener { port, address, pid });
    }
    out.into_values().collect()
}

const RUNTIMES: &[&str] = &[
    "node", "bun", "deno", "python", "python3", "pythonw", "py", "uvicorn", "gunicorn", "hypercorn", "flask", "ruby",
    "puma", "rails", "php", "hugo", "jekyll", "streamlit", "esbuild", "workerd",
];

/// Command-line words that mean the process is an agent, an editor or a
/// tool helper, never a project's preview server.
const NOT_A_PREVIEW: &[&str] = &[
    "claude", "codex", "cursor", "copilot", "anthropic", "windsurf", "@openai", "zeron", "language-server",
    "languageserver", "tsserver", "typingsinstaller", "eslint", "prettier", "mcp", "jupyter", "ipykernel", "vscode",
    "code-server", "extensionhost", "ollama", "lm-studio", "lmstudio", "opencode", "gemini", "aider", "devin",
    "playwright", "puppeteer", "devtools", "agent-litter",
];

const PROJECT_MARKERS: &[&str] = &[
    "package.json", "deno.json", "deno.jsonc", "pyproject.toml", "requirements.txt", "manage.py", "Cargo.toml",
    "Gemfile", "composer.json", "go.mod", "hugo.toml", "_config.yml", "index.html",
];

fn is_runtime(name: &str) -> bool {
    RUNTIMES.contains(&name) || (name.starts_with("python3.") && name.len() <= 10)
}

/// The process name alone is not enough: on Linux, Node renames its main
/// thread, so `/proc/<pid>/comm` says "MainThread" instead of "node". The
/// executable and the first command-line word are checked too.
fn runs_a_runtime(p: &ProcInfo) -> bool {
    let base = |path: &Path| {
        path.file_stem().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default()
    };
    is_runtime(&p.name)
        || p.exe.as_deref().is_some_and(|e| is_runtime(&base(e)))
        || p.cmd.first().is_some_and(|c| is_runtime(&base(Path::new(c))))
}

/// How a listening process is judged.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Judgement {
    pub safe: bool,
    pub kept_reason: Option<String>,
    /// Folder with the project marker (package.json, …).
    pub project_dir: Option<PathBuf>,
    /// Repo root above it, or the project folder.
    pub project_root: Option<PathBuf>,
}

/// Decides whether a listening process is a preview server and whether it
/// may be stopped. `None` means "not a preview server at all, don't list it".
pub fn judge(p: &ProcInfo, snap: &ProcSnapshot, home: &Path) -> Option<Judgement> {
    if p.pid == snap.self_pid || !runs_a_runtime(p) {
        return None;
    }
    let project = project_for(p, home);
    let (project_dir, project_root) = match &project {
        Some((d, r)) => (Some(d.clone()), Some(r.clone())),
        None => (None, None),
    };
    let haystack = {
        let mut s = p.cmd.join(" ").to_lowercase();
        if let Some(e) = &p.exe {
            s.push(' ');
            s.push_str(&e.to_string_lossy().to_lowercase());
        }
        s
    };
    let reason = if snap.lineage.contains(&p.pid) {
        Some("agent-litter was started from this program, so it keeps running.".to_string())
    } else if NOT_A_PREVIEW.iter().any(|w| haystack.contains(w)) {
        Some("It belongs to an AI agent, your editor or a helper tool, not to a project's preview.".to_string())
    } else if project.is_none() {
        Some("Could not tell which project this belongs to, so it keeps running.".to_string())
    } else {
        None
    };
    Some(Judgement { safe: reason.is_none(), kept_reason: reason, project_dir, project_root })
}

fn has_marker(d: &Path) -> bool {
    PROJECT_MARKERS.iter().any(|m| d.join(m).is_file())
}

/// Finds the project of a process: from its working folder, else from paths
/// on its command line. A path inside `node_modules` points to the folder above it.
pub fn project_for(p: &ProcInfo, home: &Path) -> Option<(PathBuf, PathBuf)> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(c) = &p.cwd {
        candidates.push(c.clone());
    }
    for a in p.cmd.iter().skip(1) {
        let a = a.trim_matches('"');
        let path = Path::new(a);
        if path.is_absolute() {
            candidates.push(path.to_path_buf());
        }
    }
    for c in candidates {
        let c = cut_at_node_modules(&c);
        let start = if c.is_file() { c.parent().map(Path::to_path_buf) } else { Some(c) };
        let Some(mut dir) = start else { continue };
        for _ in 0..5 {
            if same_path(&dir, home) || body_parts(&dir).is_none_or(|b| b.len() < 2) {
                break;
            }
            if has_marker(&dir) {
                // A repo root counts as the project only when it is close (not a big monorepo).
                let root = repo_root(&dir, home)
                    .filter(|r| depth_below(&dir, r).is_some_and(|d| d <= 2))
                    .unwrap_or_else(|| dir.clone());
                return Some((dir, root));
            }
            let Some(up) = dir.parent() else { break };
            dir = up.to_path_buf();
        }
    }
    None
}

fn cut_at_node_modules(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        if c.as_os_str().eq_ignore_ascii_case("node_modules") {
            return out;
        }
        out.push(c);
    }
    out
}

fn repo_root(dir: &Path, home: &Path) -> Option<PathBuf> {
    let mut d = Some(dir);
    for _ in 0..8 {
        let cur = d?;
        if same_path(cur, home) {
            return None;
        }
        if cur.join(".git").exists() {
            return Some(cur.to_path_buf());
        }
        d = cur.parent();
    }
    None
}

/// A preview server found on this machine.
#[derive(Clone, Debug)]
pub struct Found {
    pub info: ServerInfo,
    pub judgement: Judgement,
    pub restart: Option<String>,
}

fn short_command(p: &ProcInfo) -> String {
    let mut parts: Vec<String> = Vec::new();
    for (i, a) in p.cmd.iter().enumerate() {
        let path = Path::new(a.trim_matches('"'));
        let shown = if (i == 0 || path.is_absolute()) && path.components().count() > 1 {
            // Keep the meaningful tail: "vite/bin/vite.js" rather than the full path.
            let names: Vec<String> = path.iter().map(|c| c.to_string_lossy().into_owned()).collect();
            let keep = if i == 0 { 1 } else { 3.min(names.len()) };
            names[names.len() - keep..].join("/")
        } else {
            a.clone()
        };
        parts.push(shown);
    }
    let s = parts.join(" ");
    if s.chars().count() > 120 { format!("{}…", s.chars().take(119).collect::<String>()) } else { s }
}

/// All preview servers, judged. Non-preview listeners are left out.
pub fn find(snap: &ProcSnapshot, home: &Path) -> Vec<Found> {
    let mut out = Vec::new();
    for l in listeners() {
        let Some(p) = snap.procs.get(&l.pid) else { continue };
        let Some(j) = judge(p, snap, home) else { continue };
        let host = if l.address.contains(':') && l.address != "::" { format!("[{}]", l.address) } else { "localhost".into() };
        let restart = j.project_dir.as_deref().and_then(crate::detect::dev_command);
        out.push(Found {
            info: ServerInfo {
                port: l.port,
                pid: l.pid,
                address: l.address.clone(),
                url: format!("http://{host}:{}", l.port),
                process_name: p.name.clone(),
                command: short_command(p),
                started_at: p.start_time,
                memory_bytes: p.memory,
            },
            judgement: j,
            restart,
        });
    }
    out
}

/// Project folders with a running preview server (their packages and
/// build files stay while it runs).
pub fn busy_roots(found: &[Found]) -> Vec<PathBuf> {
    found.iter().filter_map(|f| f.judgement.project_root.clone()).collect()
}

/// How many levels `child` lies below `ancestor` (`None` if not below it).
pub fn depth_below(child: &Path, ancestor: &Path) -> Option<usize> {
    let (c, a) = (crate::paths::key_parts(child)?, crate::paths::key_parts(ancestor)?);
    (a.len() <= c.len() && a.iter().zip(&c).all(|(x, y)| x == y)).then(|| c.len() - a.len())
}

/// Does a running server need the packages or build files that belong to
/// `project` (the folder holding them)? True when the server runs in that
/// project or below it (a monorepo package two levels down at most).
pub fn in_busy_project(project: &Path, roots: &[PathBuf]) -> bool {
    roots.iter().any(|r| same_or_inside(project, r) || depth_below(r, project).is_some_and(|d| d <= 2))
}

/// Stops process `pid` if it still is the process the scan saw (same start
/// time). Unix: SIGTERM, then SIGKILL after 3 s. Windows: TerminateProcess.
pub fn stop_process(pid: u32, start: Option<i64>) -> Result<(), String> {
    use sysinfo::{Pid, ProcessRefreshKind, ProcessesToUpdate, System};
    let spid = Pid::from_u32(pid);
    let mut sys = System::new();
    let refresh = |sys: &mut System| {
        sys.refresh_processes_specifics(ProcessesToUpdate::Some(&[spid]), true, ProcessRefreshKind::nothing());
    };
    refresh(&mut sys);
    let Some(p) = sys.process(spid) else { return Err("It had already stopped.".into()) };
    if let Some(s) = start {
        if p.start_time() as i64 != s {
            return Err("A different program now uses that process number, so it was left alone.".into());
        }
    }
    #[cfg(unix)]
    let sent = p.kill_with(sysinfo::Signal::Term).unwrap_or_else(|| p.kill());
    #[cfg(not(unix))]
    let sent = p.kill();
    if !sent {
        return Err("The system did not let agent-litter stop it.".into());
    }
    let wait = |sys: &mut System, d: Duration| {
        let t = Instant::now();
        while t.elapsed() < d {
            refresh(sys);
            // A stopped child stays listed as a zombie until its parent
            // collects it; it no longer runs or holds the port.
            let gone = sys
                .process(spid)
                .is_none_or(|p| matches!(p.status(), sysinfo::ProcessStatus::Zombie | sysinfo::ProcessStatus::Dead));
            if gone {
                return true;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        false
    };
    if wait(&mut sys, Duration::from_secs(3)) {
        return Ok(());
    }
    if let Some(p) = sys.process(spid) {
        p.kill();
    }
    if wait(&mut sys, Duration::from_secs(3)) { Ok(()) } else { Err("It did not stop in time.".into()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn proc(name: &str, cmd: &[&str], cwd: Option<&Path>) -> ProcInfo {
        ProcInfo {
            pid: 999_999,
            name: name.into(),
            cmd: cmd.iter().map(|s| s.to_string()).collect(),
            cwd: cwd.map(Path::to_path_buf),
            ..ProcInfo::default()
        }
    }

    #[test]
    fn node_renamed_main_thread_still_counts() {
        assert!(runs_a_runtime(&proc("mainthread", &["/usr/bin/node", "server.js"], None)));
        assert!(runs_a_runtime(&proc("mainthread", &["node", "server.js"], None)));
        assert!(!runs_a_runtime(&proc("mainthread", &["/usr/bin/postgres"], None)));
    }

    #[test]
    fn judges_preview_servers() {
        let t = tempfile::tempdir().expect("tmp");
        let home = t.path().join("home");
        let proj = home.join("projects").join("linkbin");
        std::fs::create_dir_all(proj.join("node_modules").join("vite").join("bin")).expect("mk");
        std::fs::write(proj.join("package.json"), r#"{"scripts":{"dev":"vite"}}"#).expect("w");
        std::fs::create_dir_all(proj.join(".git")).expect("mk");
        let snap = ProcSnapshot::self_only();

        let vite = proc("node", &["node", "node_modules/vite/bin/vite.js"], Some(&proj));
        let j = judge(&vite, &snap, &home).expect("is a preview");
        assert!(j.safe, "{:?}", j.kept_reason);
        assert!(same_path(j.project_root.as_deref().expect("root"), &proj));

        // Project found from a node_modules path on the command line.
        let script = proj.join("node_modules").join("vite").join("bin").join("vite.js");
        let by_arg = proc("node", &["node", &script.to_string_lossy()], None);
        assert!(judge(&by_arg, &snap, &home).expect("preview").safe);

        // Agents and editors are never offered.
        let claude = proc("node", &["node", "/usr/lib/node_modules/@anthropic-ai/claude-code/cli.js"], Some(&proj));
        assert!(!judge(&claude, &snap, &home).expect("listed").safe);

        // Unknown project: kept.
        let lost = proc("node", &["node", "server.js"], Some(&home));
        assert!(!judge(&lost, &snap, &home).expect("listed").safe);

        // Not a dev runtime: not listed at all.
        assert!(judge(&proc("postgres", &["postgres"], Some(&proj)), &snap, &home).is_none());
    }

    #[test]
    fn reads_lsof() {
        let got = merge(parse_lsof("p501
f20
n127.0.0.1:3000
f21
n[::1]:3000
p777
n*:5173
p9
n192.168.1.5:22
"));
        assert_eq!(
            got,
            vec![
                Listener { port: 22, address: "192.168.1.5".into(), pid: 9 },
                Listener { port: 3000, address: "127.0.0.1".into(), pid: 501 },
                Listener { port: 5173, address: "0.0.0.0".into(), pid: 777 },
            ]
            .into_iter()
            .filter(|l| l.pid != 9)
            .collect::<Vec<_>>()
        );
    }

    #[cfg(windows)]
    #[test]
    fn shortens_commands() {
        let p = proc("node", &[r"C:\Program Files\nodejs\node.exe", r"D:\p\node_modules\vite\bin\vite.js", "--port", "5173"], None);
        let s = short_command(&p);
        assert!(s.starts_with("node.exe vite/bin/vite.js --port 5173") || s.contains("vite/bin/vite.js"), "{s}");
    }
}

#[cfg(test)]
mod busy_tests {
    use super::*;

    #[test]
    fn busy_projects_stay_local() {
        let root = if cfg!(windows) { PathBuf::from(r"D:\mono") } else { PathBuf::from("/mono") };
        let busy = vec![root.join("site").join("preview"), root.join("apps").join("web")];
        // The server's own project and a monorepo root right above a package.
        assert!(in_busy_project(&root.join("apps").join("web"), &busy));
        assert!(in_busy_project(&root, &busy));
        // Other projects in the same monorepo are not affected.
        assert!(!in_busy_project(&root.join("projects").join("apps").join("other"), &busy));
        assert!(!in_busy_project(&root.join("apps").join("api"), &busy));
    }
}
