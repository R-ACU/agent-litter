//! Renders every screen with ratatui's TestBackend on a made-up demo
//! machine, checks what is on screen, tests mouse hits, and writes
//! each frame to `target/ui-snapshots/*.json` (turned into PNGs by
//! `scripts/snapshots.mjs`). Nothing here touches the disk besides that.

use super::app::{Act, App, CleanRun, Hit, Open, Check, Screen};
use super::view;
use crate::clean::CleanProgress;
use crate::model::*;
use crate::scan::ScanOptions;
use ratatui::backend::TestBackend;
use ratatui::buffer::Buffer;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use ratatui::style::{Color, Modifier};
use ratatui::Terminal;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const NOW: i64 = 1_796_674_641;
const GB: f64 = 1_073_741_824.0;

fn home() -> PathBuf {
    if cfg!(windows) { PathBuf::from(r"C:\Users\kim") } else { PathBuf::from("/Users/kim") }
}

fn proj_loc(p: &str) -> PathBuf {
    let h = home();
    match p {
        "saas-starter-main" => h.join("Downloads").join(p),
        "landing-v2" => h.join("Desktop").join(p),
        "snake-ai" => h.join("Documents").join("GitHub").join("old").join("2025").join(p),
        _ => h.join("projects").join(p),
    }
}

fn days(p: &str) -> i64 {
    match p {
        "habit-buddy" => 1,
        "portfolio-v4" => 2,
        "chat-ui" => 14,
        "linkbin" => 21,
        "focus-timer" => 35,
        "todo-agent" => 42,
        "ai-resume" => 50,
        "budget-bot" => 56,
        "weather-ai" => 88,
        "pixelpal" => 99,
        "pdf-chat" => 116,
        "recipe-gpt" => 149,
        "quizzy" => 151,
        "tiny-crm" => 165,
        "coin-dash" => 201,
        "saas-kit" => 203,
        "mood-log" => 214,
        "landing-v2" => 291,
        _ => 320,
    }
}

#[allow(clippy::too_many_arguments)]
fn item(kind: Kind, path: PathBuf, gb: f64, proj: &str, used_days: i64, safe: bool, reason: Option<&str>, agent: Option<Agent>) -> Item {
    let pp = proj_loc(proj);
    let recent = used_days <= 7;
    let (what, back, restore) = match kind {
        Kind::NodeModules => (format!("Packages {proj} downloaded from the internet (npm)."), format!("Nothing is lost. It comes back when you run npm install in {proj}."), Some("npm install")),
        Kind::PythonVenv => (format!("A private Python setup with the packages {proj} downloaded."), format!("Nothing is lost. It comes back when you run pip install in {proj}."), Some("pip install")),
        Kind::AgentCopy => (format!("A full copy of {proj} that {} made so it could work on the side.", agent.map_or("an agent", Agent::name)), format!("It does not come back, and it does not need to: every commit in it is also in {proj}."), None),
        Kind::CargoTarget => (format!("Rust build files for {proj}."), "Nothing is lost. It comes back the next time you run cargo build.".into(), Some("cargo build")),
        _ => (format!("Build files for {proj}."), "Nothing is lost. It comes back the next time you build.".into(), Some("npm run build")),
    };
    let id = kind.id_for(&path);
    Item {
        id,
        category: kind.category(),
        kind,
        label: kind.label().into(),
        display_path: crate::paths::display_path(&path, &home()),
        path,
        size_bytes: (gb * GB) as u64,
        files: (gb * 11_200.0) as u64,
        project: Some(Project { name: proj.into(), display_path: crate::paths::display_path(&pp, &home()), path: pp }),
        last_used: Some(NOW - used_days * 86_400 - 3600),
        what,
        comes_back: back,
        restore_command: restore.map(String::from),
        safe,
        kept_reason: reason.map(String::from),
        recent,
        preselect: safe && !recent,
        hint: recent.then(|| "You used this this week.".into()),
        excludes: Vec::new(),
        agent,
        inside: None,
        copy: (kind == Kind::AgentCopy).then(CopyInfo::default),
        server: None,
    }
}

