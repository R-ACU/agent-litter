//! `agent-litter` command line: a plain front end over the engine.

use agent_litter::{fmt, CleanOptions, CleanProgress, CleanReport, CleanResult, GraveOptions, Item, Outcome, Progress, ScanOptions, ScanResult};
use agent_litter::{Category, Kind};
use clap::{Args, Parser, Subcommand};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

#[derive(Parser)]
#[command(
    name = "agent-litter",
    version,
    about = "Finds what AI coding agents leave on your disk, explains it, and cleans it safely.",
    long_about = "Finds what AI coding agents (Claude Code, Codex, Cursor, ...) and fast vibe coding leave on your disk: \
agent copies, downloaded packages, build output and forgotten preview servers. It explains every find in plain words \
and only deletes what comes back by itself. Nothing is deleted unless you say --yes."
)]
struct Cli {
    #[command(flatten)]
    global: Global,
    #[command(subcommand)]
    cmd: Option<Cmd>,
}

#[derive(Args)]
struct Global {
    /// Folder to scan (repeat for more). Default: your home folder, and on Windows every other fixed drive. Also read from AGENT_LITTER_ROOTS.
    #[arg(long = "root", global = true, value_name = "PATH")]
    roots: Vec<PathBuf>,
    /// Don't look in the agents' own copy folders (~/.codex/worktrees, ...).
    #[arg(long, global = true)]
    no_agent_dirs: bool,
    /// Worker threads for the scan.
    #[arg(long, global = true, value_name = "N")]
    threads: Option<usize>,
    /// Use another folder as home (for tests).
    #[arg(long, global = true, hide = true, value_name = "PATH")]
    home: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Cmd {
    /// Look for litter and show what was found (deletes nothing).
    Scan {
        /// Print JSON (see JSON.md).
        #[arg(long)]
        json: bool,
        /// List every item, not just the biggest per group.
        #[arg(long)]
        all: bool,
        /// Skip the check for running preview servers.
        #[arg(long)]
        no_servers: bool,
    },
    /// Show what would be deleted, or delete it with --yes.
    Clean {
        /// Only show what would happen (the default).
        #[arg(long, conflicts_with = "yes")]
        dry_run: bool,
        /// Really delete (and stop servers if asked for).
        #[arg(long)]
        yes: bool,
        /// Groups to clean: copies, packages, builds, running. Default: copies, packages, builds.
        #[arg(long, value_delimiter = ',', value_name = "GROUPS")]
        only: Vec<String>,
        /// Exactly these item ids (from scan --json).
        #[arg(long, value_delimiter = ',', value_name = "IDS")]
        ids: Vec<String>,
        /// Also take things you used in the last 7 days (they are not picked by default).
        #[arg(long)]
        include_recent: bool,
        /// Print JSON (see JSON.md).
        #[arg(long)]
        json: bool,
    },
    /// Projects nobody touched for a while. Not public yet: ships in a later update.
    #[command(hide = true)]
    Graveyard {
        /// Print JSON (see JSON.md).
        #[arg(long)]
        json: bool,
        /// Days without activity after which a project counts as dead.
        #[arg(long, default_value_t = 30)]
        days: u32,
    },
    /// Stop the preview server on a port.
    Stop {
        port: u16,
        /// Stop without asking.
        #[arg(long)]
        yes: bool,
        /// Print JSON (see JSON.md).
        #[arg(long)]
        json: bool,
    },
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut opts = ScanOptions::for_home();
    if let Some(h) = &cli.global.home {
        opts.home = h.clone();
    }
    opts.roots = cli.global.roots.clone();
    if opts.roots.is_empty() {
        if let Some(v) = std::env::var_os("AGENT_LITTER_ROOTS") {
            opts.roots = std::env::split_paths(&v).filter(|p| !p.as_os_str().is_empty()).collect();
        }
    }
    if opts.roots.is_empty() {
        opts.roots = agent_litter::scan::default_roots(&opts.home);
    }
    opts.agent_locations = !cli.global.no_agent_dirs;
    opts.threads = cli.global.threads;
    let Some(cmd) = cli.cmd else {
        // No command: the full-screen interface, when there is a screen to draw on.
        if std::io::stdout().is_terminal() && std::io::stdin().is_terminal() {
            return match agent_litter::tui::run(opts) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("agent-litter could not run its screen: {e}");
                    ExitCode::from(1)
                }
            };
        }
        let scan = run_scan(&opts);
        print_scan(&scan, false);
        return ExitCode::SUCCESS;
    };
    if !agent_litter::git_available() {
        eprintln!("Note: git was not found. Agent copies are kept and the graveyard stays empty until git is installed.");
    }
    match cmd {
        Cmd::Scan { json, all, no_servers } => {
            opts.servers = !no_servers;
            let scan = run_scan(&opts);
            if json {
                print_json(&scan);
            } else {
                print_scan(&scan, all);
            }
            ExitCode::SUCCESS
        }
        Cmd::Clean { dry_run: _, yes, only, ids, include_recent, json } => cmd_clean(opts, yes, &only, ids, include_recent, json),
        Cmd::Graveyard { json, days } => {
            opts.servers = false;
            let scan = run_scan(&opts);
            let g = agent_litter::graveyard(&scan, &GraveOptions { days, now: None });
            if json {
                print_json(&g);
            } else {
                print_graveyard(&g, &scan);
            }
            ExitCode::SUCCESS
        }
        Cmd::Stop { port, yes, json } => cmd_stop(opts, port, yes, json),
    }
}

