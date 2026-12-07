//! End-to-end engine tests on throwaway fixture trees only.

mod common;

use agent_litter::guard::{verdict, GuardEnv};
use agent_litter::paths::same_path;
use agent_litter::*;
use common::*;
use std::path::Path;

fn opts(fx: &Fixture) -> ScanOptions {
    ScanOptions {
        roots: vec![fx.projects.clone()],
        home: fx.home.clone(),
        agent_locations: true,
        files: true,
        servers: false,
        threads: Some(4),
    }
}

fn find<'a>(scan: &'a ScanResult, path: &Path) -> &'a Item {
    scan.items
        .iter()
        .find(|i| same_path(&i.path, path))
        .unwrap_or_else(|| panic!("no item for {}; have {:#?}", path.display(), scan.items.iter().map(|i| &i.path).collect::<Vec<_>>()))
}

fn has(scan: &ScanResult, path: &Path) -> bool {
    scan.items.iter().any(|i| same_path(&i.path, path))
}

#[test]
fn scan_finds_and_explains_everything() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let (crm, codex) = fx.tiny_crm();
    let pdf = fx.pdf_chat();
    fx.lookalikes();
    let scan = scan(&opts(&fx), &Progress::new());

    // Every item lies inside the fixture.
    for i in &scan.items {
        assert!(i.path.starts_with(fx.root()) || paths::same_or_inside(&i.path, &fx.root()), "{} escaped the fixture", i.path.display());
    }

    let nm = find(&scan, &linkbin.join("node_modules"));
    assert_eq!(nm.kind, Kind::NodeModules);
    assert!(nm.safe, "{:?}", nm.kept_reason);
    assert!(nm.size_bytes >= 42_000, "measured {}", nm.size_bytes);
    assert_eq!(nm.files, 3);
    assert_eq!(nm.restore_command.as_deref(), Some("npm install"));
    assert_eq!(nm.project.as_ref().map(|p| p.name.as_str()), Some("linkbin"));
    assert!(nm.comes_back.contains("npm install"));
    assert!(nm.last_used.is_some());
    assert!(!has(&scan, &linkbin.join("node_modules/a/node_modules")), "never descends into node_modules");

    let dist = find(&scan, &linkbin.join("dist"));
    assert_eq!(dist.kind, Kind::JsDist);
    assert!(dist.safe);

    let wt = linkbin.join(".claude").join("worktrees");
    let clean_copy = find(&scan, &wt.join("fix-login"));
    assert_eq!(clean_copy.kind, Kind::AgentCopy);
    assert_eq!(clean_copy.agent, Some(Agent::ClaudeCode));
    assert!(clean_copy.safe, "{:?}", clean_copy.kept_reason);
    let info = clean_copy.copy.as_ref().expect("git facts");
    assert!(info.registered);
    assert_eq!(info.branch.as_deref(), Some("fix-login"));
    assert!(same_path(info.main_repo.as_deref().expect("main"), &linkbin));
    assert_eq!(clean_copy.project.as_ref().map(|p| p.name.as_str()), Some("linkbin"));
    assert!(clean_copy.size_bytes >= 50_000, "copy size includes its packages");
    // Packages inside a copy that goes as a whole are not listed twice.
    assert!(!has(&scan, &wt.join("fix-login/node_modules")));

    let dirty = find(&scan, &wt.join("dirty"));
    assert!(!dirty.safe);
    assert_eq!(dirty.kept_reason.as_deref(), Some("1 changed file exists only here."));
    // Packages inside a kept copy are still offered, linked to the copy.
    let inner = find(&scan, &wt.join("dirty/node_modules"));
    assert!(inner.safe);
    assert_eq!(inner.inside.as_deref(), Some(dirty.id.as_str()));

    let ahead = find(&scan, &wt.join("ahead"));
    assert!(!ahead.safe);
    assert_eq!(ahead.kept_reason.as_deref(), Some("1 commit exists only here."));

    let codex_item = find(&scan, &codex);
    assert_eq!(codex_item.agent, Some(Agent::Codex));
    assert!(codex_item.safe, "{:?}", codex_item.kept_reason);
    assert_eq!(codex_item.project.as_ref().map(|p| p.name.as_str()), Some("tiny-crm"));
    assert_eq!(codex_item.display_path, format!("~{0}.codex{0}worktrees{0}a41f{0}tiny-crm", std::path::MAIN_SEPARATOR));

    let target = find(&scan, &crm.join("target"));
    assert_eq!(target.kind, Kind::CargoTarget);
    assert!(target.safe);

    let venv = find(&scan, &pdf.join(".venv"));
    assert_eq!(venv.kind, Kind::PythonVenv);
    assert_eq!(venv.restore_command.as_deref(), Some("uv sync"));
    let pyc = find(&scan, &pdf.join("app/__pycache__"));
    assert_eq!(pyc.kind, Kind::PyCache);

    for p in ["notes/target", "site/build", "loose/node_modules"] {
        assert!(!has(&scan, &fx.projects.join(p)), "{p} is not litter");
    }

    // Totals add up, and items in kept copies are counted once.
    let t = &scan.summary.totals;
    assert_eq!(t.copies.count, 4);
    assert_eq!(t.copies.kept_count, 2);
    assert_eq!(scan.summary.found_bytes, t.copies.bytes + t.packages.bytes + t.builds.bytes);
    assert!(scan.summary.folders_checked > 10);
    assert_eq!(scan.summary.repos_seen, 2);

    // Ids are stable from scan to scan.
    let again = agent_litter::scan(&opts(&fx), &Progress::new());
    let ids = |s: &ScanResult| {
        let mut v: Vec<String> = s.items.iter().map(|i| i.id.clone()).collect();
        v.sort();
        v
    };
    assert_eq!(ids(&scan), ids(&again));

    // JSON has the documented top-level shape.
    let json: serde_json::Value = serde_json::to_value(&scan).expect("json");
    assert_eq!(json["schema"], 1);
    assert!(json["items"][0]["id"].is_string());
    assert!(json.get("issued").is_none(), "the internal registry never leaves the process");
}

