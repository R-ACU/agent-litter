//! Recognizes regenerable folders by name and surroundings, and writes the
//! plain-language texts. The same `classify` is used by the scanner and by
//! the guard, so both always agree on what a folder is.

use crate::model::Kind;
use std::fs;
use std::path::Path;

/// Folder names that can be items. Anything else is never classified.
pub const ITEM_NAMES: &[&str] = &[
    "node_modules", ".venv", "venv", "target", ".next", ".nuxt", ".svelte-kit", ".turbo", ".parcel-cache",
    ".vite", ".expo", "__pycache__", "dist", "build",
];

const PY_MARKERS: &[&str] = &[
    "pyproject.toml", "requirements.txt", "requirements-dev.txt", "Pipfile", "setup.py", "setup.cfg", "uv.lock",
    "poetry.lock",
];

fn is_file(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.is_file())
}

/// What the folder `dir` is, judged by its name and its parent. Needs the
/// folder to exist; does not follow links.
pub fn classify(dir: &Path) -> Option<Kind> {
    let name = dir.file_name()?.to_str()?;
    let parent = dir.parent()?;
    let pkg = || is_file(&parent.join("package.json"));
    match name {
        "node_modules" if pkg() => Some(Kind::NodeModules),
        ".venv" | "venv" if is_file(&dir.join("pyvenv.cfg")) && PY_MARKERS.iter().any(|m| is_file(&parent.join(m))) => {
            Some(Kind::PythonVenv)
        }
        "target" if is_file(&dir.join("CACHEDIR.TAG")) || is_file(&parent.join("Cargo.toml")) => Some(Kind::CargoTarget),
        ".next" if pkg() => Some(Kind::NextBuild),
        ".nuxt" if pkg() => Some(Kind::NuxtBuild),
        ".svelte-kit" if pkg() => Some(Kind::SvelteKitBuild),
        ".turbo" if pkg() => Some(Kind::TurboCache),
        ".parcel-cache" if pkg() => Some(Kind::ParcelCache),
        ".vite" if pkg() => Some(Kind::ViteCache),
        ".expo" if pkg() => Some(Kind::ExpoCache),
        "__pycache__" => Some(Kind::PyCache),
        "release" if is_release_of_target(dir) => Some(Kind::CargoRelease),
        "dist" | "build" if !is_file(&dir.join("package.json")) && build_script_makes(parent, name) => {
            Some(if name == "dist" { Kind::JsDist } else { Kind::JsBuild })
        }
        _ => None,
    }
}

/// `target/release` or `target/<triple>/release` of a Cargo target.
fn is_release_of_target(dir: &Path) -> bool {
    let Some(parent) = dir.parent() else { return false };
    if classify(parent) == Some(Kind::CargoTarget) {
        return true;
    }
    let triple = parent.file_name().map(|n| n.to_string_lossy().matches('-').count() >= 2).unwrap_or(false);
    triple && parent.parent().is_some_and(|t| classify(t) == Some(Kind::CargoTarget))
}

/// Build tools and the folder they write to when not told otherwise.
const DEFAULT_OUT: &[(&str, &str)] = &[
    ("vite", "dist"),
    ("tsup", "dist"),
    ("parcel", "dist"),
    ("webpack", "dist"),
    ("rollup", "dist"),
    ("vue-cli-service", "dist"),
    ("ng build", "dist"),
    ("astro", "dist"),
    ("unbuild", "dist"),
    ("microbundle", "dist"),
    ("electron-builder", "dist"),
    ("react-scripts", "build"),
    ("docusaurus", "build"),
    ("remix", "build"),
    ("react-router build", "build"),
    ("svelte-kit", "build"),
];

/// True if `package.json` in `project` has a build script that writes `out`.
pub fn build_script_makes(project: &Path, out: &str) -> bool {
    let Ok(text) = fs::read_to_string(project.join("package.json")) else { return false };
    let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else { return false };
    let Some(scripts) = json.get("scripts").and_then(|s| s.as_object()) else { return false };
    let tsc_out = tsc_out_dir(project);
    scripts.iter().filter(|(k, _)| k.starts_with("build")).filter_map(|(_, v)| v.as_str()).any(|s| {
        let s = s.to_ascii_lowercase();
        mentions_word(&s, out)
            || DEFAULT_OUT.iter().any(|(tool, dir)| *dir == out && s.contains(tool))
            || (s.contains("tsc") && tsc_out.as_deref() == Some(out))
    })
}

