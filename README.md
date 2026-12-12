# redmark

A terminal UI for **reviewing code changes made by an AI coding agent**, annotating them, and sending the annotations back to the agent — with first-class support for [Rex](https://www.superlogical.com/rex) and git worktrees.

```
cargo install --path .
cd <repo or agent worktree>
redmark
```

## What it reviews

| Situation | What redmark shows |
|---|---|
| Working tree is dirty | **Working Changes**: `HEAD` vs working tree, incl. untracked files |
| Clean tree on a feature branch | **Branch Changes**: `merge-base(main, HEAD)` vs `HEAD` |

Options: `--target working|branch`, `--base <ref>`, `-u/--include-uncommitted`, `--worktree <path|branch>`, `--theme <name>`, `-C <dir>`.

## Workflow

1. **File list** — status, `+/-`, annotation count, ✓ viewed. Lock / snapshot / generated files are hidden by default (`f` filter panel, `t` toggles tests).
2. **File diff** (`Enter`) — `s` inline ↔ side-by-side, `F` hunks ↔ full file, `Enter` on `⋯` expands a gap, `]`/`[` next/prev file, `W` wrap long lines, `H`/`L`/`0` horizontal scroll, `w` ignore whitespace, `m` switch Review Target.
3. **Annotate** — `a` on a line, `V`…`a` for a range, `A` for the whole file, `M` for a global note. `Ctrl-S` saves, `Ctrl-E` opens `$EDITOR`.
4. **Hand back** — `Y` copies all Draft annotations as numbered Markdown (OSC 52 + system clipboard); inside Rex, `P` pastes them into the agent's block (auto-detected), `Ctrl-P` also presses Enter.
5. **Re-review** — when the agent edits files, the status bar shows `● changes detected`; `R` reloads, marks annotations whose code changed as *outdated*, and clears ✓ viewed on changed files.

`redmark --print-feedback` prints Draft feedback without the TUI (e.g. `redmark --print-feedback | claude -p`).

Press `?` in the app for all keys.

## Configuration

`~/.config/redmark/config.toml`, overridden by `<repo>/.redmark.toml`:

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

## Design docs

- [CONTEXT.md](CONTEXT.md) — domain glossary and behaviour
- [docs/adr](docs/adr) — architecture decisions