#[test]
fn dry_run_deletes_nothing() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    fx.tiny_crm();
    let scan = scan(&opts(&fx), &Progress::new());
    // Everything is fresh, so ask for the recent ones too: the dry run must still delete nothing.
    let report = clean(&scan, &CleanOptions { include_recent: true, ..CleanOptions::default() }, &CleanProgress::new());
    assert!(report.dry_run);
    assert!(report.results.iter().any(|r| r.outcome == Outcome::WouldDelete));
    assert!(report.results.iter().all(|r| r.outcome != Outcome::Deleted));
    assert_eq!(report.freed_bytes, 0);
    for i in &scan.items {
        assert!(i.path.exists(), "{} must still exist after a dry run", i.path.display());
    }
    assert!(linkbin.join("node_modules/left-pad/index.js").exists());
}

#[test]
fn clean_deletes_only_chosen_safe_items() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let (crm, codex) = fx.tiny_crm();
    // A link inside node_modules that points at a precious folder outside.
    let linked = dir_link(&linkbin.join("node_modules/linked-pkg"), &fx.precious);
    // A read-only file inside node_modules.
    let ro = linkbin.join("node_modules/left-pad/readonly.txt");
    write(&ro, "read only");
    let mut perm = std::fs::metadata(&ro).expect("md").permissions();
    perm.set_readonly(true);
    std::fs::set_permissions(&ro, perm).expect("readonly");

    let scan = scan(&opts(&fx), &Progress::new());
    let wt = linkbin.join(".claude").join("worktrees");
    let pick = |p: &Path| find(&scan, p).id.clone();
    let ids = vec![
        pick(&linkbin.join("node_modules")),
        pick(&wt.join("fix-login")),
        pick(&codex),
        pick(&wt.join("dirty")),
        "pkg-000000000000".to_string(),
    ];
    let report = clean(&scan, &CleanOptions { dry_run: false, ids: Some(ids.clone()), categories: None, include_recent: false }, &CleanProgress::new());
    let outcome = |id: &str| report.results.iter().find(|r| r.id == id).map(|r| (r.outcome, r.message.clone()));

    assert_eq!(outcome(&ids[0]).map(|o| o.0), Some(Outcome::Deleted), "{:?}", outcome(&ids[0]));
    assert!(!linkbin.join("node_modules").exists());
    assert!(fx.precious.join("keep-me.txt").exists(), "links are removed, never followed");
    if linked {
        assert!(fx.precious.is_dir());
    }

    assert_eq!(outcome(&ids[1]).map(|o| o.0), Some(Outcome::Deleted), "{:?}", outcome(&ids[1]));
    assert!(!wt.join("fix-login").exists());
    let list = git(&linkbin, &["worktree", "list", "--porcelain"], None);
    assert!(!list.contains("fix-login"), "git forgot the worktree: {list}");
    assert!(git(&linkbin, &["branch", "--list", "fix-login"], None).contains("fix-login"), "the branch stays");

    assert_eq!(outcome(&ids[2]).map(|o| o.0), Some(Outcome::Deleted), "{:?}", outcome(&ids[2]));
    assert!(!codex.exists());
    assert!(!git(&crm, &["worktree", "list", "--porcelain"], None).contains("a41f"));

    let (o, msg) = outcome(&ids[3]).expect("dirty copy reported");
    assert_eq!(o, Outcome::Skipped);
    assert_eq!(msg.as_deref(), Some("1 changed file exists only here."));
    assert!(wt.join("dirty/src/new-idea.js").exists());

    assert_eq!(outcome(&ids[4]).map(|o| o.0), Some(Outcome::Skipped));

    // Not chosen: untouched.
    assert!(linkbin.join("dist/index.html").exists());
    assert!(crm.join("target/debug/tiny-crm.bin").exists());
    assert!(wt.join("ahead/src/feature.js").exists());
    assert!(linkbin.join("src/main.js").exists());
    assert_eq!(report.failed, 0);
    assert!(report.freed_bytes >= 32_000);
}