/// True if the script names `dir` as a folder: `--outDir dist`, `-d build`,
/// `--outfile=dist/x.js`, `rimraf dist`, `build/` … A bare `build` subcommand
/// (`vite build`) does not count.
fn mentions_word(script: &str, dir: &str) -> bool {
    let tokens: Vec<&str> = script.split(|c: char| c.is_whitespace() || c == '&' || c == ';').filter(|t| !t.is_empty()).collect();
    tokens.iter().enumerate().any(|(i, raw)| {
        let t = raw.trim_matches(|c| c == '"' || c == '\'');
        let t = t.strip_prefix("./").unwrap_or(t);
        let prev = if i > 0 { tokens[i - 1] } else { "" };
        let as_path = t.starts_with(&format!("{dir}/")) || t.ends_with(&format!("/{dir}")) || t.contains(&format!("={dir}"));
        let bare = t == dir && (prev.starts_with('-') || matches!(prev, "rimraf" | "rm" | "del" | "del-cli" | "trash"));
        as_path || bare
    })
}

fn tsc_out_dir(project: &Path) -> Option<String> {
    let text = fs::read_to_string(project.join("tsconfig.json")).ok()?;
    let i = text.find("\"outDir\"")?;
    let rest = &text[i + 8..];
    let start = rest.find('"')? + 1;
    let end = start + rest[start..].find('"')?;
    let v = rest[start..end].trim_start_matches("./").trim_end_matches('/');
    Some(v.to_string())
}

/// JavaScript package manager of a project.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pm {
    Npm,
    Pnpm,
    Yarn,
    Bun,
}

impl Pm {
    pub fn install(self) -> &'static str {
        match self {
            Pm::Npm => "npm install",
            Pm::Pnpm => "pnpm install",
            Pm::Yarn => "yarn install",
            Pm::Bun => "bun install",
        }
    }

    pub fn run(self, script: &str) -> String {
        match self {
            Pm::Npm => format!("npm run {script}"),
            Pm::Pnpm => format!("pnpm {script}"),
            Pm::Yarn => format!("yarn {script}"),
            Pm::Bun => format!("bun run {script}"),
        }
    }
}

/// Looks for a lockfile in `project` and up to the repo root (or 4 levels).
pub fn node_pm(project: &Path) -> Pm {
    let mut dir = Some(project);
    for _ in 0..5 {
        let Some(d) = dir else { break };
        if is_file(&d.join("pnpm-lock.yaml")) {
            return Pm::Pnpm;
        }
        if is_file(&d.join("bun.lockb")) || is_file(&d.join("bun.lock")) {
            return Pm::Bun;
        }
        if is_file(&d.join("yarn.lock")) {
            return Pm::Yarn;
        }
        if is_file(&d.join("package-lock.json")) || d.join(".git").exists() {
            return Pm::Npm;
        }
        dir = d.parent();
    }
    Pm::Npm
}

/// The `dev` (or `start`) script runner for a project, if it has one.
pub fn dev_command(project: &Path) -> Option<String> {
    let text = fs::read_to_string(project.join("package.json")).ok()?;
    let json: serde_json::Value = serde_json::from_str(&text).ok()?;
    let scripts = json.get("scripts")?.as_object()?;
    let pm = node_pm(project);
    ["dev", "start", "serve", "preview"].iter().find(|s| scripts.contains_key(**s)).map(|s| {
        if *s == "start" && pm == Pm::Npm { "npm start".to_string() } else { pm.run(s) }
    })
}

fn python_restore(project: &Path) -> String {
    if is_file(&project.join("uv.lock")) {
        "uv sync".into()
    } else if is_file(&project.join("poetry.lock")) {
        "poetry install".into()
    } else if is_file(&project.join("Pipfile")) {
        "pipenv install".into()
    } else if is_file(&project.join("requirements.txt")) {
        "python -m venv .venv, then pip install -r requirements.txt".into()
    } else {
        "python -m venv .venv, then pip install -e .".into()
    }
}