/// A made-up machine with typical vibe-coding leftovers (used for screenshots).
pub fn demo_items() -> Vec<Item> {
    let h = home();
    let mut v = Vec::new();
    let copies: [(&str, &str, &str, f64); 21] = [
        ("linkbin", "Claude Code", "fix-login", 4.2), ("tiny-crm", "Codex", "a41f", 3.6), ("recipe-gpt", "Claude Code", "search", 2.8),
        ("coin-dash", "Codex", "9c02", 2.1), ("linkbin", "Claude Code", "dark-mode", 1.9), ("saas-kit", "Cursor", "1", 1.8),
        ("pdf-chat", "Codex", "17be", 1.7), ("focus-timer", "Codex", "3d9a", 1.6), ("invoice-gen", "Claude Code", "pdf-export", 1.5),
        ("weather-ai", "Claude Code", "new-api", 1.4), ("mood-log", "Cursor", "1", 1.2), ("tiny-crm", "Claude Code", "ui-polish", 1.1),
        ("quizzy", "Claude Code", "timer", 1.0), ("pixelpal", "Codex", "5e71", 0.9), ("linkbin", "Codex", "b210", 0.9),
        ("chat-ui", "Cursor", "3", 0.9), ("ai-resume", "Claude Code", "export", 0.8), ("todo-agent", "Codex", "0c4e", 0.8),
        ("saas-kit", "Claude Code", "stripe", 0.8), ("budget-bot", "Claude Code", "charts", 0.7), ("flashcards", "Cursor", "1", 0.6),
    ];
    let copy_path = |proj: &str, agent: &str, r: &str| -> (PathBuf, Agent) {
        match agent {
            "Claude Code" => (proj_loc(proj).join(".claude").join("worktrees").join(r), Agent::ClaudeCode),
            "Codex" => (h.join(".codex").join("worktrees").join(r).join(proj), Agent::Codex),
            _ => (h.join(".cursor").join("worktrees").join(proj).join(r), Agent::Cursor),
        }
    };
    for (p, a, r, gb) in copies {
        let (path, agent) = copy_path(p, a, r);
        v.push(item(Kind::AgentCopy, path, gb, p, days(p), true, None, Some(agent)));
    }
    for (p, a, r, gb, reason) in [
        ("habit-buddy", "Cursor", "2", 3.9, "7 changed files exist only here."),
        ("portfolio-v4", "Claude Code", "cases", 2.2, "2 commits exist only here."),
    ] {
        let (path, agent) = copy_path(p, a, r);
        v.push(item(Kind::AgentCopy, path, gb, p, days(p), false, Some(reason), Some(agent)));
    }
    let packages: [(&str, &str, f64); 38] = [
        ("pixelpal", "node_modules", 3.2), ("coin-dash", "node_modules", 2.9), ("pdf-chat", ".venv", 2.2), ("quizzy", "node_modules", 2.1),
        ("saas-kit", "node_modules", 1.9), ("linkbin", "node_modules", 1.8), ("todo-agent", ".venv", 1.8), ("invoice-gen", "node_modules", 1.3),
        ("chat-ui", "node_modules", 1.3), ("habit-buddy", "node_modules", 1.2), ("ai-resume", "node_modules", 1.2), ("portfolio-v4", "node_modules", 1.1),
        ("focus-timer", "node_modules", 1.1), ("recipe-gpt", "node_modules", 1.0), ("mood-log", "node_modules", 0.9), ("saas-starter-main", "node_modules", 0.9),
        ("budget-bot", ".venv", 0.9), ("todo-agent", "web/node_modules", 0.9), ("landing-v2", "node_modules", 0.8), ("weather-ai", "node_modules", 0.6),
        ("notion-clone", "node_modules", 0.6), ("tiny-crm", "frontend/node_modules", 0.5), ("meme-gen", "node_modules", 0.5), ("snake-ai", ".venv", 0.4),
        ("blog-v3", "node_modules", 0.4), ("gym-log", "node_modules", 0.3), ("linkbin", "docs/node_modules", 0.3), ("portfolio-v4", "studio/node_modules", 0.3),
        ("url-shortener", "node_modules", 0.2), ("crypto-alerts", ".venv", 0.2), ("story-gen", "node_modules", 0.2), ("voice-notes", ".venv", 0.2),
        ("kanban-ai", "node_modules", 0.2), ("chat-ui", "server/node_modules", 0.2), ("budget-bot", "web/node_modules", 0.2), ("flashcards", "node_modules", 0.1),
        ("focus-timer", "extension/node_modules", 0.1), ("ai-resume", ".venv", 0.1),
    ];
    let join = |p: &str, f: &str| f.split('/').fold(proj_loc(p), |acc, part| acc.join(part));
    for (p, f, gb) in packages {
        let kind = if f.ends_with(".venv") { Kind::PythonVenv } else { Kind::NodeModules };
        v.push(item(kind, join(p, f), gb, p, days(p), true, None, None));
    }
    let builds: [(&str, &str, f64, Kind); 22] = [
        ("tiny-crm", "target", 5.1, Kind::CargoTarget), ("saas-kit", ".next", 1.1, Kind::NextBuild), ("habit-buddy", "android/build", 1.1, Kind::JsBuild),
        ("ai-resume", ".next", 1.0, Kind::NextBuild), ("pixelpal", "dist", 0.9, Kind::JsDist), ("recipe-gpt", ".next", 0.9, Kind::NextBuild),
        ("chat-ui", ".next", 0.9, Kind::NextBuild), ("portfolio-v4", ".next", 0.8, Kind::NextBuild), ("quizzy", ".next", 0.7, Kind::NextBuild),
        ("todo-agent", "web/.next", 0.7, Kind::NextBuild), ("habit-buddy", ".expo", 0.6, Kind::ExpoCache), ("coin-dash", ".next", 0.5, Kind::NextBuild),
        ("invoice-gen", "dist", 0.5, Kind::JsDist), ("portfolio-v4", ".vercel/output", 0.5, Kind::NextBuild), ("landing-v2", ".next", 0.4, Kind::NextBuild),
        ("linkbin", ".turbo", 0.4, Kind::TurboCache), ("ai-resume", "out", 0.4, Kind::JsDist), ("linkbin", "dist", 0.3, Kind::JsDist),
        ("budget-bot", "dist", 0.3, Kind::JsDist), ("chat-ui", ".turbo", 0.3, Kind::TurboCache), ("focus-timer", "dist", 0.2, Kind::JsDist),
        ("focus-timer", ".parcel-cache", 0.2, Kind::ParcelCache),
    ];
    for (p, f, gb, kind) in builds {
        v.push(item(kind, join(p, f), gb, p, days(p), true, None, None));
    }
    for (port, p, cmd, since_days, mem) in [(3000u16, "habit-buddy", "npm run dev", 2i64, 0.5), (5173, "linkbin", "npm run dev", 21, 0.4), (8787, "todo-agent", "wrangler dev", 42, 0.3)] {
        let mut it = item(Kind::DevServer, proj_loc(p), 0.0, p, 0, true, None, None);
        it.id = crate::paths::make_id("srv", &format!("demo|{port}"));
        it.recent = false;
        it.preselect = false;
        it.hint = None;
        it.last_used = Some(NOW - since_days * 86_400);
        it.restore_command = Some(if cmd == "wrangler dev" { "npx wrangler dev".into() } else { cmd.into() });
        it.server = Some(ServerInfo {
            port,
            pid: 4000 + u32::from(port % 100),
            address: "127.0.0.1".into(),
            url: format!("http://localhost:{port}"),
            process_name: "node".into(),
            command: cmd.into(),
            started_at: Some(NOW - since_days * 86_400),
            memory_bytes: (mem * GB) as u64,
        });
        v.push(it);
    }
    v.sort_by(|a, b| a.category.cmp(&b.category).then(b.size_bytes.cmp(&a.size_bytes)));
    v
}