#[test]
fn clean_uses_the_scanned_path_not_a_tampered_one() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let mut scan = scan(&opts(&fx), &Progress::new());
    let idx = scan.items.iter().position(|i| same_path(&i.path, &linkbin.join("dist"))).expect("dist");
    // A front end bug rewrites the path to a precious folder.
    scan.items[idx].path = fx.precious.clone();
    let id = scan.items[idx].id.clone();
    let report = clean(&scan, &CleanOptions { dry_run: false, ids: Some(vec![id]), categories: None, include_recent: false }, &CleanProgress::new());
    assert_eq!(report.deleted, 1);
    assert!(fx.precious.join("keep-me.txt").exists());
    assert!(!linkbin.join("dist").exists(), "only the scanned path went");
}

#[test]
fn guard_refuses_on_fixture_paths() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let (crm, _) = fx.tiny_crm();
    let env = GuardEnv::offline(&fx.home);

    // A repo root is never "packages" or "build output".
    assert!(!verdict(&linkbin, Kind::NodeModules, &env).allowed);
    assert!(!verdict(&crm, Kind::CargoTarget, &env).allowed);
    // Wrong kind for the folder.
    assert!(!verdict(&linkbin.join("dist"), Kind::NodeModules, &env).allowed);
    // A normal project folder is not an agent copy, even with .git.
    assert!(!verdict(&crm, Kind::AgentCopy, &env).allowed);
    // The main repo hosting worktrees is refused even if placed oddly.
    assert!(!verdict(&fx.home, Kind::AgentCopy, &env).allowed);
    // Missing folder.
    assert!(!verdict(&linkbin.join("no-such-dir"), Kind::NodeModules, &env).allowed);
    // Fake home itself and the worktrees container.
    assert!(!verdict(&fx.home, Kind::NodeModules, &env).allowed);
    assert!(!verdict(&linkbin.join(".claude").join("worktrees"), Kind::AgentCopy, &env).allowed);
    // A node_modules that is really a link to somewhere else.
    let junk = fx.projects.join("junk");
    write(&junk.join("package.json"), "{}");
    if dir_link(&junk.join("node_modules"), &fx.precious) {
        let v = verdict(&junk.join("node_modules"), Kind::NodeModules, &env);
        assert!(!v.allowed);
        assert!(v.reason.unwrap_or_default().contains("link"));
        let scan = scan(&opts(&fx), &Progress::new());
        assert!(!has(&scan, &junk.join("node_modules")), "links are never items");
    }
    // A tracked dist folder is code.
    write(&crm.join("package.json"), r#"{"scripts":{"build":"tsup"}}"#);
    write(&crm.join("dist/lib.js"), "published");
    commit_all(&crm, "ship dist", None);
    let v = verdict(&crm.join("dist"), Kind::JsDist, &env);
    assert!(!v.allowed);
    assert_eq!(v.reason.as_deref(), Some("It is saved in git, so it counts as code, not leftovers."));
    // Allowed when everything fits.
    assert!(verdict(&linkbin.join("node_modules"), Kind::NodeModules, &env).allowed);
}

