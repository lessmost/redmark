# redmark

[![CI](https://github.com/lessmost/redmark/actions/workflows/ci.yml/badge.svg)](https://github.com/lessmost/redmark/actions/workflows/ci.yml)
[![Release](https://github.com/lessmost/redmark/actions/workflows/release.yml/badge.svg)](https://github.com/lessmost/redmark/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A terminal UI for reviewing a **diff or an entire codebase**. Read a branch without checking it out, annotate any file, and send feedback to a coding agent via clipboard, stdout, or [Rex](https://www.superlogical.com/rex).

## Features

- **Two views, one review** — `Tab` switches between changes and the full source tree. Share annotations across views, track viewed files separately, and review even when there are no changes.
- **Review Working or Branch changes** — automatically picks Working Changes (`HEAD` vs working tree, including untracked files) when dirty, or Branch Changes (`merge-base(main, HEAD)..HEAD`) when clean; switch targets in-UI with `m`.
- **First-class git worktrees** — run inside any worktree or pass `--worktree <path|branch>`; annotations and viewed marks are stored per worktree in `<git-dir>/redmark/`.
- **Clean diff reading** — inline & side-by-side layouts (`s`) with similarity realignment, word-level diff, syntax highlighting, hunks vs. full-file (`F`), gap expansion, soft-wrap (`W`), horizontal scroll (`H`/`L`/`0`), and ignore-whitespace (`w`).
- **Noise filtering** — Diff View hides `lock`, `snapshot`, and `generated` (`linguist-generated`) files by default; toggle tests (`t`) or customize categories in `.redmark.toml`.
- **Structured annotations** — line (`a`), multi-line range (`V`…`a`), file (`A`), and global (`M`) notes with `$EDITOR` support (`Ctrl-E`), staleness detection (*outdated*), and rename following.
- **Agent feedback loop** — exports numbered Markdown with code snapshots to clipboard (`y`/`Y`, OSC 52 + system fallback), stdout (`redmark feedback`), or directly into your agent's Rex block (`p`/`P`/`Ctrl-S`) via auto-detection.
- **Terminal-native themes** — defaults to `terminal`, probing your terminal's real palette (`OSC 11` / `OSC 4` / `OSC 12`) to blend diff tints cleanly on both dark and light terminals, plus built-in themes (`Ctrl-T` live preview).
- **Live change detection** — watches the working tree and git refs; notifies `● changes detected — R to reload` without redrawing under your cursor.

## Installation

### Prebuilt Binary (macOS & Linux)

Install the latest release with one command (auto-detects OS/arch and verifies SHA-256 checksum):

```bash
curl -fsSL https://raw.githubusercontent.com/lessmost/redmark/main/install.sh | sh
```

Optional environment variables:

```bash
# Install a specific version or custom directory (default: ~/.local/bin)
curl -fsSL https://raw.githubusercontent.com/lessmost/redmark/main/install.sh \
  | REDMARK_VERSION=v0.2.1 REDMARK_INSTALL_DIR=/usr/local/bin sh
```

Or download manually from [GitHub Releases](https://github.com/lessmost/redmark/releases) (`aarch64`/`x86_64` for macOS and Linux):

```bash
tar -xzf redmark-v0.2.1-aarch64-apple-darwin.tar.gz
mv redmark-v0.2.1-aarch64-apple-darwin/redmark ~/.local/bin/
```

### From Source (Cargo)

```bash
cargo install --git https://github.com/lessmost/redmark --tag v0.2.1 --locked
```

Or from a local clone:

```bash
git clone https://github.com/lessmost/redmark.git
cd redmark
cargo install --path .
```

## Quick Start

Run these commands inside a Git checkout or use `redmark -C <repo> …`:

```bash
redmark                            # Same as redmark diff
redmark diff --working             # Staged, unstaged, and non-ignored untracked work
redmark diff --base main -u        # Branch changes plus uncommitted edits
redmark review                     # All files in the working tree
redmark review HEAD                # Committed files only
redmark review origin/feat/login   # Read a local remote-tracking ref without checkout
redmark review main -- src/ tests/ # Limit browsing and search to these directories
redmark review -- src/main.rs:120  # Jump to a line
redmark feedback                   # Drafts as Markdown, without starting the TUI
redmark feedback main --format json -- src/
redmark feedback --all             # Include Sent and Resolved, with states
```

Use `--` before repository-relative paths. `review` accepts local branches, remote-tracking branches, tags, and commit IDs. `Tab` from a diff reads its **right side**. For example, from `diff --base main` you see the committed source even if local edits exist. From a historical commit, `Tab` shows changes against its first parent.

### Code View

- Move through the tree with `j`/`k` to preview files, `h`/`l` to collapse or expand folders. `Enter` focuses the source, `Esc` returns to the tree. `b` toggles the sidebar. Narrow terminals display one pane at a time.
- `Ctrl-P` opens a file by fuzzy name or `path:line`. `:` jumps to a line. `Ctrl-O` goes back and `Alt-Right` goes forward.
- `/` searches the file, `Ctrl-F` searches the selected source, and `*` starts an editable search for an identifier on the current line. Toggle regular expressions with `Ctrl-R`. Searches show up to 20,000 matching lines. Press `Enter` to open a match, `n`/`N` to navigate and `Esc` to finish searching.
- All categories start visible. The working tree includes tracked files and non-ignored untracked files. The source pane is read-only. Binary files and files over 5 MiB show a placeholder.

### Global options

| Flag | Description |
|---|---|
| `--worktree <path\|branch>` | Review another git worktree |
| `--agent-block <id\|label>` | Target a specific Rex block (skips auto-detection) |
| `--theme <name>` | Override theme (`terminal`, `dark`, `light`, `tokyo-night`, `gruvbox-dark`, `solarized-dark`, `solarized-light`) |
| `-C, --dir <path>` | Repository directory (default: current directory) |

## Workflow

1. **File list** — status (`A`/`M`/`D`/`R`), `+/-`, annotation count, `✓` viewed. Press `f` for the filter panel, `t` to toggle test files, `T` for tree/flat view.
2. **File diff** (`Enter`) — `s` inline ↔ side-by-side, `F` hunks ↔ full file, `Enter` on `⋯` expands a gap, `]`/`[` next/prev file, `}`/`{` next/prev change, `W` wrap long lines, `H`/`L`/`0` horizontal scroll, `b` sidebar, `w` ignore whitespace.
3. **Annotate** — `a` on a line, `V`…`a` for a range, `A` for the whole file, `M` for a global note. `Ctrl-S` saves, `Ctrl-E` opens `$EDITOR`, `e`/`d`/`r` edit/delete/resolve, `z` fold bodies, `C` annotation list.
4. **Hand back** — `Y` copies all Draft annotations as numbered Markdown; inside Rex, `P` pastes them into the auto-detected agent block and **`Ctrl-S` while browsing pastes and submits**. In the annotation editor `Ctrl-S` only saves.
5. **Re-review** — when the agent edits files, the status bar shows `● changes detected — R to reload`; `R` reloads, marks changed anchors *outdated*, and clears `✓` viewed on modified files.

Path restrictions do not split a session. `C` shows all annotations and labels those outside the scope; `o` toggles the scoped list. `Y`/`P` still include **all session drafts**. To export only comments on selected files, use `redmark feedback -- src/`. Clipboard and stdout exports do not mark drafts Sent.

Press **`?`** anywhere in the app to view all shortcuts, or **`Ctrl-T`** to preview and switch themes.

## Configuration

Layered: built-in defaults → `~/.config/redmark/config.toml` → `<repo>/.redmark.toml` (committable).

```toml
theme = "terminal"                          # default; or dark, light, tokyo-night, gruvbox-dark, solarized-dark, solarized-light
auto_reload = false
agents = ["claude", "codex", "gemini"]      # process names treated as agents in Rex

[categories]
docs = ["docs/**", "*.md"]                  # custom category (shown in the filter panel)
test = { hidden = true }                    # hide tests by default
lock = { mode = "replace", patterns = ["**/Cargo.lock"] }

[rex]
submit = false                              # P also presses Enter

[feedback]
template = "Please fix ({count}, {target}):"

[clipboard]
osc52 = true
system = true
```

## Storage

Annotations and viewed marks live under `<git-dir>/redmark/v2/sessions/`, outside the working tree. Sessions are separate per worktree and reviewed branch. Changing the diff base or committing on that branch keeps the comments. Tags and explicit commit IDs share a session when they resolve to the same commit.

Only one interactive Redmark instance can write to a session at a time. Use `Tab` in that instance to switch views. While it is open, `redmark feedback` can still export the latest saved annotations. Other branches and worktrees remain available in separate instances.

**Upgrading:** Earlier per-target files stay untouched and are not automatically imported. Use `redmark diff --working` instead of `--target working` and `redmark feedback` instead of `--print-feedback`. `Ctrl-P` now opens Quick Open.

## Design Docs

- [Code review specification](docs/specs/0001-code-review.md)
- [Glossary](GLOSSARY.md) and [domain context](CONTEXT.md)
- [docs/adr](docs/adr) — architecture decision records

## License

[MIT](LICENSE)
