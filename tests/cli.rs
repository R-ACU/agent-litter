//! The command line, run against throwaway fixtures with a fake home
//! (`--home`), so it never looks at or touches real agent folders.

mod common;

use common::*;
use std::io::{BufRead, BufReader};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

fn cli(fx: &Fixture, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_agent-litter"))
        .args(args)
        .arg("--home")
        .arg(&fx.home)
        .arg("--root")
        .arg(&fx.projects)
        .stdin(Stdio::null())
        .output()
        .expect("run cli")
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

#[test]
fn scan_json_and_clean_flow() {
    let fx = Fixture::new();
    let linkbin = fx.linkbin();
    let (crm, _) = fx.tiny_crm();

    let out = cli(&fx, &["scan", "--json", "--no-servers"]);
    assert!(out.status.success());
    let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("valid json");
    assert_eq!(json["schema"], 1);
    let items = json["items"].as_array().expect("items");
    assert!(items.iter().any(|i| i["kind"] == "node_modules" && i["safe"] == true));
    assert!(items.iter().any(|i| i["kind"] == "agent_copy" && i["agent"] == "Claude Code" && i["safe"] == false));

    let human = text(&cli(&fx, &["scan", "--no-servers"]));
    assert!(human.contains("Agent copies") && human.contains("Nothing was deleted"), "{human}");

    // Plain `clean` is a dry run.
    let dry = cli(&fx, &["clean"]);
    assert!(dry.status.success());
    assert!(text(&dry).contains("Dry run: nothing was deleted."), "{}", text(&dry));
    assert!(linkbin.join("node_modules").exists() && crm.join("target").exists());

    // Everything here was made this week, so a plain clean picks nothing.
    let none = cli(&fx, &["clean", "--yes", "--only", "packages", "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&none.stdout).expect("json");
    assert_eq!(report["deleted"], 0);
    assert!(linkbin.join("node_modules").exists());

    // Only packages, for real, including what was used this week.
    let real = cli(&fx, &["clean", "--yes", "--only", "packages", "--include-recent", "--json"]);
    assert!(real.status.success(), "{}", String::from_utf8_lossy(&real.stderr));
    let report: serde_json::Value = serde_json::from_slice(&real.stdout).expect("json");
    assert_eq!(report["dry_run"], false);
    assert!(!linkbin.join("node_modules").exists());
    assert!(crm.join("target").exists(), "builds were not asked for");
    assert!(linkbin.join(".claude/worktrees/fix-login").exists(), "copies were not asked for");
    assert!(!linkbin.join(".claude/worktrees/dirty/node_modules").exists(), "packages inside a kept copy go too");
    assert!(linkbin.join(".claude/worktrees/dirty/src/new-idea.js").exists());

    // Explicit ids, including one that does not exist.
    let target_id = {
        let out = cli(&fx, &["scan", "--json", "--no-servers"]);
        let json: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
        json["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|i| i["kind"] == "cargo_target")
            .and_then(|i| i["id"].as_str())
            .expect("target id")
            .to_string()
    };
    let ids = format!("{target_id},bld-ffffffffffff");
    let out = cli(&fx, &["clean", "--yes", "--ids", &ids, "--json"]);
    let report: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    assert_eq!(report["deleted"], 1);
    assert_eq!(report["skipped"], 1);
    assert!(!crm.join("target").exists());
    assert!(crm.join("src/main.rs").exists());

    let bad = cli(&fx, &["clean", "--only", "everything"]);
    assert!(!bad.status.success());
}

fn node_available() -> bool {
    Command::new("node").arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|s| s.success())
}

/// Starts our own dummy preview server and stops it through the CLI. The
/// only process that can be stopped is the one this test started.
#[test]
fn stop_our_own_dummy_server() {
    if !node_available() {
        eprintln!("node not installed; skipping the stop test");
        return;
    }
    let fx = Fixture::new();
    let proj = fx.projects.join("habit-buddy");
    write(&proj.join("package.json"), r#"{"name":"habit-buddy","scripts":{"dev":"node server.js"}}"#);
    write(
        &proj.join("server.js"),
        "const s = require('http').createServer((q, r) => r.end('ok'));\n\
         s.listen(0, '127.0.0.1', () => console.log(s.address().port));\n",
    );
    let mut child = Command::new("node")
        .arg("server.js")
        .current_dir(&proj)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("start node");
    let mut line = String::new();
    BufReader::new(child.stdout.take().expect("stdout")).read_line(&mut line).expect("port line");
    let port: u16 = line.trim().parse().expect("port");

    // Make sure the server on that port is our child before anything is stopped.
    let opts = agent_litter::ScanOptions {
        roots: vec![],
        home: fx.home.clone(),
        agent_locations: false,
        files: false,
        servers: true,
        threads: None,
    };
    let scan = agent_litter::scan(&opts, &agent_litter::Progress::new());
    let item = scan.items.iter().find(|i| i.server.as_ref().is_some_and(|s| s.port == port));
    let Some(item) = item.filter(|i| i.server.as_ref().is_some_and(|s| s.pid == child.id())) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("our dummy server on port {port} was not found as pid {}", child.id());
    };
    assert!(item.safe, "{:?}", item.kept_reason);
    assert_eq!(item.project.as_ref().map(|p| p.name.as_str()), Some("habit-buddy"));
    assert_eq!(item.restore_command.as_deref(), Some("npm run dev"));

    let port_s = port.to_string();
    // Without --yes and without a terminal it refuses.
    let refused = cli(&fx, &["stop", &port_s]);
    assert!(!refused.status.success());
    assert!(child.try_wait().expect("poll").is_none(), "still running");

    let out = cli(&fx, &["stop", &port_s, "--yes", "--json"]);
    let r: serde_json::Value = serde_json::from_slice(&out.stdout).expect("json");
    let t = Instant::now();
    let exited = loop {
        if child.try_wait().expect("poll").is_some() {
            break true;
        }
        if t.elapsed() > Duration::from_secs(5) {
            break false;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    if !exited {
        let _ = child.kill();
        let _ = child.wait();
    }
    assert_eq!(r["outcome"], "stopped", "{r}");
    assert!(exited, "the dummy server stopped");

    // Nothing on that port any more.
    let again = cli(&fx, &["stop", &port_s, "--yes"]);
    assert!(!again.status.success());
}