fn print_json<T: serde::Serialize>(v: &T) {
    match serde_json::to_string_pretty(v) {
        Ok(s) => println!("{s}"),
        Err(e) => eprintln!("Could not write JSON: {e}"),
    }
}

/// Runs a scan with a live counter on stderr when it is a terminal.
fn run_scan(opts: &ScanOptions) -> ScanResult {
    let progress = Progress::new();
    let live = std::io::stderr().is_terminal();
    let stop = AtomicBool::new(false);
    std::thread::scope(|s| {
        if live {
            s.spawn(|| {
                while !stop.load(Ordering::Relaxed) {
                    std::thread::sleep(Duration::from_millis(120));
                    let p = progress.snapshot();
                    let mut err = std::io::stderr();
                    let _ = write!(err, "\r\x1b[2KChecked {} folders, found {}...", thousands(p.folders_checked), fmt::bytes(p.bytes_found));
                    let _ = err.flush();
                }
                let _ = write!(std::io::stderr(), "\r\x1b[2K");
            });
        }
        let r = agent_litter::scan(opts, &progress);
        stop.store(true, Ordering::Relaxed);
        r
    })
}

fn thousands(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn kind_word(i: &Item) -> String {
    match (i.kind, i.agent) {
        (Kind::AgentCopy, Some(a)) => format!("{} copy", a.name()),
        _ => i.label.clone(),
    }
}

fn item_lines(i: &Item, now: i64) -> String {
    let mut meta = Vec::new();
    if let Some(p) = &i.project {
        meta.push(p.name.clone());
    }
    meta.push(kind_word(i));
    if let Some(s) = &i.server {
        meta.push(format!("port {}", s.port));
        meta.push(format!("{} memory", fmt::bytes(s.memory_bytes)));
    }
    if let Some(t) = i.last_used {
        let word = if i.kind == Kind::DevServer { "started" } else { "last used" };
        meta.push(format!("{word} {}", fmt::ago(t, now)));
    }
    let size = if i.kind == Kind::DevServer { String::new() } else { fmt::bytes(i.size_bytes) };
    let mut s = format!("  {size:>8}  {}\n            {}", i.display_path, meta.join(" · "));
    if let Some(r) = &i.kept_reason {
        s.push_str(&format!("\n            kept: {r}"));
    } else if let Some(h) = &i.hint {
        s.push_str(&format!("\n            not picked: {h}"));
    }
    s
}

fn print_scan(scan: &ScanResult, all: bool) {
    let sm = &scan.summary;
    let t = &sm.totals;
    println!(
        "Checked {} folders in {:.1} s{}.\n",
        thousands(sm.folders_checked),
        sm.duration_ms as f64 / 1000.0,
        if sm.cancelled { " (stopped early)" } else { "" }
    );
    println!("  {} found. {} is safe to clean.\n", fmt::bytes(sm.found_bytes), fmt::bytes(sm.safe_bytes));
    let row = |c: Category, bytes: u64, text: String| println!("  {:<21} {:>8}   {text}", c.title(), fmt::bytes(bytes));
    let kept = |n: u64| if n > 0 { format!(", {n} kept") } else { String::new() };
    row(Category::Copies, t.copies.bytes, format!("{} copies{}", t.copies.count, kept(t.copies.kept_count)));
    row(Category::Packages, t.packages.bytes, format!("{} folders{}", t.packages.count, kept(t.packages.kept_count)));
    row(Category::Builds, t.builds.bytes, format!("{} folders{}", t.builds.count, kept(t.builds.kept_count)));
    println!(
        "  {:<21} {:>8}   {} preview servers, {} memory",
        Category::Running.title(),
        "",
        t.running.count,
        fmt::bytes(t.running.memory_bytes)
    );
    for d in &scan.disks {
        println!(
            "\n  Disk {}: {} free of {}",
            d.mount.display(),
            fmt::bytes(d.available_bytes),
            fmt::bytes(d.total_bytes)
        );
    }
    let limit = if all { usize::MAX } else { 10 };
    for c in Category::ALL {
        let items: Vec<&Item> = scan.items.iter().filter(|i| i.category == c).collect();
        if items.is_empty() {
            continue;
        }
        println!("\n{}", c.title());
        for i in items.iter().take(limit) {
            println!("{}", item_lines(i, scan.scanned_at));
        }
        if items.len() > limit {
            println!("  ... and {} more (use --all to see them)", items.len() - limit);
        }
    }
    println!("\nNothing was deleted. To see exactly what would go: agent-litter clean");
}

fn categories(only: &[String]) -> Result<Option<Vec<Category>>, String> {
    if only.is_empty() {
        return Ok(None);
    }
    only.iter()
        .map(|s| Category::parse(s).ok_or_else(|| format!("Unknown group \"{s}\". Use copies, packages, builds or running.")))
        .collect::<Result<Vec<_>, _>>()
        .map(Some)
}

fn cmd_clean(mut opts: ScanOptions, yes: bool, only: &[String], ids: Vec<String>, include_recent: bool, json: bool) -> ExitCode {
    let cats = match categories(only) {
        Ok(c) => c,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(1);
        }
    };
    let wants_servers = !ids.is_empty() || cats.as_ref().is_some_and(|c| c.contains(&Category::Running));
    opts.servers = wants_servers;
    let scan = run_scan(&opts);
    let copts = CleanOptions { dry_run: !yes, ids: (!ids.is_empty()).then_some(ids), categories: cats, include_recent };
    let report = agent_litter::clean(&scan, &copts, &CleanProgress::new());
    if json {
        print_json(&report);
    } else {
        print_clean(&report, only);
    }
    if report.failed > 0 { ExitCode::from(2) } else { ExitCode::SUCCESS }
}