fn demo_scan() -> ScanResult {
    let summary = Summary { folders_checked: 3912, duration_ms: 6200, ..Summary::default() };
    let mut s = ScanResult::preview(demo_items(), home(), summary, NOW);
    s.recompute_totals();
    s
}

fn opts() -> ScanOptions {
    ScanOptions { roots: vec![home()], home: home(), agent_locations: false, files: false, servers: false, threads: Some(1) }
}

fn demo_app() -> App {
    let mut app = App::with_scan(opts(), demo_scan());
    app.opener = |_| panic!("tests never open a file manager");
    app.tick = 40;
    app.sorted_at = Some(0);
    app.plain = false;
    app
}

fn render(app: &mut App, w: u16, h: u16) -> Buffer {
    let mut term = Terminal::new(TestBackend::new(w, h)).expect("terminal");
    term.draw(|f| {
        let a = f.area();
        view::draw(app, a, f.buffer_mut());
    })
    .expect("draw");
    term.backend().buffer().clone()
}

fn text(buf: &Buffer) -> String {
    let mut s = String::new();
    for y in 0..buf.area.height {
        for x in 0..buf.area.width {
            s.push_str(buf[(x, y)].symbol());
        }
        s.push('\n');
    }
    s
}

fn hex(c: Color) -> String {
    match c {
        Color::Rgb(r, g, b) => format!("#{r:02x}{g:02x}{b:02x}"),
        _ => "#0c0c0c".into(),
    }
}

/// Writes a frame as JSON cells for `scripts/snapshots.mjs`.
fn save(name: &str, buf: &Buffer) {
    save_as(name, buf, false);
}

/// `mono`: how a terminal shows it with NO_COLOR (one text color, no backgrounds).
fn save_as(name: &str, buf: &Buffer, mono: bool) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("ui-snapshots");
    std::fs::create_dir_all(&dir).expect("mkdir");
    let mut rows = Vec::new();
    for y in 0..buf.area.height {
        let mut row = Vec::new();
        for x in 0..buf.area.width {
            let c = &buf[(x, y)];
            let (fg, bg) = if mono { ("#c8c8c8".to_string(), "#0c0c0c".to_string()) } else { (hex(c.fg), hex(c.bg)) };
            row.push(serde_json::json!([c.symbol(), fg, bg, c.modifier.contains(Modifier::BOLD)]));
        }
        rows.push(row);
    }
    let j = serde_json::json!({ "name": name, "w": buf.area.width, "h": buf.area.height, "rows": rows });
    std::fs::write(dir.join(format!("{name}.json")), j.to_string()).expect("write");
}

