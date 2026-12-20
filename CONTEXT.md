# redmark — Domain Context

A TUI for humans to review changes or a complete codebase, annotate the code, and send feedback to a coding agent. See the [glossary](GLOSSARY.md) for review terminology.

See the [Code View specification](docs/specs/0001-code-review.md) for command examples and acceptance checks.

- Binary / crate name: `redmark` (verified free on crates.io and Homebrew, 2026-12-12).
- Stack: Rust + Ratatui, git via CLI subprocess — see [ADR 0001](docs/adr/0001-rust-ratatui-git-cli.md); one full-context diff per file — see [ADR 0004](docs/adr/0004-full-context-diff-per-file.md).

## Prior art
- [leaf](https://github.com/DeepanshuMishraa/leaf), [t3code](https://github.com/pingdotgg/t3code) — diff review UX references.
- **tuicr** (agavra/tuicr) — Rust code-review TUI for agent work; closest overlap.
- **hunk** (modem-dev/hunk), **revdiff**, **crit** (crit.md), **reviewbot** (mysticcoders, already integrates Rex).

Intended differentiators: deep Rex integration (Agent Block auto-detection), first-class worktree support, full-file diff, File Category filtering.

---

## 1. What is being reviewed

### Review Session
A Review Session has two views. **Diff View** shows changes between two states. **Code View** shows the files in one state, even when the diff is empty. Both use the same annotations and feedback. Each keeps its own navigation state and Viewed marks. See [ADR 0005](docs/adr/0005-share-annotations-across-review-views.md).

### Diff comparisons
Diff comparisons use a **left side** (old) and a **right side** (new).
- **Working Changes** — `HEAD` vs working tree (staged + unstaged + untracked). Agent edited but did not commit.
- **Branch Changes** — compare the merge base of the base and reviewed branches with the reviewed tip. The tip defaults to `HEAD`. On the checked-out branch, `-u` includes uncommitted work by using the working tree on the right.

The default comparison is Working Changes for a dirty working tree and Branch Changes against the Base Branch for a clean one. The first switch from a branch review uses that branch as the tip. From a tag or commit, compare the resolved commit with its first parent. Restore an existing comparison when switching back within a review.

### CLI
The entry point selects the initial view. Bare `redmark` is equivalent to `redmark diff`.

| Invocation | Behavior |
|---|---|
| `redmark` or `redmark diff` | Open Diff View using the current diff default, even with no changes. |
| `redmark diff --working` | Review Working Changes. |
| `redmark diff --base main [-u]` | Review Branch Changes against `main`, optionally including uncommitted work. |
| `redmark review` | Open Code View on the working tree, including staged, unstaged, and untracked work. |
| `redmark review <ref>` | Read `HEAD`, a local or remote-tracking branch, a tag, or a commit without switching checkouts. |
| `redmark review [<ref>] -- <path>...` | Limit the tree to the named files or directories. Open a single file directly. `src/main.rs:120` positions the cursor on line 120. |
| `redmark feedback [<ref>] [--all] [--format markdown\|json] [-- <path>...]` | Export the selected session's drafts to stdout. `--all` includes Sent and Resolved and identifies each state. |

Global options include `-C` / `--dir`, `--worktree`, `--theme`, and `--agent-block`. Revision ranges for `diff` remain a future extension.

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

### Code View
The file tree includes unchanged files and shows Git status and annotation counts. The read-only source pane shows line numbers, syntax highlighting, soft wrapping, and change markers in the gutter. Deleted lines only appear in Diff View. **Full File** remains a context setting for a single diff.

Show the tree and source side by side by default. Collapse to one pane on narrow terminals. In the tree, `j` / `k` move and preview the selected file, `h` / `l` collapse and expand directories, and `Enter` focuses the source. `Esc` returns to the tree. `b` toggles the tree pane and `T` switches between tree and flat lists.

`Tab` switches views while browsing. Keep the current file and source line when they exist in the destination. When returning from an unchanged file to Diff View, restore the last diff location. Each view retains its navigation state.

Code View opened from Diff View always reads the right side of the comparison. Working Changes and Branch Changes with `-u` use the working tree. Committed Branch Changes use `HEAD`, even if the working tree contains newer edits. A future two-revision comparison uses its right revision. A direct `redmark review [<ref>]` uses the source selected at launch.

### Finding code
- `Ctrl-P` opens Quick Open. Fuzzy-match file names and paths, including directory prefixes. A suffix such as `session.rs:120` jumps to a line. `:` jumps to a line in the current file.
- `/` searches the current file, `Ctrl-F` searches across the project, and `*` seeds a project search with an identifier from the current row. Text search offers regular expressions. Project results are grouped by file and open at the matching line for reading or annotation.
- `n` / `N` navigate matches during a search and annotations after leaving search. `?` remains help.
- `Ctrl-O` goes back through reading locations. `Alt-Right` goes forward. Semantic definition and reference lookup via LSP are deferred.

### Annotation List
`C` groups annotations by file and supports bulk copy and send. Space multi-selects. A Path Scope limits file navigation, Quick Open, and search. Both views show the full Annotation List by default, label out-of-scope entries, and offer a current-scope filter (`o`). Sending all drafts covers the entire session.

### Viewed
`v` marks progress in the active view only. A diff mark tracks both sides of the patch, while a source mark tracks only the file contents. Reviewing a change and reading a complete file are independent accomplishments.

---

## 3. File filtering

### File Category
Classification of files by path pattern. Built-in categories include
- **test** — `*_test.go`, `*.test.ts`, `*.spec.*`, `tests/**`, `__tests__/**`, `test_*.py`, …
- **lock** — `Cargo.lock`, `package-lock.json`, `pnpm-lock.yaml`, `yarn.lock`, `go.sum`, `poetry.lock`, `uv.lock`, …
- **snapshot** — `*.snap`, `__snapshots__/**`
- **generated** — `linguist-generated` in `.gitattributes`, plus `*.pb.go`, `*.min.js`, `dist/**`, …

Custom categories allowed (e.g. `docs = ["docs/**", "*.md"]`).

### File Filter
Hides File Categories from the File List and from `]`/`[` navigation. Status bar always shows the hidden count, e.g. `12 files (5 hidden)`.
- Diff View hides `lock`, `snapshot`, and `generated` by default and shows `test`.
- Code View shows all categories by default. The working tree includes tracked files and non-ignored untracked files. A revision includes only entries in that revision. Include tracked dotfiles and directories such as `.github/`, exclude Git metadata, and show binary files with a placeholder.
- `t` toggles `test` and `f` opens the filter panel. Each view has independent runtime filters that reset on exit.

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
A reviewer comment on the code. Both views support plain text annotations, editing, resolution, and Outdated detection.
- **Global Annotation** — attached to the whole review (`M`).
- **Line Annotation** — attached via a Line Anchor.
- **File Annotation** — attached to a whole file.

### Line Anchor
`path + side (old|new) + start..end line` on that side, plus a **snapshot** of the selected lines. Side defaults to `new` and deleted lines anchor on `old`. Diff ranges may not cross hunk boundaries. Code View ranges use consecutive source lines in the selected state. See [ADR 0002](docs/adr/0002-annotation-anchor-and-storage.md).

### Lifecycle
**Draft** → **Sent** (delivered via Rex) → **Resolved** (manual).
Orthogonal flag **Outdated**: the anchored location no longer matches the snapshot. Shown dimmed. No smart re-anchoring in MVP.

### Storage
Storage uses `<git-dir>/redmark/v2/sessions/`. The reviewed branch owns the session within that worktree. `HEAD` on a branch uses that branch. Local and remote-tracking branches are distinct. Tags and explicit commits use the resolved commit ID. For the same branch, `redmark diff`, `redmark review`, and `redmark diff --base develop` share drafts across restarts and new commits. Legacy data remains untouched, with no automatic migration. See [ADR 0005](docs/adr/0005-share-annotations-across-review-views.md).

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

### Sending feedback across views
A reviewer can annotate a changed file in a diff, switch to full source to annotate an unchanged file, then return to the diff and send both drafts to the agent in one **Review Feedback** message. The unchanged file remains eligible for delivery even when absent from the diff file list.

### Sink
A destination for Review Feedback:
- **clipboard** — OSC 52 first, fallback `arboard` ([ADR 0003](docs/adr/0003-clipboard-osc52-first.md)). Does **not** mark Sent.
- **stdout** — `redmark feedback`. Export defaults to Markdown and Draft annotations. `--format json` selects structured data. An explicit path list limits the export. Exporting leaves all states intact.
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
Delivery pastes only by default. `rex.submit = true` also submits.

`Ctrl-P` opens Quick Open and `Ctrl-S` sends all drafts and submits while browsing. In the annotation editor `Ctrl-S` only saves. Handle active dialogs first and distinguish modified keys from plain `s` (diff layout) and `f` (filter panel).

---

## 7. Reload
- `notify` watch on working tree + `.git/HEAD` / refs, 500 ms debounce → status bar `● changes detected — R to reload`. View is never redrawn under the reviewer unless `auto_reload = true` (preserves file + source line).
- On reload: recompute Outdated, clear Viewed on changed files, mark changed files `•`.
- Cross-view checks use the actual source on the anchored side, independent of filters and diff membership. Follow Git-detected renames and compare the original line range to its snapshot. Missing files and mismatches become Outdated. File annotations need only the file to exist, and global annotations stay current.
- Deferred: reload on Rex `program_status_changed` (requires agents to emit OSC 7501).

### Loading source
List paths and essential metadata in bulk. Load preview contents and highlighting on demand, debounce rapid movement, and discard stale results. Use a bounded LRU cache and stream cancellable searches in the background. Above 1 MiB skip highlighting. Above 5 MiB show a placeholder by default. Validate only marked and annotated paths on reload. See [ADR 0006](docs/adr/0006-load-source-files-on-demand.md).

---

## 8. Configuration
Layered: built-in → `~/.config/redmark/config.toml` → `<repo>/.redmark.toml` (committable). Covers `theme` (default `terminal`), File Category patterns & default-hidden, custom categories, agent process names, `rex.submit`, `auto_reload`, `feedback.template`.

---

## Key map

See [Finding code](#finding-code) and [Agent Block](#block--agent-block) for search and delivery details.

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
| `t` | toggle tests | `Ctrl-S` | send all Draft & submit when browsing |
| `Tab` | Diff ↔ Code | `Ctrl-P` | Quick Open |
| `/` / `Ctrl-F` | file / project search | `Ctrl-R` | regex in search |
| `Ctrl-O` / `Alt-Right` | back / forward | `:` | go to line |
| `f` | filter panel | `v` | toggle Viewed |
| `T` | tree / flat File List | `R` | reload |
| `m` | switch Review Target | `W` | wrap long lines |
| `M` | global note | `H` / `L` / `0` | horizontal scroll / reset |
| `Ctrl-T` | theme picker | `?` | help |
| `Ctrl-C` | quit | | |

Editing an annotation that was already Sent returns it to Draft (it needs re-sending).

## Open questions
- Rename detection threshold (`-M` level) and display of rename + modify.
- Performance budget for very large diffs (file count / line count limits).
