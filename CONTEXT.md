# redmark — Domain Context

A TUI for humans to review code changes after an AI coding agent has finished its work, annotate them, and send the annotations back to the agent.

- Binary / crate name: `redmark` (verified free on crates.io and Homebrew, 2026-12-12).
- Stack: Rust + Ratatui, git via CLI subprocess — see [ADR 0001](docs/adr/0001-rust-ratatui-git-cli.md); one full-context diff per file — see [ADR 0004](docs/adr/0004-full-context-diff-per-file.md).

## Prior art
- [leaf](https://github.com/DeepanshuMishraa/leaf), [t3code](https://github.com/pingdotgg/t3code) — diff review UX references.
- **tuicr** (agavra/tuicr) — Rust code-review TUI for agent work; closest overlap.
- **hunk** (modem-dev/hunk), **revdiff**, **crit** (crit.md), **reviewbot** (mysticcoders, already integrates Rex).

Intended differentiators: deep Rex integration (Agent Block auto-detection), first-class worktree support, full-file diff, File Category filtering.

---

## 1. What is being reviewed

### Review Target
The pair of states compared in one review: a **left side** (old) and a **right side** (new). MVP kinds:
- **Working Changes** — `HEAD` vs working tree (staged + unstaged + untracked). Agent edited but did not commit.
- **Branch Changes** — `merge-base(base, HEAD)` vs `HEAD`, optionally including uncommitted changes (`merge-base` vs working tree). Agent committed on a feature branch.

Default: dirty working tree → Working Changes; else → Branch Changes against the Base Branch.
Deferred (CLI flags only): arbitrary ref range, single commit.

### Base Branch
What Branch Changes are measured against. Always the repo's default branch (`main` / `master`), including inside worktrees — we do not infer the branch a worktree was created from. Override with `--base <ref>`.

### Checkout selection
Agent workflows: **new branch** in the main checkout, or **new git worktree**. redmark reviews the checkout of the current directory (main checkout and worktrees treated the same). `--worktree <path|branch>` targets another worktree. Worktree picker UI deferred.

---

## 2. Screens

### File List
Default screen. One row per changed file: status (A/M/D/R), path (flat or tree), `+N -M`, annotation count, **Viewed** mark, `•` if changed since last load.

### File Diff
Full-screen diff of one file. `Enter` from File List, `Esc`/`q` back, `]`/`[` next/previous file.
**Sidebar** (`b`): narrow File List on the left; on by default at ≥ 160 columns.
Rejected: continuous all-files stream (unusable with full-file diffs / huge files).

### Annotation List
`C`. All annotations grouped by file; bulk copy / send; Space multi-selects.

### Viewed
Per-file "reviewed" mark (MVP). Stored with the right-side content hash; auto-cleared when content changes afterwards.

---

## 3. File filtering

### File Category
Classification of changed files by path pattern. Built-in:
- **test** — `*_test.go`, `*.test.ts`, `*.spec.*`, `tests/**`, `__tests__/**`, `test_*.py`, …
- **lock** — `Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `go.sum`, `poetry.lock`, `uv.lock`, …
- **snapshot** — `*.snap`, `__snapshots__/**`
- **generated** — `linguist-generated` in `.gitattributes`, plus `*.pb.go`, `*.min.js`, `dist/**`, …

Custom categories allowed (e.g. `docs = ["docs/**", "*.md"]`).

### File Filter
Hides File Categories from the File List and from `]`/`[` navigation. Status bar always shows the hidden count, e.g. `12 files (5 hidden)`.
- Defaults: `lock`, `snapshot`, `generated` hidden; `test` shown (agent-written tests need review).
- `t` toggles `test`; `f` opens the filter panel.
- Runtime toggles are not persisted.

> "Hide one-sided files" in the original brief means **this** (hide tests / locks / etc.), not hiding added/deleted files.

---

## 4. Diff rendering

### Diff Layout
`s` toggles **Inline** (unified) ↔ **Side-by-side** (split). Default side-by-side at ≥ 140 columns, else inline. Last choice applies to all files for the run.
Side-by-side auto-collapses to one column when a side is empty (added/deleted file).

### Context Mode
- **Hunks** (default): 3 lines of context. Gaps render as `⋯ N unchanged lines`; `Enter` expands the whole gap.
- **Full File**: `F` toggles; cursor stays on the same source line.

### Rendering rules
- **Word-level diff** (`similar`) on modified lines, on by default; falls back to whole-line for very long / dissimilar lines.
- **Syntax highlighting** (`syntect`) over the full file, mapped onto diff lines; off for files > ~1 MB.
- `w` toggles ignore-whitespace (`git diff -w`), off by default.
- Binary / oversized files: one-line placeholder (`Binary file changed (12KB → 15KB)`).

### Cursor
Single row cursor. In side-by-side it spans both columns; `h`/`l` pick the side (old/new) for anchoring. `V` starts a row-range selection.

---

## 5. Annotations

### Annotation
A reviewer comment on the change. Plain text in MVP (no categories / severity, no suggestion blocks, no reply threads).
- **Global Annotation** — attached to the whole change (`M`).
- **Line Annotation** — attached via a Line Anchor.
- **File Annotation** — attached to a whole file.

### Line Anchor
`path + side (old|new) + start..end line` on that side, plus a **snapshot** of the selected lines. Side defaults to `new`; deleted lines anchor on `old`. Ranges may not cross hunk boundaries. See [ADR 0002](docs/adr/0002-annotation-anchor-and-storage.md).

### Lifecycle
**Draft** → **Sent** (delivered via Rex) → **Resolved** (manual).
Orthogonal flag **Outdated**: the anchored location no longer matches the snapshot. Shown dimmed. No smart re-anchoring in MVP.

### Storage
`<git-dir>/redmark/<review-target-key>.json` (per worktree via `git rev-parse --git-dir`). Never written to the working tree. Also stores Viewed marks.

### Interaction
- `a` annotate line / selection; `A` File Annotation.
- Editor: bottom box; `Enter` newline, `Ctrl-S` save, `Esc` cancel (confirm if non-empty), `Ctrl-E` → `$EDITOR`.
- Gutter `●`; bodies as virtual rows below the range; `z` folds all.
- On an annotation: `e` edit, `d` delete, `r` resolve. `n`/`N` next/previous across files.

---

## 6. Feedback & delivery

### Review Feedback
The agent-readable export of a set of annotations. Numbered Markdown:
- Preamble: the ask + Review Target (e.g. `Branch Changes: main...feat/login, 3 comments`).
- Per item: number, `path:start-end` (new-side lines; deleted as `path:-N`; `path (whole file)`), fenced snapshot with language tag, comment.
- Snapshots > 15 lines truncated (head + `…` + tail).
- Template overridable via `feedback.template`.

### Sink
A destination for Review Feedback:
- **clipboard** — OSC 52 first, fallback `arboard` ([ADR 0003](docs/adr/0003-clipboard-osc52-first.md)). Does **not** mark Sent.
- **stdout** — `redmark --print-feedback` (no TUI; prints Draft feedback, e.g. `| claude -p`).
- **rex** — paste into the Agent Block. Marks Sent.
- Deferred: tmux sink.

### Rex
[Superlogical Rex](https://www.superlogical.com/rex): terminal multiplexer (libghostty, server-client) built to host coding agents; scriptable via `rex` CLI. Verified surface (server build 2338):
- `rex block ls [--json] [-A]` — list blocks.
- `rex block call -b <block> <method>` — JSON results; methods incl. `pwd` (`file://` URL), `process` (`foreground.name`, `foreground.cwd`), `program_status` (`records[].app`), `title`, `input`.
- `rex send -b <block> [--submit] [TEXT|stdin]` — paste; `--submit` = paste + Enter atomically.
- `$TERM_PROGRAM=rex`; `$REX_BLOCK` = the block redmark itself runs in.

Outside Rex (no `$TERM_PROGRAM=rex` or no `rex` on PATH): send keys are disabled and hidden from help; pressing them shows `Rex not detected — use y to copy`. Everything else works.

### Block / Agent Block
A **Block** is a Rex pane. The **Agent Block** hosts the agent that produced the changes. Always targeted explicitly (never the focused block / `$REX_BLOCK`). Resolution:
1. `--agent-block <id|label>`
2. Auto-detect within the **current Rex session (all windows/tabs)**, excluding `$REX_BLOCK`: cwd (`process.foreground.cwd`, falling back to `pwd`) inside the reviewed checkout **and** the foreground process name or `program_status` app is a known agent (configurable: claude, codex, gemini, agy, opencode, …). One match → use; several → picker.
3. Otherwise picker over all session blocks (label, pwd, title).
4. Remembered for the run.

Typical layouts: side-by-side split in one window, or separate tabs of the same session.
Delivery pastes only by default; `Ctrl-P` / `rex.submit = true` also submits.

---

## 7. Reload
- `notify` watch on working tree + `.git/HEAD` / refs, 500 ms debounce → status bar `● changes detected — R to reload`. View is never redrawn under the reviewer unless `auto_reload = true` (preserves file + source line).
- On reload: recompute Outdated, clear Viewed on changed files, mark changed files `•`.
- Deferred: reload on Rex `program_status_changed` (requires agents to emit OSC 7501).

---

## 8. Configuration
Layered: built-in → `~/.config/redmark/config.toml` → `<repo>/.redmark.toml` (committable). Covers `theme` (default `terminal`), File Category patterns & default-hidden, custom categories, agent process names, `rex.submit`, `auto_reload`, `feedback.template`.

---

## Key map (MVP)

| Key | Action | Key | Action |
|---|---|---|---|
| `Enter` / `Esc` `q` | drill in / back | `a` / `A` | line / file annotation |
| `]` / `[` | next / prev file | `V` | range selection |
| `}` / `{` | next / prev change | `e` `d` `r` | edit / delete / resolve |
| `b` | sidebar | `n` / `N` | next / prev annotation |
| `s` | inline ↔ side-by-side | `z` | fold annotation bodies |
| `F` | hunks ↔ full file | `C` | Annotation List |
| `h` / `l` | anchor side | `y` / `Y` | copy current / all Draft |
| `w` | ignore whitespace | `p` / `P` | send current / all Draft to agent |
| `t` | toggle tests | `Ctrl-P` | send all Draft & submit |
| `f` | filter panel | `v` | toggle Viewed |
| `T` | tree / flat File List | `R` | reload |
| `m` | switch Review Target | `W` | wrap long lines |
| `M` | global note | `H` / `L` / `0` | horizontal scroll / reset |
| `Ctrl-T` | theme picker | `?` | help |
| `Ctrl-C` | quit | | |

Editing an annotation that was already Sent returns it to Draft (it needs re-sending).

## Open (decide during implementation)
- Rename detection threshold (`-M` level) and display of rename + modify.
- Performance budget for very large diffs (file count / line count limits).