fn find(buf: &Buffer, needle: &str) -> Option<(u16, u16)> {
    let t = text(buf);
    for (y, line) in t.lines().enumerate() {
        let chars: Vec<char> = line.chars().collect();
        let n: Vec<char> = needle.chars().collect();
        for x in 0..chars.len().saturating_sub(n.len() - 1) {
            if chars[x..x + n.len()] == n[..] {
                return Some((x as u16, y as u16));
            }
        }
    }
    None
}

fn id_of(app: &App, proj: &str, kind: Kind) -> usize {
    app.items().iter().position(|i| i.kind == kind && i.project.as_ref().is_some_and(|p| p.name == proj)).expect("demo item")
}

#[test]
fn snapshot_every_state() {
    // 1 scan
    let mut app = App::preview_scanning(opts());
    app.plain = false;
    app.tick = 17;
    app.progress.set_preview(3661, [(29.0 * GB) as u64, (32.0 * GB) as u64, (17.0 * GB) as u64], r"~\projects\recipe-gpt\.next");
    let b = render(&mut app, 120, 36);
    save("1-scan", &b);
    assert!(text(&b).contains("Counting what your agents left behind"));
    assert!(text(&b).contains("Nothing is deleted while scanning."));

    // 2 sorted, everything safe picked
    let mut app = demo_app();
    let b = render(&mut app, 120, 36);
    save("2-results", &b);
    let t = text(&b);
    assert!(t.contains("Your agents left 90 GB lying around."), "{t}");
    assert!(t.contains("Agent copies") && t.contains("Packages") && t.contains("Build files") && t.contains("Kept"));
    assert!(t.contains("Still running: 3 preview servers your agents forgot, on ports 3000, 5173 and 8787"));
    // Servers are never picked by default; things used this week neither.
    let habit = id_of(&app, "habit-buddy", Kind::NodeModules);
    assert!(!app.going(&app.items()[habit].clone()));
    assert_eq!(app.cat_going(3), 0);

    // 3 the box opens: packages, focus on habit-buddy (used yesterday, not picked)
    let mut app = demo_app();
    app.focus_item(habit);
    let b = render(&mut app, 120, 36);
    save("3-list-packages", &b);
    let t = text(&b);
    assert!(t.contains("Downloaded packages ·"));
    assert!(t.contains("If you delete it"));
    assert!(t.contains("Safe. Comes back with npm install."), "{t}");
    assert!(t.contains("You used this this week. Not picked."), "{t}");
    assert!(!t.contains("Comes back?"), "the old column is gone");

    // 4 copies, focus on a kept copy
    let mut app = demo_app();
    let kept = app.items().iter().position(|i| i.kind == Kind::AgentCopy && !i.safe).expect("kept copy");
    app.focus_item(kept);
    let b = render(&mut app, 120, 36);
    save("4-list-copies-kept", &b);
    let t = text(&b);
    assert!(t.contains("Kept. 7 changed files exist only here."), "{t}");
    assert!(t.contains("is already in"), "{t}");

    // 5 the user keeps one folder, then the last look
    let mut app = demo_app();
    let linkbin = id_of(&app, "linkbin", Kind::NodeModules);
    app.toggle_item(linkbin);
    app.check = Some(Check { all: false, top: 0 });
    let b = render(&mut app, 120, 36);
    save("5-last-look", &b);
    let t = text(&b);
    assert!(t.contains("Last look. Nothing is gone yet."));
    assert!(t.contains("You keep:"));
    assert!(t.contains("Clean up"));

    app.check = Some(Check { all: true, top: 0 });
    let b = render(&mut app, 120, 36);
    save("6-last-look-all", &b);
    assert!(text(&b).contains("Every folder that will be deleted"));

    // 7 cleaning, half way
    let mut app = demo_app();
    let going = app.going_items();
    let going_bytes = app.going_bytes();
    let progress = Arc::new(CleanProgress::new());
    let finished: Vec<(String, Outcome)> = going.iter().take(14).map(|&k| (app.items()[k].id.clone(), Outcome::Deleted)).collect();
    progress.set_preview(going_bytes / 2, r"~\projects\coin-dash\node_modules", finished);
    let _ = render(&mut app, 120, 36);
    let half = app.going_squares as f64 / 2.0;
    app.clean = Some(CleanRun::preview(progress, going.clone(), going_bytes, half));
    app.screen = Screen::Cleaning;
    let b = render(&mut app, 120, 36);
    save("7-cleaning", &b);
    let t = text(&b);
    assert!(t.contains("Cleaning up. Every dark square is a gigabyte back."), "{t}");
    assert!(t.contains("freed so far"));

    // 8 freed
    let results: Vec<CleanResult> = going
        .iter()
        .map(|&k| {
            let i = &app.items()[k];
            let server = i.category == Category::Running;
            CleanResult {
                id: i.id.clone(),
                category: Some(i.category),
                kind: Some(i.kind),
                path: Some(i.path.clone()),
                display_path: Some(i.display_path.clone()),
                size_bytes: i.size_bytes,
                outcome: if server { Outcome::Stopped } else { Outcome::Deleted },
                freed_bytes: if server { 0 } else { i.size_bytes },
                message: None,
            }
        })
        .collect();
    let report = CleanReport {
        schema: 1,
        dry_run: false,
        freed_bytes: results.iter().map(|r| r.freed_bytes).sum(),
        planned_bytes: going_bytes,
        deleted: results.iter().filter(|r| r.outcome == Outcome::Deleted).count() as u64,
        stopped: 0,
        skipped: 0,
        failed: 0,
        results,
    };
    if let Some(c) = &mut app.clean {
        c.shown = app.going_squares as f64;
    }
    app.report = Some(report.clone());
    app.screen = Screen::Freed;
    let b = render(&mut app, 120, 36);
    save("8-freed", &b);
    let t = text(&b);
    assert!(t.contains("back on your disk"));
    assert!(t.contains("Make a card for X"));
    assert!(!t.to_lowercase().contains("graveyard"), "no graveyard in v1");

    // The share card, written into the snapshot folder.
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("ui-snapshots");
    let png = crate::card::render(&crate::card::CardStats::from_report(&report)).expect("card");
    assert_eq!(&png[1..4], b"PNG");
    std::fs::write(dir.join("9-card.png"), png).expect("write card");

    // 10 small and compact windows
    let mut app = demo_app();
    let b = render(&mut app, 70, 20);
    save("10-too-small", &b);
    assert!(text(&b).contains("Make it at least 80 x 24."));
    let b = render(&mut app, 80, 24);
    save("11-compact-80x24", &b);
    assert!(text(&b).contains("Your agents left 90 GB"));
    app.focus_item(habit);
    let b = render(&mut app, 80, 24);
    save("12-compact-list", &b);
    let b = render(&mut app, 160, 48);
    save("13-large-list", &b);
    assert!(text(&b).contains("Safe. Comes back when you run npm install."), "wide windows get the whole sentence");
}