fn result_line(r: &CleanResult) -> String {
    let path = r.display_path.clone().unwrap_or_else(|| r.id.clone());
    let size = if r.kind == Some(Kind::DevServer) || r.size_bytes == 0 { String::new() } else { fmt::bytes(r.size_bytes) };
    let mut s = format!("  {size:>8}  {path}");
    if let Some(m) = &r.message {
        s.push_str(&format!("\n            {m}"));
    }
    s
}

fn print_clean(r: &CleanReport, only: &[String]) {
    let group = |o: &[Outcome]| r.results.iter().filter(|x| o.contains(&x.outcome)).collect::<Vec<_>>();
    if r.dry_run {
        let would = group(&[Outcome::WouldDelete, Outcome::WouldStop]);
        println!("Dry run: nothing was deleted.\n");
        if would.is_empty() {
            println!("Nothing to clean.");
        } else {
            println!("Would clean {} items, {}:", would.len(), fmt::bytes(r.planned_bytes));
            for x in &would {
                println!("{}", result_line(x));
            }
        }
    } else {
        let done = group(&[Outcome::Deleted, Outcome::Stopped]);
        println!("Cleaned {} items and freed {}.", done.len(), fmt::bytes(r.freed_bytes));
        for x in &done {
            println!("{}", result_line(x));
        }
    }
    let failed = group(&[Outcome::Failed]);
    if !failed.is_empty() {
        println!("\nCould not clean:");
        for x in &failed {
            println!("{}", result_line(x));
        }
    }
    let skipped = group(&[Outcome::Skipped]);
    if !skipped.is_empty() {
        println!("\nKept ({}):", skipped.len());
        for x in &skipped {
            println!("{}", result_line(x));
        }
    }
    if r.dry_run && r.results.iter().any(|x| matches!(x.outcome, Outcome::WouldDelete | Outcome::WouldStop)) {
        let filter = if only.is_empty() { String::new() } else { format!(" --only {}", only.join(",")) };
        println!("\nTo really delete these, run: agent-litter clean --yes{filter}");
    }
}

