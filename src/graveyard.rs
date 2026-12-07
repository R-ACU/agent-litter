//! The graveyard: repos nobody touched for a while, as tombstones with
//! last words and a cause of death read from git.

use crate::fmt::{days_from_civil, weekday};
use crate::git;
use crate::model::*;
use crate::paths::{display_path, name_of, same_or_inside};
use crate::SCHEMA_VERSION;
use rayon::prelude::*;
use std::collections::HashMap;
use std::fs;
use std::path::Path;

#[derive(Clone, Debug)]
pub struct GraveOptions {
    /// A repo is dead after this many days without any activity.
    pub days: u32,
    /// "Now" in Unix seconds; `None` uses the scan time.
    pub now: Option<i64>,
}

impl Default for GraveOptions {
    fn default() -> GraveOptions {
        GraveOptions { days: 30, now: None }
    }
}

/// One commit, as the graveyard needs it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Commit {
    pub time: i64,
    /// Hour and minute in the author's own time zone.
    pub local_hm: Option<(u32, u32)>,
    /// Day count of the author's local date.
    pub local_day: Option<i64>,
    pub email: String,
    pub name: String,
    pub subject: String,
    pub by_agent: bool,
}

/// What git knows about a repo.
#[derive(Clone, Debug, Default)]
pub struct Facts {
    pub commits: u64,
    /// Newest first, at most 200.
    pub recent: Vec<Commit>,
    /// Time and subject of the first commit.
    pub root: Option<(i64, String)>,
    pub has_readme: bool,
    pub has_remote: bool,
}

const AGENT_WORDS: &[&str] = &[
    "claude", "anthropic", "codex", "openai", "cursor", "copilot", "devin", "aider", "gemini", "[bot]", "windsurf",
];

fn parse_commit(rec: &str) -> Option<Commit> {
    let f: Vec<&str> = rec.trim_start_matches(['\n', '\r']).split('\x1f').collect();
    if f.len() < 6 {
        return None;
    }
    let time = f[0].trim().parse().ok()?;
    let iso = f[1].trim();
    let local_hm = (iso.len() >= 16).then(|| Some((iso.get(11..13)?.parse().ok()?, iso.get(14..16)?.parse().ok()?))).flatten();
    let local_day = (iso.len() >= 10)
        .then(|| Some(days_from_civil(iso.get(0..4)?.parse().ok()?, iso.get(5..7)?.parse().ok()?, iso.get(8..10)?.parse().ok()?)))
        .flatten();
    let (email, name, subject, trailers) = (f[2].trim(), f[3].trim(), f[4].trim(), f[5].to_lowercase());
    let who = format!("{} {}", email.to_lowercase(), name.to_lowercase());
    let by_agent = AGENT_WORDS.iter().any(|w| who.contains(w) || trailers.contains(w));
    Some(Commit { time, local_hm, local_day, email: email.into(), name: name.into(), subject: subject.into(), by_agent })
}

/// Reads the facts with a few git calls.
pub fn facts(repo: &Path) -> Facts {
    let mut f = Facts::default();
    let fmt = "--format=%at%x1f%aI%x1f%ae%x1f%an%x1f%s%x1f%(trailers:key=Co-authored-by,valueonly,separator=%x2c)%x1e";
    if let Some(out) = git::ok(repo, &["log", "--branches", "--date-order", "-n", "200", fmt]) {
        f.recent = out.split('\x1e').filter_map(parse_commit).collect();
    }
    f.commits = git::ok(repo, &["rev-list", "--count", "--branches"]).and_then(|s| s.trim().parse().ok()).unwrap_or(0);
    if f.commits > 0 {
        f.root = git::ok(repo, &["log", "--branches", "--max-parents=0", "--format=%at%x1f%s"]).and_then(|out| {
            out.lines()
                .filter_map(|l| {
                    let (t, s) = l.split_once('\x1f')?;
                    Some((t.trim().parse::<i64>().ok()?, s.trim().to_string()))
                })
                .min_by_key(|(t, _)| *t)
        });
        f.has_readme = git::ok(repo, &["log", "--branches", "-1", "--format=%h", "--", ":(icase)readme*"])
            .is_some_and(|s| !s.trim().is_empty());
    }
    if !f.has_readme {
        f.has_readme = fs::read_dir(repo).is_ok_and(|rd| {
            rd.flatten().any(|e| e.file_name().to_string_lossy().to_lowercase().starts_with("readme"))
        });
    }
    f.has_remote = fs::read_to_string(repo.join(".git").join("config")).is_ok_and(|c| c.contains("[remote \""));
    f
}