fn click(app: &mut App, x: u16, y: u16) {
    app.mouse(MouseEvent { kind: MouseEventKind::Down(MouseButton::Left), column: x, row: y, modifiers: KeyModifiers::NONE });
}

#[test]
fn mouse_hits() {
    let mut app = demo_app();
    let _ = render(&mut app, 120, 36);
    // A square: opens the list at the folder it belongs to.
    let g = view::Geo::new(120, 36).fitted(90);
    let (sx, sy, _, _) = g.square_rect(25);
    assert_eq!(app.hit_at(sx as u16 + 1, sy as u16), Some(Hit::Square(25)));
    let owner = app.square_owner[25].expect("owned");
    click(&mut app, sx as u16 + 1, sy as u16);
    assert_eq!(app.selected(), Some(owner));
    let b = render(&mut app, 120, 36);
    // The focused folder's squares are white.
    let cell = &b[(sx as u16 + 1, sy as u16)];
    assert_eq!(cell.fg, Color::Rgb(0xf2, 0xf1, 0xec));

    // A list row checkbox toggles that folder.
    let ry = (g.running_y as u16 + 2..36).find(|&y| b[(5, y)].symbol() == "[" && b[(6, y)].symbol() == "✓").expect("a checked row");
    let row_k = {
        let hit = app.hit_at(5, ry);
        assert!(matches!(hit, Some(Hit::RowCheck(_))), "{hit:?}");
        let Some(Hit::RowCheck(r)) = hit else { unreachable!() };
        app.list(app.open.expect("open").cat)[r]
    };
    let before = app.going(&app.items()[row_k].clone());
    click(&mut app, 5, ry);
    assert_ne!(app.going(&app.items()[row_k].clone()), before);

    // Scroll wheel moves through the list.
    let sel = app.open.expect("open").sel;
    app.mouse(MouseEvent { kind: MouseEventKind::ScrollDown, column: 50, row: 25, modifiers: KeyModifiers::NONE });
    assert_eq!(app.open.expect("open").sel, sel + 1);

    // Footer chip "← back" closes the list.
    let b = render(&mut app, 120, 36);
    let (bx, by) = find(&b, " ← ").expect("back chip");
    assert_eq!(app.hit_at(bx + 1, by), Some(Hit::Key(Act::Back)));
    click(&mut app, bx + 1, by);
    assert!(app.open.is_none());

    // Legend: the checkbox toggles a category, the name opens it.
    let b = render(&mut app, 120, 36);
    let (px, py) = find(&b, "Packages").expect("legend");
    assert_eq!(app.hit_at(px - 7, py), Some(Hit::CategoryCheck(1)));
    let going_before = app.cat_going(1);
    click(&mut app, px - 7, py);
    assert_eq!(app.cat_going(1), 0);
    click(&mut app, px - 7, py);
    assert_eq!(app.cat_going(1), going_before);
    click(&mut app, px + 2, py);
    assert_eq!(app.open.map(|o| o.cat), Some(1));

    // The running line: clicking its checkbox picks the servers (never picked by default).
    app.open = None;
    let b = render(&mut app, 120, 36);
    let (_, ry) = find(&b, "Still running:").expect("running line");
    assert_eq!(app.hit_at(5, ry), Some(Hit::CategoryCheck(3)));
    click(&mut app, 5, ry);
    assert_eq!(app.cat_going(3), 3);

    // The last look: only its buttons react.
    app.check = Some(Check { all: false, top: 0 });
    let b = render(&mut app, 120, 36);
    assert_eq!(app.hit_at(sx as u16 + 1, sy as u16), None, "the waffle is behind the dialog");
    let (ex, ey) = find(&b, " esc ").expect("esc");
    click(&mut app, ex + 1, ey);
    assert!(app.check.is_none());
}

