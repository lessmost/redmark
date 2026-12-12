# 1. Rust + Ratatui, shelling out to the git CLI

Date: 2026-12-12
Status: Accepted

## Context
The tool must render very large diffs smoothly (virtualized scrolling), with syntax highlighting, intra-line (word-level) diff, and aligned side-by-side views. It must respect the user's git config, `.gitattributes`, and worktree semantics.

## Decision
- Implement in **Rust** with **Ratatui** (immediate-mode rendering suits virtualization of huge diffs; mature ecosystem: `syntect` / tree-sitter for highlighting, `similar` for word-level diff; prior art in delta, difftastic, gitui).
- Access git by **spawning the `git` CLI** (`git diff --numstat`, `git diff -U<n>`, `git show <ref>:<path>`, `git worktree list`, `git rev-parse --git-dir`) rather than libgit2 / gix.

## Alternatives considered
- Go + Bubble Tea v2 — faster to write, but long-list virtualization is DIY and word-diff ecosystem is weaker.
- TypeScript + OpenTUI / Ink — fastest for frontend-minded devs, could reuse t3code ideas, but needs a JS runtime and has the highest large-diff performance risk.
- libgit2 / gix — no subprocess overhead, but must re-implement config/attributes/worktree behaviour that the CLI gives for free.

## Consequences
- Slower initial development than Go/TS.
- Requires `git` on PATH; subprocess output parsing must be robust (use `-z` / porcelain formats where available).