/// Reads `[user] email/name` from a git config file.
fn config_identity(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut in_user = false;
    for line in text.lines() {
        let l = line.trim();
        if l.starts_with('[') {
            in_user = l.eq_ignore_ascii_case("[user]");
        } else if in_user {
            if let Some((k, v)) = l.split_once('=') {
                if matches!(k.trim().to_lowercase().as_str(), "email" | "name") {
                    out.push(v.trim().trim_matches('"').to_lowercase());
                }
            }
        }
    }
    out
}

/// Who "you" are: the global git identity, identities set in any scanned
/// repo, and the authors of repos that were never pushed anywhere.
fn identities(repos: &[&RepoSeen], looked: &[(&RepoSeen, Facts)]) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for k in ["user.email", "user.name"] {
        if let Some(v) = git::ok(Path::new("."), &["config", "--global", k]) {
            ids.push(v.trim().to_lowercase());
        }
    }
    for r in repos {
        if let Ok(text) = fs::read_to_string(r.path.join(".git").join("config")) {
            ids.extend(config_identity(&text));
        }
    }
    for (_, f) in looked {
        if !f.has_remote {
            for c in &f.recent {
                ids.push(c.email.to_lowercase());
                ids.push(c.name.to_lowercase());
            }
        }
    }
    ids.retain(|s| !s.is_empty());
    ids.sort();
    ids.dedup();
    ids
}

/// Strips version-ish endings so `landing-v2` and `landing-v3` compare equal.
pub fn stem(name: &str) -> String {
    let mut s = name.to_lowercase();
    loop {
        let before = s.clone();
        for suffix in ["-new", "_new", "-next", "-final", "-copy", "-old", "-rewrite", "-redo", "-clean", " (1)", " copy"] {
            if let Some(x) = s.strip_suffix(suffix) {
                s = x.to_string();
            }
        }
        let t = s.trim_end_matches(|c: char| c.is_ascii_digit());
        let t = t.strip_suffix('v').filter(|x| x.ends_with(['-', '_', '.'])).unwrap_or(t);
        s = t.trim_end_matches(['-', '_', '.', ' ']).to_string();
        if s == before {
            return s;
        }
    }
}

fn days_word(n: i64) -> String {
    match n {
        0 => "the same day".into(),
        1 => "a day later".into(),
        n => format!("{n} days later"),
    }
}

const DEPLOY_WORDS: &[&str] = &["deploy", "vercel", "netlify", "go live", "launch", "ship it", "shipped", "production"];
const WIP_WORDS: &[&str] = &[
    "wip", "tmp", "temp", "test", "testing", "asdf", "update", "updates", "changes", "stuff", ".", "...", "minor",
    "save", "checkpoint", "work in progress", "progress",
];

fn clue(code: &str, text: String) -> Clue {
    Clue { code: code.into(), text }
}