#[test]
fn keys_walk_through_the_flow() {
    let mut app = demo_app();
    let key = |app: &mut App, c: KeyCode| app.key(KeyEvent::new(c, KeyModifiers::NONE));
    key(&mut app, KeyCode::Down);
    assert_eq!(app.focus, 1);
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.open, Some(Open { cat: 1, sel: 0, top: 0 }));
    key(&mut app, KeyCode::Down);
    let k = app.selected().expect("selected");
    let was = app.going(&app.items()[k].clone());
    key(&mut app, KeyCode::Char(' '));
    assert_ne!(app.going(&app.items()[k].clone()), was);
    key(&mut app, KeyCode::Left);
    assert!(app.open.is_none());
    key(&mut app, KeyCode::Char(' '));
    assert_eq!(app.cat_going(1), 0, "space on a category unpicks it");
    key(&mut app, KeyCode::Char('a'));
    assert!(app.cat_going(1) > 0);
    key(&mut app, KeyCode::Char('c'));
    assert!(app.check.is_some());
    key(&mut app, KeyCode::Char('l'));
    assert!(app.check.is_some_and(|c| c.all));
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Esc);
    assert!(app.check.is_none());
    // A preview scan has no registry: even "clean" would refuse everything.
    app.key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));
    assert!(app.quit);
}

/// Read-only: renders this machine's real scan (run by hand with `--ignored`).
#[test]
#[ignore]
fn real_machine_preview() {
    let home = crate::paths::real_home().expect("home");
    let opts = ScanOptions { roots: crate::scan::default_roots(&home), home, agent_locations: true, files: true, servers: true, threads: None };
    let scan = crate::scan::scan(&opts, &crate::scan::Progress::new());
    let mut app = App::with_scan(opts, scan);
    app.opener = |_| panic!("never opened here");
    let b = render(&mut app, 120, 36);
    save("real-1-results", &b);
    app.open_list(2);
    let b = render(&mut app, 120, 36);
    save("real-2-builds", &b);
    app.open_list(0);
    let b = render(&mut app, 120, 36);
    save("real-3-copies", &b);
    app.open = None;
    app.check = Some(Check { all: false, top: 0 });
    let b = render(&mut app, 120, 36);
    save("real-4-last-look", &b);
}

/// The demo machine after cleaning everything picked by default.
fn freed_app() -> App {
    let mut app = demo_app();
    let going = app.going_items();
    let going_bytes = app.going_bytes();
    let results: Vec<CleanResult> = going
        .iter()
        .map(|&k| {
            let i = &app.items()[k];
            CleanResult {
                id: i.id.clone(),
                category: Some(i.category),
                kind: Some(i.kind),
                path: Some(i.path.clone()),
                display_path: Some(i.display_path.clone()),
                size_bytes: i.size_bytes,
                outcome: Outcome::Deleted,
                freed_bytes: i.size_bytes,
                message: None,
            }
        })
        .collect();
    let report = CleanReport {
        schema: 1,
        dry_run: false,
        freed_bytes: going_bytes,
        planned_bytes: going_bytes,
        deleted: results.len() as u64,
        stopped: 0,
        skipped: 0,
        failed: 0,
        results,
    };
    let mut run = CleanRun::preview(Arc::new(CleanProgress::new()), going, going_bytes, 10_000.0);
    run.elapsed = Some(std::time::Duration::from_secs(11));
    app.clean = Some(run);
    app.report = Some(report);
    app.screen = Screen::Freed;
    app
}

