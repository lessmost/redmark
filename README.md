# redmark

[![CI](https://github.com/lessmost/redmark/actions/workflows/ci.yml/badge.svg)](https://github.com/lessmost/redmark/actions/workflows/ci.yml)
[![Release](https://github.com/lessmost/redmark/actions/workflows/release.yml/badge.svg)](https://github.com/lessmost/redmark/actions/workflows/release.yml)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)

A terminal UI for **reviewing code changes made by an AI coding agent**, annotating them, and sending structured feedback straight back to the agent — with first-class support for [Rex](https://www.superlogical.com/rex) and git worktrees.

## Features

- **Review Working or Branch changes** — automatically picks Working Changes (`HEAD` vs working tree, including untracked files) when dirty, or Branch Changes (`merge-base(main, HEAD)..HEAD`) when clean; switch targets in-UI with `m`.
- **First-class git worktrees** — run inside any worktree or pass `--worktree <path|branch>`; annotations and viewed marks are stored per worktree in `<git-dir>/redmark/`.
- **Clean diff reading** — inline & side-by-side layouts (`s`) with similarity realignment, word-level diff, syntax highlighting, hunks vs. full-file (`F`), gap expansion, soft-wrap (`W`), horizontal scroll (`H`/`L`/`0`), and ignore-whitespace (`w`).
- **Noise filtering** — hides `lock`, `snapshot`, and `generated` (`linguist-generated`) files by default; toggle tests (`t`) or customize categories in `.redmark.toml`.
- **Structured annotations** — line (`a`), multi-line range (`V`…`a`), file (`A`), and global (`M`) notes with `$EDITOR` support (`Ctrl-E`), staleness detection (*outdated*), and rename following.
- **Agent feedback loop** — exports numbered Markdown with code snapshots to clipboard (`y`/`Y`, OSC 52 + system fallback), stdout (`--print-feedback`), or directly into your agent's Rex block (`p`/`P`/`Ctrl-P`) via auto-detection.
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
  | REDMARK_VERSION=v0.1.0 REDMARK_INSTALL_DIR=/usr/local/bin sh
```

Or download manually from [GitHub Releases](https://github.com/lessmost/redmark/releases) (`aarch64`/`x86_64` for macOS and Linux):

```bash
tar -xzf redmark-v0.1.0-aarch64-apple-darwin.tar.gz
mv redmark-v0.1.0-aarch64-apple-darwin/redmark ~/.local/bin/
```

### From Source (Cargo)

```bash
cargo install --git https://github.com/lessmost/redmark
```

Or from a local clone:

```bash
git clone https://github.com/lessmost/redmark.git
cd redmark
cargo install --path .
```

## Quick Start

```bash
cd <repo or agent worktree>
redmark
```

### CLI Options

| Flag | Description |
|---|---|
| `--target working\|branch` | Force Working Changes or Branch Changes |
| `--base <ref>` | Override base branch for Branch Changes (implies `--target branch`) |
| `-u, --include-uncommitted` | Include uncommitted working-tree changes in Branch Changes |
| `--worktree <path\|branch>` | Review another git worktree |
| `--agent-block <id\|label>` | Target a specific Rex block (skips auto-detection) |
| `--theme <name>` | Override theme (`terminal`, `dark`, `light`, `tokyo-night`, `gruvbox-dark`, `solarized-dark`, `solarized-light`) |
| `--print-feedback` | Print Draft annotations as Markdown to stdout and exit (e.g. `redmark --print-feedback \| claude -p`) |
| `-C, --dir <path>` | Repository directory (default: current directory) |

## Workflow

1. **File list** — status (`A`/`M`/`D`/`R`), `+/-`, annotation count, `✓` viewed. Press `f` for the filter panel, `t` to toggle test files, `T` for tree/flat view.
2. **File diff** (`Enter`) — `s` inline ↔ side-by-side, `F` hunks ↔ full file, `Enter` on `⋯` expands a gap, `]`/`[` next/prev file, `}`/`{` next/prev change, `W` wrap long lines, `H`/`L`/`0` horizontal scroll, `b` sidebar, `w` ignore whitespace.
3. **Annotate** — `a` on a line, `V`…`a` for a range, `A` for the whole file, `M` for a global note. `Ctrl-S` saves, `Ctrl-E` opens `$EDITOR`, `e`/`d`/`r` edit/delete/resolve, `z` fold bodies, `C` annotation list.
4. **Hand back** — `Y` copies all Draft annotations as numbered Markdown; inside Rex, `P` pastes them into the auto-detected agent block and `Ctrl-P` pastes + submits.
5. **Re-review** — when the agent edits files, the status bar shows `● changes detected — R to reload`; `R` reloads, marks changed anchors *outdated*, and clears `✓` viewed on modified files.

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

Annotations and viewed marks live in `<git-dir>/redmark/<target>.json` — never in the working tree, and separate per worktree.

## Design Docs

- [CONTEXT.md](CONTEXT.md) — domain glossary and behaviour
- [docs/adr](docs/adr) — architecture decision records

## License

[MIT](LICENSE)