/// Every clue that fits, most telling first.
pub fn clues(f: &Facts, replaced_by: Option<(&str, i64)>) -> Vec<Clue> {
    let mut out = Vec::new();
    if f.commits == 0 {
        out.push(clue("no_commits", "Never got a single commit.".into()));
        return out;
    }
    let last = f.recent.first();
    let last_words = last.map(|c| c.subject.clone()).unwrap_or_default();
    let lw = last_words.to_lowercase();
    if f.commits == 1 {
        out.push(clue("one_commit", format!("Only ever had one commit: \"{last_words}\".")));
    }
    if let Some(l) = last {
        let first_deploy = f
            .recent
            .iter()
            .rev()
            .find(|c| DEPLOY_WORDS.iter().any(|w| c.subject.to_lowercase().contains(w)));
        if let (Some(d), Some((born, _))) = (first_deploy, &f.root) {
            // It had a life before the deploy, then stopped within a day of it.
            let gap = (l.time - d.time) / 86_400;
            if d.time - born >= 86_400 && d.time <= l.time && gap <= 1 {
                let text = if gap == 0 { "Died the same day as its first deploy." } else { "Died the day after its first deploy." };
                out.push(clue("after_deploy", text.into()));
            }
        }
    }
    if let Some((name, gap)) = replaced_by {
        out.push(clue("replaced", format!("Replaced by {name} {}.", days_word(gap.max(0)))));
    }
    if ["almost", "nearly", "should work", "kinda works", "sort of works"].iter().any(|w| lw.contains(w)) {
        out.push(clue("almost", "It almost worked. The last commit says so, and nothing came after.".into()));
    }
    let streak = f.recent.iter().take_while(|c| {
        let s = c.subject.to_lowercase();
        s.starts_with("fix") || s.starts_with("bugfix") || s.starts_with("hotfix")
    });
    let (n, exact) = streak.fold((0, true), |(n, e), c| (n + 1, e && c.subject.trim().eq_ignore_ascii_case("fix")));
    if n >= 3 {
        let text = if exact {
            format!("The last {n} commits were all called \"fix\".")
        } else {
            format!("The last {n} commits were all fixes.")
        };
        out.push(clue("fix_streak", text));
    }
    let share = agent_share(f);
    if f.recent.len() >= 5 && share >= 0.8 {
        out.push(clue("agents", format!("Agents wrote {:.0}% of its commits. Then they stopped too.", share * 100.0)));
    }
    if let Some((h, m)) = last.and_then(|c| c.local_hm) {
        if h < 5 {
            let h12 = if h == 0 { 12 } else { h };
            out.push(clue("night", format!("Last commit at {h12}:{m:02} am. Then silence.")));
        }
    }
    if WIP_WORDS.contains(&lw.trim()) {
        out.push(clue("wip", format!("Last commit: \"{last_words}\". It stayed in progress forever.")));
    }
    if lw.contains("rename") {
        out.push(clue("renamed", "Its last act was a rename. The new name did not save it.".into()));
    }
    if let (Some((born, _)), Some(l)) = (&f.root, last) {
        let days = (l.time - born) / 86_400;
        if f.commits > 1 && days <= 2 {
            let first_day = f.recent.last().and_then(|c| c.local_day);
            let last_day = l.local_day;
            let weekend = match (first_day, last_day) {
                (Some(a), Some(b)) => weekday(a) >= 4 && weekday(b) >= 5 && b - a <= 2,
                _ => false,
            };
            let text = if weekend {
                "Born and abandoned in the same weekend.".to_string()
            } else if days == 0 {
                "Born and abandoned on the same day.".to_string()
            } else {
                "Born and abandoned within two days.".to_string()
            };
            out.push(clue("short_life", text));
        }
    }
    if !f.has_readme {
        out.push(clue("no_readme", "Never had a README. Nobody ever found out what it was for.".into()));
    }
    if out.is_empty() {
        let text = if last_words.is_empty() { "It went quiet.".into() } else { format!("It went quiet after \"{last_words}\".") };
        out.push(clue("quiet", text));
    }
    out
}

pub fn agent_share(f: &Facts) -> f64 {
    if f.recent.is_empty() {
        return 0.0;
    }
    f.recent.iter().filter(|c| c.by_agent).count() as f64 / f.recent.len() as f64
}

fn is_mine(f: &Facts, ids: &[String]) -> bool {
    if !f.has_remote || f.recent.is_empty() || ids.is_empty() {
        return true;
    }
    f.recent.iter().any(|c| ids.contains(&c.email.to_lowercase()) || ids.contains(&c.name.to_lowercase()))
}