#[test]
fn folders_in_use_are_kept() {
    let fx = Fixture::new();
    let pdf = fx.pdf_chat();
    // Our own child process, working inside the venv (outside any git repo, so
    // git keeps that working folder), waiting on stdin.
    let busy = pdf.join(".venv").join("lib");
    let mut child = std::process::Command::new("git")
        .args(["hash-object", "--stdin"])
        .current_dir(&busy)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .spawn()
        .expect("spawn");
    std::thread::sleep(std::time::Duration::from_millis(300));
    let scan = scan(&opts(&fx), &Progress::new());
    let venv = find(&scan, &pdf.join(".venv"));
    let _ = child.kill();
    let _ = child.wait();
    assert!(!venv.safe, "a process works inside it");
    assert!(venv.kept_reason.as_deref().unwrap_or_default().contains("working inside"), "{:?}", venv.kept_reason);
    // Once it is gone, the folder is offered again.
    let after = agent_litter::scan(&opts(&fx), &Progress::new());
    assert!(find(&after, &pdf.join(".venv")).safe);
}

#[test]
fn graveyard_reads_causes_of_death() {
    let fx = Fixture::new();
    let mk = |name: &str, commits: &[(&str, &str)], readme: bool| {
        let p = fx.projects.join(name);
        new_repo(&p);
        if readme {
            write(&p.join("README.md"), "# hi");
        }
        for (i, (msg, date)) in commits.iter().enumerate() {
            write(&p.join(format!("f{i}.txt")), msg);
            commit_all(&p, msg, Some(date));
        }
        p
    };
    let weather = mk("weather-ai", &[("init", "2026-09-11T20:00:00+02:00"), ("add api key", "2026-09-12T18:00:00+02:00")], true);
    blob(&weather.join("node_modules/x/index.js"), 20_000);
    write(&weather.join("package.json"), "{}");
    mk("recipe-gpt", &[("initial commit", "2026-07-08T10:00:00+02:00")], true);
    mk(
        "saas-kit",
        &[
            ("starter", "2026-04-20T10:00:00+02:00"),
            ("fix", "2026-05-10T10:00:00+02:00"),
            ("fix", "2026-05-12T10:00:00+02:00"),
            ("fix", "2026-05-18T10:00:00+02:00"),
        ],
        true,
    );
    let crm = mk("tiny-crm", &[("crm in rust", "2026-06-03T10:00:00+02:00"), ("search", "2026-06-25T03:12:00+02:00")], true);
    // A worktree of it somewhere else is a copy, not a project with its own grave.
    git(&crm, &["worktree", "add", "-q", "-b", "hotfix", &fx.projects.join("crm-hotfix").to_string_lossy()], None);
    mk("pdf-chat", &[("initial", "2026-08-01T10:00:00+02:00"), ("better prompts", "2026-08-13T10:00:00+02:00")], false);
    mk("landing-v2", &[("new landing", "2026-02-02T10:00:00+01:00"), ("hero tweaks", "2026-02-19T10:00:00+01:00")], true);
    mk("landing-v3", &[("start over", "2026-02-21T10:00:00+01:00"), ("hero", "2026-03-01T10:00:00+01:00")], true);
    // Someone else's code with a remote: not a grave of yours.
    let other = mk("someone-elses-lib", &[("v1.0", "2026-01-01T10:00:00+01:00")], true);
    git(&other, &["remote", "add", "origin", "https://example.invalid/lib.git"], None);
    git(&other, &["-c", "user.name=Someone Else", "-c", "user.email=someone@example.invalid", "commit", "-q", "--allow-empty", "--amend", "--reset-author", "-m", "v1.0"], Some("2026-01-01T10:00:00+01:00"));

    let scan = scan(&opts(&fx), &Progress::new());
    let now = scan.scanned_at + 400 * 86_400;
    let g = graveyard(&scan, &GraveOptions { days: 30, now: Some(now) });
    let grave = |n: &str| g.graves.iter().find(|x| x.name == n).unwrap_or_else(|| panic!("no grave for {n}: {:?}", g.graves.iter().map(|x| &x.name).collect::<Vec<_>>()));

    let w = grave("weather-ai");
    assert_eq!(w.cause.text, "Born and abandoned in the same weekend.");
    assert_eq!(w.last_words.as_deref(), Some("add api key"));
    assert_eq!(w.first_words.as_deref(), Some("init"));
    assert_eq!(w.lifespan_days, Some(0));
    assert!(w.packages_bytes >= 20_000);
    assert_eq!(w.item_ids.len(), 1);
    assert_eq!(grave("recipe-gpt").cause.text, "Only ever had one commit: \"initial commit\".");
    assert_eq!(grave("saas-kit").cause.text, "The last 3 commits were all called \"fix\".");
    assert_eq!(grave("tiny-crm").cause.text, "Last commit at 3:12 am. Then silence.");
    assert_eq!(grave("pdf-chat").cause.text, "Never had a README. Nobody ever found out what it was for.");
    assert_eq!(grave("landing-v2").cause.text, "Replaced by landing-v3 2 days later.");
    let me = std::process::Command::new("git").args(["config", "--global", "user.email"]).output().ok();
    if me.is_some_and(|o| !o.stdout.is_empty()) {
        assert!(g.graves.iter().all(|x| x.name != "someone-elses-lib"), "other people's clones are not graves");
        assert_eq!(g.not_yours, 1);
    }
    assert!(g.graves.iter().all(|x| x.name != "crm-hotfix"));
    // Newest death first.
    let times: Vec<i64> = g.graves.iter().map(|x| x.last_commit.unwrap_or(x.last_touched)).collect();
    assert!(times.windows(2).all(|w| w[0] >= w[1]));

    // With today's date nothing has been quiet for 30 days: the files were just written.
    let live = graveyard(&scan, &GraveOptions::default());
    assert!(live.graves.is_empty());
}