/// Nothing else may draw where the big number goes, at any supported size.
#[test]
fn big_number_has_its_own_space() {
    for (w, h) in [(80u16, 24u16), (100, 30), (120, 32), (120, 36), (160, 45)] {
        for freed in [true, false] {
            let mut app = freed_app();
            if !freed {
                app.screen = Screen::Cleaning;
                app.report = None;
                if let Some(c) = &mut app.clean {
                    c.shown = 20.0;
                }
            }
            let b = render(&mut app, w, h);
            if freed {
                save(&format!("freed-{w}x{h}"), &b);
            }
            let r = app.big_rect.expect("big number drawn");
            assert!(r.x + r.width <= w - 2 && r.y + r.height <= h - 2, "{w}x{h}: {r:?} stays on screen");
            app.hide_big_number = true;
            let b = render(&mut app, w, h);
            for y in r.y..r.y + r.height {
                for x in r.x..r.x + r.width {
                    assert_eq!(b[(x, y)].symbol(), " ", "{w}x{h} freed={freed}: cell {x},{y} inside the big number is used by something else");
                }
            }
        }
    }
}

/// Times shown after something finished never move again.
#[test]
fn finished_times_stay_still() {
    let mut app = freed_app();
    let first = text(&render(&mut app, 120, 36));
    for _ in 0..90 {
        app.update();
    }
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let second = text(&render(&mut app, 120, 36));
    assert!(first.contains("done in 11 s"), "{first}");
    assert_eq!(first.lines().next(), second.lines().next(), "the header does not count on");

    let mut app = demo_app();
    let a = text(&render(&mut app, 120, 36));
    app.update();
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let b = text(&render(&mut app, 120, 36));
    assert!(a.contains("folders checked in 6.2 s"));
    assert_eq!(a.lines().next(), b.lines().next());

    // Saving the card shows its path once, in the box, not again above the footer.
    app = freed_app();
    let dir = tempfile::tempdir().expect("tmp");
    app.card_dir = Some(dir.path().to_path_buf());
    app.act(Act::Share);
    let t = text(&render(&mut app, 120, 36));
    assert_eq!(t.matches("agent-litter-card-").count(), 1, "{t}");
}

/// Cards for small and large totals: the waffle fills its area, the legend sits under it.
#[test]
fn cards_fill_their_waffle() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("ui-snapshots");
    std::fs::create_dir_all(&dir).expect("mkdir");
    for gb in [3.0f64, 23.0, 84.0, 400.0] {
        let total = (gb * GB) as u64;
        let stats = crate::card::CardStats {
            freed_bytes: total,
            copies: (12, total * 38 / 100),
            packages: (30, total * 40 / 100),
            builds: (20, total * 22 / 100),
            servers: 0,
        };
        let fit = crate::card::fit_waffle(&[stats.copies.1, stats.packages.1, stats.builds.1]);
        let rows = (fit.squares as i32 + fit.cols - 1) / fit.cols;
        // At least half of the area is covered by the grid, whatever the total.
        assert!(rows * fit.pitch >= 165 && fit.cols * fit.pitch >= 300, "{gb} GB: {fit:?}");
        let png = crate::card::render(&stats).expect("card");
        std::fs::write(dir.join(format!("card-{gb}gb.png")), png).expect("write");
    }
}

/// NO_COLOR: every group keeps its own pattern, picks and focus stay visible.
#[test]
fn no_color_stays_readable() {
    let mut app = demo_app();
    app.plain = true;
    let habit = id_of(&app, "habit-buddy", Kind::NodeModules);
    let b = render(&mut app, 120, 36);
    save_as("nocolor-1-results", &b, true);
    let t = text(&b);
    for p in ["████", "▓▓▓▓", "▒▒▒▒", "░░░░"] {
        assert!(t.contains(p), "pattern {p} shows up");
    }
    app.focus_item(habit);
    let b = render(&mut app, 120, 36);
    save_as("nocolor-2-list", &b, true);
    assert!(text(&b).contains("▛▀▀▜"), "the focused folder is framed");
    // Clicks still land on the squares in this layout.
    let g = view::Geo::with_plain(120, 36, true).fitted(90);
    let (x, y, _, _) = g.square_rect(3);
    assert_eq!(app.hit_at(x as u16, y as u16), Some(Hit::Square(3)));
    let b = render(&mut freed_app_plain(), 120, 36);
    save_as("nocolor-3-freed", &b, true);
}

fn freed_app_plain() -> App {
    let mut a = freed_app();
    a.plain = true;
    a
}