/// Builds the graveyard from the repos a scan walked through.
pub fn graveyard(scan: &ScanResult, opts: &GraveOptions) -> Graveyard {
    let now = opts.now.unwrap_or(scan.scanned_at);
    let cutoff = now - i64::from(opts.days) * 86_400;
    let projects: Vec<&RepoSeen> = scan.repos.iter().filter(|r| !r.tool_or_copy).collect();
    let quiet: Vec<&RepoSeen> = projects.iter().copied().filter(|r| r.newest.unwrap_or(0) < cutoff).collect();
    let looked: Vec<(&RepoSeen, Facts)> = quiet.par_iter().map(|r| (*r, facts(&r.path))).collect();
    let id = identities(&projects, &looked);

    let mut not_yours = 0;
    let mut dead: Vec<(&RepoSeen, Facts, i64)> = Vec::new();
    for (r, f) in looked {
        let last_commit = f.recent.first().map(|c| c.time);
        let touched = r.newest.unwrap_or(0).max(last_commit.unwrap_or(0));
        if touched >= cutoff {
            continue;
        }
        if !is_mine(&f, &id) {
            not_yours += 1;
            continue;
        }
        dead.push((r, f, touched));
    }

    // Newer repos with the same name stem may have replaced a dead one.
    let mut by_stem: HashMap<String, Vec<&RepoSeen>> = HashMap::new();
    for r in &projects {
        let s = stem(&name_of(&r.path));
        if s.len() >= 3 {
            by_stem.entry(s).or_default().push(r);
        }
    }
    let born_cache: HashMap<&Path, Option<i64>> = {
        let wanted: Vec<&RepoSeen> = dead
            .iter()
            .filter_map(|(r, _, _)| by_stem.get(&stem(&name_of(&r.path))))
            .filter(|v| v.len() > 1)
            .flatten()
            .copied()
            .collect();
        wanted
            .par_iter()
            .map(|r| {
                let born = git::ok(&r.path, &["log", "--branches", "--max-parents=0", "--format=%at"])
                    .and_then(|s| s.lines().filter_map(|l| l.trim().parse::<i64>().ok()).min());
                (r.path.as_path(), born)
            })
            .collect()
    };

    let mut graves: Vec<Grave> = dead
        .into_iter()
        .map(|(r, f, touched)| {
            let name = name_of(&r.path);
            let born = f.root.as_ref().map(|(t, _)| *t);
            let last_commit = f.recent.first().map(|c| c.time);
            let replaced = by_stem.get(&stem(&name)).and_then(|others| {
                let died = last_commit?;
                others
                    .iter()
                    .filter(|o| o.path != r.path)
                    .filter_map(|o| Some((o, born_cache.get(o.path.as_path()).copied().flatten()?)))
                    .filter(|(_, ob)| *ob + 86_400 > died && born.is_none_or(|b| *ob > b))
                    .min_by_key(|(_, ob)| *ob)
                    .map(|(o, ob)| (name_of(&o.path), (ob - died) / 86_400))
            });
            let clues = clues(&f, replaced.as_ref().map(|(n, d)| (n.as_str(), *d)));
            let inside: Vec<&Item> = scan
                .items
                .iter()
                .filter(|i| i.category != Category::Running && i.inside.is_none() && same_or_inside(&i.path, &r.path))
                .collect();
            let sum = |c: Category| inside.iter().filter(|i| i.category == c).map(|i| i.size_bytes).sum::<u64>();
            let (packages, builds, copies) = (sum(Category::Packages), sum(Category::Builds), sum(Category::Copies));
            let comes_back = packages + builds + copies;
            Grave {
                display_path: display_path(&r.path, &scan.home),
                path: r.path.clone(),
                born,
                last_commit,
                last_touched: touched,
                lifespan_days: born.zip(last_commit).map(|(b, l)| ((l - b) / 86_400).max(0)),
                commits: f.commits,
                first_words: f.root.as_ref().map(|(_, s)| s.clone()),
                last_words: f.recent.first().map(|c| c.subject.clone()),
                cause: clues[0].clone(),
                clues,
                has_readme: f.has_readme,
                agent_share: (agent_share(&f) * 100.0).round() / 100.0,
                comes_back_bytes: comes_back,
                packages_bytes: packages,
                builds_bytes: builds,
                copies_bytes: copies,
                code_bytes: r.bytes.saturating_sub(comes_back),
                item_ids: inside.iter().map(|i| i.id.clone()).collect(),
                name,
            }
        })
        .collect();
    graves.sort_by_key(|g| std::cmp::Reverse(g.last_commit.unwrap_or(g.last_touched)));
    let alive = (projects.len() - graves.len()) as u64 - not_yours;
    Graveyard {
        schema: SCHEMA_VERSION,
        days: opts.days,
        comes_back_bytes: graves.iter().map(|g| g.comes_back_bytes).sum(),
        longest_lifespan_days: graves.iter().filter_map(|g| g.lifespan_days).max(),
        graves,
        alive,
        not_yours,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(time: i64, iso: &str, subject: &str) -> Commit {
        parse_commit(&format!("{time}\x1f{iso}\x1fme@x.dev\x1fMe\x1f{subject}\x1f")).expect("parse")
    }

    #[test]
    fn stems() {
        assert_eq!(stem("landing-v2"), "landing");
        assert_eq!(stem("landing-v3"), "landing");
        assert_eq!(stem("Todo_App2"), "todo_app");
        assert_eq!(stem("portfolio-new"), "portfolio");
        assert_eq!(stem("dev"), "dev");
        assert_eq!(stem("recipe-gpt"), "recipe-gpt");
    }

    #[test]
    fn causes() {
        let day = 86_400;
        let t0 = days_from_civil(2026, 6, 3) * day;
        let one = Facts { commits: 1, recent: vec![c(t0, "2026-06-03T10:00:00+02:00", "initial commit")], root: Some((t0, "initial commit".into())), has_readme: true, has_remote: false };
        assert_eq!(clues(&one, None)[0].code, "one_commit");

        let mut fixes = Facts { commits: 20, root: Some((t0, "crm in rust".into())), has_readme: true, ..Facts::default() };
        fixes.recent = (0..4).map(|i| c(t0 + 30 * day - i * 3600, "2026-07-03T15:00:00+02:00", "fix")).collect();
        fixes.recent.push(c(t0, "2026-06-03T10:00:00+02:00", "crm in rust"));
        assert_eq!(clues(&fixes, None)[0].text, "The last 4 commits were all called \"fix\".");

        let night = Facts {
            commits: 5,
            recent: vec![c(t0 + 22 * day, "2026-06-25T03:12:00+02:00", "add search"), c(t0, "2026-06-03T10:00:00+02:00", "start")],
            root: Some((t0, "start".into())),
            has_readme: true,
            has_remote: false,
        };
        assert_eq!(clues(&night, None)[0].text, "Last commit at 3:12 am. Then silence.");

        let deploy = Facts {
            commits: 6,
            recent: vec![
                c(t0 + 10 * day, "2026-06-13T12:00:00+02:00", "tweak colors"),
                c(t0 + 9 * day, "2026-06-12T12:00:00+02:00", "first deploy"),
                c(t0, "2026-06-03T12:00:00+02:00", "quiz app"),
            ],
            root: Some((t0, "quiz app".into())),
            has_readme: true,
            has_remote: false,
        };
        assert_eq!(clues(&deploy, None)[0].text, "Died the day after its first deploy.");

        let fri = days_from_civil(2026, 9, 11) * day; // a Friday
        let weekend = Facts {
            commits: 3,
            recent: vec![c(fri + day, "2026-09-12T18:00:00+02:00", "add api key"), c(fri, "2026-09-11T20:00:00+02:00", "init")],
            root: Some((fri, "init".into())),
            has_readme: true,
            has_remote: false,
        };
        assert_eq!(clues(&weekend, None)[0].text, "Born and abandoned in the same weekend.");

        let replaced = clues(&deploy, Some(("landing-v3", 2)));
        assert!(replaced.iter().any(|c| c.text == "Replaced by landing-v3 2 days later."));

        let mut agents = Facts { commits: 10, root: Some((t0, "init".into())), has_readme: true, ..Facts::default() };
        agents.recent = (0..10)
            .map(|i| {
                let trailer = if i < 9 { "Claude <noreply@anthropic.com>" } else { "" };
                parse_commit(&format!("{}\x1f2026-06-10T12:00:00+02:00\x1fme@x.dev\x1fMe\x1fpdf export\x1f{trailer}", t0 + i))
                    .expect("parse")
            })
            .collect();
        assert_eq!(clues(&agents, None)[0].text, "Agents wrote 90% of its commits. Then they stopped too.");
    }
}
