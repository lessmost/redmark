# 4. Diff each file once with full context; derive hunks locally

Date: 2026-12-12
Status: Accepted

## Context
The File Diff view needs three presentations of the same file — Hunks (3 lines of context), expanded gaps, and Full File — and the cursor must stay on the same source line when switching. Syntax highlighting needs each side's full text. Results must match what `git diff` shows (diff algorithm, `-w`, binary detection, rename detection).

## Decision
For each file, run `git diff --no-color --no-ext-diff -M -U1000000 [-w] <revs> -- [<old>] <path>` once (untracked files: `git diff --no-index /dev/null <path>`). The whole file lands in a single hunk; parse it into a flat `Vec<DiffLine>` with old/new line numbers. Hunks mode collapses unchanged runs farther than 3 lines from a change into Gap rows locally. Each side's full text is reconstructed from the same lines for highlighting.

## Alternatives considered
- Parse normal `git diff -U3` and fetch more context on demand — Full File and gap expansion need extra git calls and a second line-number model.
- Load both sides' full text and diff with `similar` — full control, but results can diverge from `git diff` and we'd re-implement `-w`, binary and rename handling.

## Consequences
- Patch output scales with file size; patches > 5 MB are shown as "too large".
- With `-w`, context lines come from git's output, so highlighting of whitespace-only differences may be slightly off.