fn cmd_stop(mut opts: ScanOptions, port: u16, yes: bool, json: bool) -> ExitCode {
    opts.files = false;
    opts.servers = true;
    let scan = run_scan(&opts);
    let check = agent_litter::stop_port(&scan, port, true);
    if check.outcome != Outcome::WouldStop {
        if json {
            print_json(&check);
        } else {
            println!("{}", check.message.unwrap_or_else(|| "Nothing to stop.".into()));
        }
        return ExitCode::from(1);
    }
    let item = scan.item(&check.id);
    if !yes {
        if !std::io::stdin().is_terminal() {
            eprintln!("Add --yes to stop it without asking.");
            return ExitCode::from(1);
        }
        let what = item
            .map(|i| {
                let s = i.server.as_ref();
                format!(
                    "{} (process {}) for {} on port {port}",
                    s.map_or("?".into(), |s| s.process_name.clone()),
                    s.map_or(0, |s| s.pid),
                    i.project.as_ref().map_or("an unknown project".into(), |p| p.name.clone())
                )
            })
            .unwrap_or_default();
        print!("Stop {what}? [y/N] ");
        let _ = std::io::stdout().flush();
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
        if !matches!(line.trim(), "y" | "Y" | "yes") {
            println!("Left it running.");
            return ExitCode::SUCCESS;
        }
    }
    let r = agent_litter::stop_port(&scan, port, false);
    let ok = r.outcome == Outcome::Stopped;
    if json {
        print_json(&r);
    } else if ok {
        let again = item.and_then(|i| i.restore_command.clone()).unwrap_or_default();
        println!("Stopped the server on port {port}. Start it again any time with {again}.");
    } else {
        println!("Could not stop it: {}", r.message.unwrap_or_default());
    }
    if ok { ExitCode::SUCCESS } else { ExitCode::from(2) }
}

fn print_graveyard(g: &agent_litter::Graveyard, scan: &ScanResult) {
    if g.graves.is_empty() {
        println!("No dead projects. Everything was touched in the last {} days.", g.days);
        return;
    }
    println!(
        "{} projects nobody touched for {}+ days. Together they still hold {} that comes back.\n",
        g.graves.len(),
        g.days,
        fmt::bytes(g.comes_back_bytes)
    );
    for gr in &g.graves {
        let span = match (gr.born, gr.last_commit) {
            (Some(b), Some(l)) => format!("{} - {} ({} days)", fmt::date(b), fmt::date(l), gr.lifespan_days.unwrap_or(0)),
            _ => format!("last touched {}", fmt::date(gr.last_touched)),
        };
        println!("  {}  {}", gr.name, span);
        println!("    {}", gr.display_path);
        if let Some(w) = &gr.last_words {
            println!("    Last words: \"{w}\"");
        }
        println!("    {}", gr.cause.text);
        if gr.comes_back_bytes > 0 {
            println!(
                "    Still on disk: {} that comes back (packages {}, build files {}, copies {}). The code itself is {}.",
                fmt::bytes(gr.comes_back_bytes),
                fmt::bytes(gr.packages_bytes),
                fmt::bytes(gr.builds_bytes),
                fmt::bytes(gr.copies_bytes),
                fmt::bytes(gr.code_bytes)
            );
        }
        println!();
    }
    let _ = scan;
    if g.not_yours > 0 {
        println!("({} cloned projects with no commits of yours were left out.)", g.not_yours);
    }
}
