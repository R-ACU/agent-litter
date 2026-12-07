# JSON output

Every command takes `--json` and prints one pretty-printed JSON object on stdout. Progress and notes go to stderr. Field names are stable within a `schema` version; new fields may be added, nothing is renamed or removed without bumping `schema`.

Conventions:

- Times are Unix seconds (UTC). Sizes are bytes.
- `null` means "unknown" or "does not apply".
- Paths are absolute, in the platform's own form. `display_path` is the short form for people (home folder as `~`).
- Plain-language texts (`what`, `comes_back`, `kept_reason`, `message`, clue `text`) are English sentences meant to be shown as they are.

## `scan --json`

```json
{
  "schema": 1,
  "tool_version": "0.1.0",
  "scanned_at": 1796674641,
  "roots": ["/Users/kim"],
  "home": "/Users/kim",
  "summary": { ... },
  "disks": [ { "mount": "/", "total_bytes": 494384795648, "available_bytes": 101234567890 } ],
  "items": [ { ... } ]
}
```

### `summary`

| Field | Type | Meaning |
| --- | --- | --- |
| `folders_checked` | int | Folders read, including inside measured items (progress counter) |
| `duration_ms` | int | Scan time |
| `found_bytes` | int | Everything found. Items inside a kept agent copy are counted once |
| `safe_bytes` | int | What `clean --yes` with everything picked would free |
| `totals.copies` / `.packages` / `.builds` | object | `count`, `bytes`, `safe_count`, `safe_bytes`, `kept_count`, `kept_bytes` |
| `totals.running` | object | `count`, `safe_count`, `kept_count`, `memory_bytes` |
| `repos_seen` | int | Git repos walked through |
| `cancelled` | bool | The scan was stopped early; numbers are partial |

### `items[]`

Sorted by category (`copies`, `packages`, `builds`, `running`), then biggest first.

| Field | Type | Meaning |
| --- | --- | --- |
| `id` | string | Stable id, e.g. `pkg-1a2b3c4d5e6f`. Prefix `cpy`, `pkg`, `bld`, `srv`. Same path gives the same id in every scan; for servers the id is tied to the process (pid, start time, port) |
| `category` | string | `copies`, `packages`, `builds`, `running` |
| `kind` | string | `agent_copy`, `node_modules`, `python_venv`, `cargo_target`, `cargo_release`, `next_build`, `nuxt_build`, `svelte_kit_build`, `turbo_cache`, `parcel_cache`, `vite_cache`, `expo_cache`, `pycache`, `js_dist`, `js_build`, `dev_server` |
| `label` | string | Short plain name of the kind ("npm packages") |
| `path` | string | Absolute path. Servers: the project folder (may be empty if unknown) |
| `display_path` | string | Short path for people. Servers without a project: the URL |
| `size_bytes` | int | Bytes on disk (0 for servers). An agent copy's size includes everything inside it |
| `files` | int | Files inside (0 for servers) |
| `project` | object\|null | `{ "name", "path", "display_path" }` the item belongs to. For agent copies: the project it was copied from |
| `last_used` | int\|null | Newest change inside the item (copies: newest file or commit). Servers: process start |
| `what` | string | What it is, one sentence |
| `comes_back` | string | Whether and how it comes back |
| `restore_command` | string\|null | Command that brings it back (`npm install`, `uv sync`, `cargo build`, `npm run dev`) |
| `safe` | bool | Offered for cleaning |
| `kept_reason` | string\|null | Why it is kept. Set exactly when `safe` is false |
| `recent` | bool | Changed or used in the last 7 days |
| `preselect` | bool | Picked when the user takes "everything safe": `safe`, not `recent`, not a server |
| `hint` | string\|null | A short note, e.g. "You used this this week." |
| `excludes` | array | Folders inside that stay when this item goes (a `target` keeps its fresh `release` build, which is listed as its own `cargo_release` item) |
| `agent` | string\|null | Copies: `Claude Code`, `Codex`, `Cursor`, `Conductor`, `Zeron`, or `unknown tool` for a git worktree outside those folders |
| `inside` | string\|null | Id of a **kept** agent copy this item lies in. Items inside copies that are offered whole are not listed separately |
| `copy` | object\|null | Copies: `main_repo`, `branch`, `registered`, `locked`, `changed_files`, `unique_commits`, `last_commit` |
| `server` | object\|null | Servers: `port`, `pid`, `address`, `url`, `process_name`, `command`, `started_at`, `memory_bytes` |

Example:

```json
{
  "id": "pkg-3f1c0a9b2d4e",
  "category": "packages",
  "kind": "node_modules",
  "label": "npm packages",
  "path": "/Users/kim/projects/linkbin/node_modules",
  "display_path": "~/projects/linkbin/node_modules",
  "size_bytes": 412348416,
  "files": 23011,
  "project": { "name": "linkbin", "path": "/Users/kim/projects/linkbin", "display_path": "~/projects/linkbin" },
  "last_used": 1794000000,
  "what": "Packages linkbin downloaded from the internet (npm).",
  "comes_back": "Nothing is lost. It comes back when you run pnpm install in linkbin.",
  "recent": false,
  "preselect": true,
  "hint": null,
  "excludes": [],
  "restore_command": "pnpm install",
  "safe": true,
  "kept_reason": null,
  "agent": null,
  "inside": null,
  "copy": null,
  "server": null
}
```

## `clean --json` and `stop <port> --json`

`clean` prints a report; `stop` prints a single result object (same shape as one entry of `results`).

```json
{
  "schema": 1,
  "dry_run": true,
  "results": [
    {
      "id": "pkg-3f1c0a9b2d4e",
      "category": "packages",
      "kind": "node_modules",
      "path": "/Users/kim/projects/linkbin/node_modules",
      "display_path": "~/projects/linkbin/node_modules",
      "size_bytes": 412348416,
      "outcome": "would_delete",
      "freed_bytes": 0,
      "message": null
    }
  ],
  "freed_bytes": 0,
  "planned_bytes": 412348416,
  "deleted": 0,
  "stopped": 0,
  "skipped": 0,
  "failed": 0
}
```

| `outcome` | Meaning |
| --- | --- |
| `would_delete` / `would_stop` | Dry run: this would happen |
| `deleted` / `stopped` | Done |
| `skipped` | Not touched; `message` says why (kept, changed since the scan, unknown id, ...) |
| `failed` | Tried and could not finish; `message` says why, `freed_bytes` what went anyway |

Unknown ids come back as `skipped` with `category`, `kind` and `path` set to `null`. The exit code is 2 when anything failed.

Selection rules: with `--ids`, exactly those items (any category, narrowed by `--only` if given). Without `--ids`, every item with `preselect` in `--only` (default: `copies,packages,builds`); `--include-recent` adds the safe ones used this week; servers only when `running` is listed.
