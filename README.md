# agent-litter

**You vibe. Your disk pays.**

![agent-litter: a block of squares, one per gigabyte, colored by what is lying around](docs/screenshot.png)

AI coding agents (Claude Code, Codex, Cursor, Conductor, ...) and fast "vibe coding" leave a lot behind: full copies of your projects, gigabytes of downloaded packages, build files, and preview servers that keep running long after you closed the chat. agent-litter finds all of it, tells you in plain words what each thing is and whether it comes back, and cleans it up safely.

It never deletes your work. You see every folder before anything goes, and nothing is deleted until you say so.

> Status: early. Works on Windows, macOS and Linux.

## The screen

Run `agent-litter` with nothing after it. It looks through your folders, then shows a block of squares: every square is 1 GB (it says so on screen when it has to use bigger squares), colored by what it is. Pick a group, open it, and you get every folder of that kind with its full path, its project, when you last used it, its size, and one plain sentence about what happens if it goes. The squares of the folder you are on light up.

- Click anything: squares, groups, check boxes. The scroll wheel scrolls the list. Or use the keys shown at the bottom.
- `space` keeps a single folder, `o` opens it in your file manager.
- Before anything is deleted you get a last look: exactly what goes, how much, and what you keep.
- At the end, `s` saves a picture of your squares for posting (see below).
- Things you used in the last 7 days and running servers are shown but never picked for you.
- With `NO_COLOR` set, every group gets its own block pattern instead of a color.

![A share card: "My agents left 79 GB behind. I took it back."](docs/card.png)

## What it finds

**Agent copies.** Full copies of your project that an agent made so it could work on the side: `.claude/worktrees/*`, `~/.codex/worktrees`, `~/.cursor/worktrees`, `~/conductor/workspaces`, and any other git worktree (shown as "copy (unknown tool)"). Safe to delete when every change in the copy is also in your main project; nothing is lost and your branch stays there. A copy with unsaved changes, or with commits that exist only in it, is always kept.

**Downloaded packages.** `node_modules` (next to a `package.json`) and Python `.venv` / `venv` folders. Safe to delete: nothing is lost, they come back when you run `npm install` (or `pnpm install`, `yarn install`, `bun install`, `uv sync`, `pip install`; agent-litter reads your lockfile and tells you which one).

**Build output.** Rust `target`, `.next`, `.nuxt`, `.svelte-kit`, `.turbo`, `.parcel-cache`, `.vite`, `.expo`, `__pycache__`, and `dist` / `build` when your build script makes them. Safe to delete: they come back the next time you build or start your project. A Rust release build made in the last 30 days stays, because a program you built may still run from it.

**Still running.** Preview servers your agents started on localhost ports (node, bun, deno, python, vite, next, ...) and never stopped. Safe to stop: start one again any time with `npm run dev`.

## Install

Pick one:

```sh
npx agent-litter                                              # nothing to install (needs Node.js 18+)
cargo install --git https://github.com/R-ACU/agent-litter     # build it with Rust
```

Or download the file for your computer from [Releases](https://github.com/R-ACU/agent-litter/releases) (Windows, macOS Intel and Apple silicon, Linux x64 and arm64), check it against `SHA256SUMS`, and run it.

`npx` downloads the matching binary from the release on first run, checks its SHA-256 against `SHA256SUMS`, and keeps it in your cache folder. Nothing runs at install time.

agent-litter needs `git` on your PATH to check agent copies.

## Use

By default agent-litter looks in your home folder, and on Windows also on every other fixed drive (`D:\`, ...).

```sh
agent-litter                          # the full screen
agent-litter scan                     # list what is there, delete nothing
agent-litter scan --root ~/code       # look somewhere else (repeat --root for more)
agent-litter clean                    # show exactly what would be deleted (dry run)
agent-litter clean --yes              # delete everything safe you did not use this week
agent-litter clean --yes --include-recent
agent-litter clean --yes --only packages,builds
agent-litter clean --yes --ids pkg-1a2b3c4d5e6f,cpy-0f9e8d7c6b5a
agent-litter stop 3000                # stop the preview server on port 3000
```

Every command takes `--json` for machines (other tools and agents). The format is documented in [JSON.md](JSON.md).

Roots can also come from the `AGENT_LITTER_ROOTS` environment variable (a path list, like `PATH`).

## How it keeps you safe

- **Dry run by default.** `clean` without `--yes` only lists what would go.
- **Only what the scan found.** `clean` takes item ids from the scan it just ran. It never accepts a free path.
- **One gatekeeper.** A single function decides whether a folder may be deleted, and it runs again right before every deletion, with fresh facts:
  - never system folders, drive roots, home folders or their main folders (Desktop, Documents, ...), AppData or Library, key stores (`.ssh`, `.aws`, ...), or the settings folders of coding agents (`.claude`, `.codex`, ...);
  - never a link or junction (links inside a folder are removed as links, never followed);
  - never a folder with its own git history, unless it is an agent copy (in a known agent folder, or a worktree git itself lists);
  - never a folder that a running program starts from or works in, and never the folder agent-litter runs from;
  - never an agent copy with uncommitted changes, with commits that exist on no other branch or remote, or that its agent locked;
  - packages and build files stay while the project's preview server is running; a `dist` or `build` folder that is saved in git stays; a Rust release build from the last 30 days stays.
- **Agent copies go through git.** Registered worktrees are removed with `git worktree remove` (never forced) and `git worktree prune`. Your branch stays in the main project.
- **Servers are stopped by process id**, after checking it is still the same process, still listening on that port, and still a preview server. Processes that belong to agents or editors are never offered.

## For developers

The crate is a library plus a thin binary:

```rust
use agent_litter::{scan, clean, ScanOptions, Progress, CleanOptions, CleanProgress};

let progress = Progress::new();              // poll progress.snapshot() from a UI thread
let result = scan(&ScanOptions::for_home(), &progress);
let picked: Vec<String> = result.items.iter().filter(|i| i.safe).map(|i| i.id.clone()).collect();
let report = clean(&result, &CleanOptions { dry_run: true, ids: Some(picked), categories: None, include_recent: false }, &CleanProgress::new());
```

Runs on Windows, macOS and Linux. The screen is in `agent_litter::tui` (ratatui + crossterm). Sizes are measured by agent-litter itself: on macOS and Linux it counts the blocks a file really uses and counts hard links once; on Windows it rounds each file up to 4 KB clusters.

```sh
cargo test
cargo clippy --all-targets -- -D warnings
```

The tests build throwaway project trees (git repos with worktrees, dirty and ahead copies, `node_modules` with links and read-only files, Cargo targets, Python venvs, a tiny dummy preview server) in the system temp folder and only ever delete inside them.

## License

MIT, see [LICENSE](LICENSE). The share card uses a small subset of Cascadia Mono (SIL Open Font License, see `assets/fonts/`).
