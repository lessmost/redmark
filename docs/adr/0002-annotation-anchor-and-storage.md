# 2. Annotations anchor to side line ranges with snapshots, stored in the git dir

Date: 2026-12-12
Status: Accepted

## Context
The core loop is annotate → send to agent → agent edits → review again. Annotations must survive restarts and remain meaningful (or visibly stale) after the diff changes. Each worktree has its own review.

## Decision
- **Anchor** a Line Annotation to `path + side (old|new) + start..end line` on that side's file, plus a **text snapshot** of the selected lines. Side defaults to `new`; deleted lines anchor on `old`. Ranges cannot cross hunk boundaries. File Annotations anchor to a path only.
- **Staleness**: an annotation is **Outdated** when the current content at its anchor no longer equals the snapshot. No fuzzy re-anchoring in MVP.
- **Storage**: one JSON file per Review Target at `<git-dir>/redmark/<review-target-key>.json`, where `<git-dir>` comes from `git rev-parse --git-dir` (distinct per worktree). Viewed marks live in the same file.

## Alternatives considered
- Anchor to diff-row / hunk index — trivial, but breaks on any diff change.
- In-memory only — loses work on exit.
- `.redmark/` in the working tree — pollutes `git status`, risks being committed, and gets swept into the agent's own diff.

## Consequences
- Annotations are invisible to other machines / clones (acceptable: review is local and personal).
- The snapshot doubles as the code excerpt in Review Feedback.
- Smart re-anchoring can be added later without changing the stored format (snapshot already present).