/// Plain texts for a path-based item: (what it is, how it comes back, restore command).
pub fn texts(kind: Kind, dir: &Path, project_name: &str) -> (String, String, Option<String>) {
    let parent = dir.parent().unwrap_or(dir);
    let p = project_name;
    let js = |what: &str| {
        let pm = node_pm(parent);
        let cmd = dev_command(parent).unwrap_or_else(|| pm.run("dev"));
        (
            format!("{what} for {p}. The framework writes them while you work."),
            format!("Nothing is lost. It comes back the next time you run {cmd} or a build."),
            Some(cmd),
        )
    };
    match kind {
        Kind::NodeModules => {
            let cmd = node_pm(parent).install().to_string();
            (
                format!("Packages {p} downloaded from the internet (npm)."),
                format!("Nothing is lost. It comes back when you run {cmd} in {p}."),
                Some(cmd),
            )
        }
        Kind::PythonVenv => {
            let cmd = python_restore(parent);
            (
                format!("A private Python setup with the packages {p} downloaded."),
                format!("Nothing is lost. It comes back when you run {cmd} in {p}."),
                Some(cmd),
            )
        }
        Kind::CargoTarget => (
            format!("Rust build files for {p}: compiled code cargo keeps so the next build is faster."),
            "Nothing is lost. It comes back the next time you run cargo build; that first build takes longer.".into(),
            Some("cargo build".into()),
        ),
        Kind::CargoRelease => (
            format!("The finished Rust program of {p} (release build)."),
            "Nothing is lost. It comes back the next time you run cargo build --release.".into(),
            Some("cargo build --release".into()),
        ),
        Kind::NextBuild => js("Next.js build files and cache"),
        Kind::NuxtBuild => js("Nuxt build files"),
        Kind::SvelteKitBuild => js("SvelteKit build files"),
        Kind::TurboCache => js("Turborepo's cache of earlier builds"),
        Kind::ParcelCache => js("Parcel's build cache"),
        Kind::ViteCache => js("Vite's cache"),
        Kind::ExpoCache => js("Expo's local cache"),
        Kind::PyCache => (
            format!("Compiled Python files in {p}."),
            "Nothing is lost. Python makes them again by itself the next time it runs this code.".into(),
            None,
        ),
        Kind::JsDist | Kind::JsBuild => {
            let cmd = node_pm(parent).run("build");
            (
                format!("The finished build of {p}, made by its build script."),
                format!("Nothing is lost. It comes back when you run {cmd}."),
                Some(cmd),
            )
        }
        Kind::AgentCopy | Kind::DevServer => (String::new(), String::new(), None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_match() {
        assert!(mentions_word("vite build --outdir dist", "dist"));
        assert!(mentions_word("rm -rf dist && tsc", "dist"));
        assert!(mentions_word("rimraf build && webpack", "build"));
        assert!(mentions_word("esbuild src/x.ts --outfile=dist/x.js", "dist"));
        assert!(mentions_word("tsc --outDir ./build", "build"));
        assert!(!mentions_word("node distribute.js", "dist"));
        assert!(!mentions_word("npm run build:css", "build"));
        assert!(!mentions_word("vite build", "build"));
    }

    #[test]
    fn classify_fixture() {
        let t = tempfile::tempdir().expect("tmp");
        let p = t.path().join("app");
        fs::create_dir_all(p.join("node_modules")).expect("mk");
        fs::create_dir_all(p.join("dist")).expect("mk");
        fs::create_dir_all(p.join("build")).expect("mk");
        fs::create_dir_all(p.join("target")).expect("mk");
        assert_eq!(classify(&p.join("node_modules")), None, "no package.json yet");
        fs::write(p.join("package.json"), r#"{"scripts":{"build":"vite build"}}"#).expect("w");
        assert_eq!(classify(&p.join("node_modules")), Some(Kind::NodeModules));
        assert_eq!(classify(&p.join("dist")), Some(Kind::JsDist));
        assert_eq!(classify(&p.join("build")), None, "vite writes dist, not build");
        assert_eq!(classify(&p.join("target")), None, "no Cargo.toml, no CACHEDIR.TAG");
        fs::write(p.join("target").join("CACHEDIR.TAG"), "Signature: 8a477f597d28d172789f06886806bc55").expect("w");
        assert_eq!(classify(&p.join("target")), Some(Kind::CargoTarget));
        assert_eq!(node_pm(&p), Pm::Npm);
        fs::write(p.join("pnpm-lock.yaml"), "").expect("w");
        assert_eq!(node_pm(&p), Pm::Pnpm);
    }
}
