//! The interface's real clean path, driven like a user would, on a
//! throwaway fixture with a fake home. No terminal is opened.

mod common;

use agent_litter::tui::app::{Act, App, Screen};
use agent_litter::tui::view;
use agent_litter::*;
use common::*;
use ratatui::backend::TestBackend;
use ratatui::Terminal;
use std::time::{Duration, Instant};

#[test]
fn pick_check_clean_freed() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let (crm, _) = fx.tiny_crm();
    let opts = ScanOptions {
        roots: vec![fx.projects.clone()],
        home: fx.home.clone(),
        agent_locations: true,
        files: true,
        servers: false,
        threads: Some(4),
    };
    let scan = scan(&opts, &Progress::new());
    let mut app = App::with_scan(opts, scan);
    app.opener = |_| panic!("tests never open a file manager");
    app.card_dir = Some(fx.root());
    let mut term = Terminal::new(TestBackend::new(120, 36)).expect("terminal");
    let mut draw = |app: &mut App| {
        term.draw(|f| {
            let a = f.area();
            view::draw(app, a, f.buffer_mut());
        })
        .expect("draw");
    };
    draw(&mut app);

    // Everything in the fixture was just written: used this week, so nothing is picked.
    assert!(app.going_items().is_empty(), "nothing used this week is picked by default");
    let idx = |app: &App, p: &std::path::Path| app.items().iter().position(|i| paths::same_path(&i.path, p)).expect("item");
    let nm = idx(&app, &linkbin.join("node_modules"));
    let target = idx(&app, &crm.join("target"));
    let dirty = idx(&app, &linkbin.join(".claude").join("worktrees").join("dirty"));
    app.toggle_item(nm);
    app.toggle_item(target);
    app.toggle_item(dirty); // kept: refuses
    assert_eq!(app.going_items().len(), 2);
    assert!(app.message.as_deref().unwrap_or_default().contains("stays"));

    app.act(Act::LastLook);
    draw(&mut app);
    assert!(app.check.is_some());
    app.act(Act::CleanNow);
    assert_eq!(app.screen, Screen::Cleaning);
    let t = Instant::now();
    while app.screen != Screen::Freed {
        app.update();
        draw(&mut app);
        assert!(t.elapsed() < Duration::from_secs(30), "cleaning finishes");
        std::thread::sleep(Duration::from_millis(5));
    }
    let report = app.report.clone().expect("report");
    assert_eq!(report.deleted, 2, "{report:?}");
    assert!(!linkbin.join("node_modules").exists());
    assert!(!crm.join("target").exists());
    assert!(linkbin.join(".claude/worktrees/dirty/src/new-idea.js").exists());
    assert!(linkbin.join("dist").exists(), "not picked, not touched");
    assert!(fx.precious.join("keep-me.txt").exists());

    // The share card lands in the folder we chose.
    app.act(Act::Share);
    let card = app.card_path.clone().expect("card saved");
    assert!(card.starts_with(fx.root()));
    assert_eq!(&std::fs::read(&card).expect("png")[1..4], b"PNG");
}