/// Frames for the ~15 s demo video, 30 per second, all from the real screen
/// code on the made-up demo machine. Run by hand:
/// `cargo test --lib demo_video_frames -- --ignored`, then `node scripts/demo-video.mjs`.
#[test]
#[ignore]
fn demo_video_frames() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("target").join("demo-frames");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("mkdir");
    let mut n = 0usize;
    let mut emit = |b: &Buffer| {
        let mut rows = Vec::new();
        for y in 0..b.area.height {
            let mut row = Vec::new();
            for x in 0..b.area.width {
                let c = &b[(x, y)];
                row.push(serde_json::json!([c.symbol(), hex(c.fg), hex(c.bg), c.modifier.contains(Modifier::BOLD)]));
            }
            rows.push(row);
        }
        let j = serde_json::json!({ "w": b.area.width, "h": b.area.height, "rows": rows });
        std::fs::write(dir.join(format!("frame-{n:04}.json")), j.to_string()).expect("write");
        n += 1;
    };
    let ease = |p: f64| { let p = p.clamp(0.0, 1.0); if p < 0.5 { 4.0 * p * p * p } else { 1.0 - (-2.0 * p + 2.0).powi(3) / 2.0 } };
    let (w, h) = (120u16, 36u16);
    let scan = demo_scan();
    let items = scan.items.clone();
    let cat_total = |c: Category| items.iter().filter(|i| i.category == c && i.inside.is_none()).map(|i| i.size_bytes).sum::<u64>();
    let totals = [cat_total(Category::Copies), cat_total(Category::Packages), cat_total(Category::Builds)];
    let paths: Vec<String> = items.iter().filter(|i| i.category != Category::Running).map(|i| i.display_path.clone()).collect();

    // 1. Scanning, 3 s: the counter runs and the waffle fills.
    let mut app = App::preview_scanning(opts());
    app.plain = false;
    for f in 0..90u64 {
        let p = ease(f as f64 / 84.0);
        let bytes = totals.map(|t| (t as f64 * p) as u64);
        app.progress.set_preview((3912.0 * p) as u64, bytes, &paths[(f as usize * 7 / 3) % paths.len()]);
        app.tick = f;
        emit(&render(&mut app, w, h));
    }

    // 2. Results, 1 s: the squares sort themselves, everything safe is picked.
    let mut app = App::with_scan(opts(), scan);
    app.plain = false;
    app.opener = |_| {};
    app.sorted_at = Some(0);
    let mut t = 0u64;
    let frames = |app: &mut App, count: u64, t: &mut u64, emit: &mut dyn FnMut(&Buffer)| {
        for _ in 0..count {
            app.tick = *t;
            *t += 1;
            emit(&render(app, w, h));
        }
    };
    frames(&mut app, 30, &mut t, &mut emit);

    // 3. Packages, about 4 s: focus, open the list, walk down, keep one folder.
    app.act(Act::Down);
    frames(&mut app, 15, &mut t, &mut emit);
    app.act(Act::Open);
    frames(&mut app, 18, &mut t, &mut emit);
    for _ in 0..5 {
        app.act(Act::Down);
        frames(&mut app, 12, &mut t, &mut emit);
    }
    app.act(Act::Toggle);
    frames(&mut app, 24, &mut t, &mut emit);
    app.act(Act::Back);
    frames(&mut app, 6, &mut t, &mut emit);

    // 4. The last look, 1.5 s.
    app.act(Act::LastLook);
    frames(&mut app, 45, &mut t, &mut emit);

    // 5. Cleaning, 3 s: the waffle empties square by square.
    app.check = None;
    let going = app.going_items();
    let going_bytes = app.going_bytes();
    let _ = render(&mut app, w, h);
    let total_sq = app.going_squares as f64;
    let progress = Arc::new(CleanProgress::new());
    app.clean = Some(CleanRun::preview(progress.clone(), going.clone(), going_bytes, 0.0));
    app.screen = Screen::Cleaning;
    for f in 0..90u64 {
        let p = ease(f as f64 / 86.0);
        let done = ((going.len() as f64) * p) as usize;
        let finished: Vec<(String, Outcome)> = going.iter().take(done).map(|&k| (items[k].id.clone(), Outcome::Deleted)).collect();
        let cur = going.get(done.min(going.len() - 1)).map(|&k| items[k].display_path.clone()).unwrap_or_default();
        progress.set_preview((going_bytes as f64 * p) as u64, &cur, finished);
        if let Some(c) = &mut app.clean {
            c.shown = (total_sq * p).floor();
        }
        app.tick = t;
        t += 1;
        emit(&render(&mut app, w, h));
    }

    // 6. Done, 2 s hold on the big number.
    let results: Vec<CleanResult> = going
        .iter()
        .map(|&k| CleanResult {
            id: items[k].id.clone(),
            category: Some(items[k].category),
            kind: Some(items[k].kind),
            path: Some(items[k].path.clone()),
            display_path: Some(items[k].display_path.clone()),
            size_bytes: items[k].size_bytes,
            outcome: Outcome::Deleted,
            freed_bytes: items[k].size_bytes,
            message: None,
        })
        .collect();
    app.report = Some(CleanReport {
        schema: 1,
        dry_run: false,
        freed_bytes: going_bytes,
        planned_bytes: going_bytes,
        deleted: results.len() as u64,
        stopped: 0,
        skipped: 0,
        failed: 0,
        results,
    });
    if let Some(c) = &mut app.clean {
        c.shown = total_sq;
        c.elapsed = Some(std::time::Duration::from_secs(3));
    }
    app.screen = Screen::Freed;
    frames(&mut app, 66, &mut t, &mut emit);
}