#[test]
fn fresh_release_builds_stay_and_old_ones_go() {
    let fx = Fixture::new();
    let (crm, _) = fx.tiny_crm();
    let rel = crm.join("target").join("release");
    blob(&rel.join("tiny-crm.exe"), 50_000);
    let scan1 = scan(&opts(&fx), &Progress::new());
    let target = find(&scan1, &crm.join("target"));
    let release = find(&scan1, &rel);
    assert_eq!(release.kind, Kind::CargoRelease);
    assert!(!release.safe);
    assert!(release.kept_reason.as_deref().unwrap_or_default().contains("A program you built may still run from here"));
    assert!(target.safe);
    assert_eq!(target.excludes.len(), 1);
    assert!(target.size_bytes < 90_000, "the release build is not counted in the target");
    // Cleaning the target keeps the fresh release build.
    let r = clean(&scan1, &CleanOptions { dry_run: false, ids: Some(vec![target.id.clone()]), categories: None, include_recent: true }, &CleanProgress::new());
    assert_eq!(r.deleted, 1, "{r:?}");
    assert!(!crm.join("target/debug").exists());
    assert!(rel.join("tiny-crm.exe").exists());

    // Built 40 days ago: one item again, offered whole.
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(40 * 86_400);
    std::fs::File::options().write(true).open(rel.join("tiny-crm.exe")).expect("open").set_modified(old).expect("mtime");
    write(&crm.join("target/CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55");
    let scan2 = scan(&opts(&fx), &Progress::new());
    assert!(!has(&scan2, &rel), "old release builds are part of the target");
    let t2 = find(&scan2, &crm.join("target"));
    assert!(t2.excludes.is_empty());
    assert!(t2.safe);
}

#[test]
fn worktrees_outside_agent_folders_are_copies_from_an_unknown_tool() {
    let fx = Fixture::new();
    let (crm, _) = fx.tiny_crm();
    let wt = fx.projects.join("crm-wt").join("experiment");
    std::fs::create_dir_all(wt.parent().expect("parent")).expect("mkdir");
    git(&crm, &["worktree", "add", "-q", "--detach", &wt.to_string_lossy()], None);
    let scan = scan(&opts(&fx), &Progress::new());
    let c = find(&scan, &wt);
    assert_eq!(c.kind, Kind::AgentCopy);
    assert_eq!(c.agent, Some(Agent::Unknown));
    assert!(c.safe, "{:?}", c.kept_reason);
    assert!(c.recent && !c.preselect, "made just now: shown, not picked");
    let r = clean(&scan, &CleanOptions { dry_run: false, ids: Some(vec![c.id.clone()]), categories: None, include_recent: false }, &CleanProgress::new());
    assert_eq!(r.deleted, 1, "{r:?}");
    assert!(!wt.exists());
    assert!(!git(&crm, &["worktree", "list"], None).contains("experiment"));
}
