# 0001. Review a complete codebase

Design confirmed on 2026-12-20.

A reviewer can explore an entire working tree or Git revision, including an unchanged repository. They can move between a change and its surrounding code, comment on both, and send one set of feedback to a coding agent. Source files remain read-only.

See the [glossary](../../GLOSSARY.md), [domain context](../../CONTEXT.md), [session decision](../adr/0005-share-annotations-across-review-views.md), and [source loading decision](../adr/0006-load-source-files-on-demand.md).

## 1. A review from start to finish

1. Run `redmark diff` on `feat/login`. Open a change in `src/login.rs` and annotate a call to `validate_token`.
2. Press `Tab` to read the same source line in Code View. Use `Ctrl-P` to open `src/auth/token.rs`, which has no changes. Select a range with `V` and annotate the existing validation logic with `a`.
3. Press `Tab` again. The previous diff location returns because `token.rs` has no patch. `C` shows both comments. `Y` copies both drafts. With Rex available, `P` sends both to the selected agent.
4. After the agent commits, reload. Both annotations still belong to the branch. The original source excerpts determine which comments are current. The reviewer can continue even if the diff becomes empty.

## 2. Command interface

```text
redmark [global-options]
redmark [global-options] diff [--working | --base <ref> [-u]]
redmark [global-options] review [<ref>] [-- <path>...]
redmark [global-options] feedback [<ref>] [--all] [--format markdown|json] [-- <path>...]
```

Global options include `-C` / `--dir`, `--worktree`, `--theme`, and `--agent-block`. Resolve the selected worktree before resolving refs, paths, or session storage. The new subcommands can replace the legacy top-level review flags. A general two-ref diff command is deferred.

| Example | Expected result |
|---|---|
| `redmark` or `redmark diff` | Start in Diff View. Select Working Changes for a dirty tree or an unborn branch, otherwise Branch Changes. An empty diff stays open with a hint to press `Tab`. |
| `redmark diff --working` | Compare `HEAD` with the working tree, including staged, unstaged, and non-ignored untracked work. Use the empty tree before the first commit. |
| `redmark diff --base develop` | Compare the merge base of `develop` and `HEAD` with `HEAD`. Add `-u` to use the working tree on the right. |
| `redmark review` | Read the complete working tree, even when clean. |
| `redmark review HEAD` | Read the committed snapshot, excluding uncommitted edits. |
| `redmark review origin/feat/login` | Read the locally available remote-tracking branch without changing the checkout. |
| `redmark review v1.0.0` | Read the commit selected by the tag. A commit ID is also accepted. |
| `redmark review main -- src/auth/ src/api/` | Restrict navigation and search to the union of these directories in `main`. |
| `redmark review -- src/main.rs:120` | Open one file directly at source line 120. |
| `redmark feedback main --format json -- src/auth/` | Export drafts for the given path in the local `main` session as JSON. |

`--` separates refs from paths, including when a file and branch have the same name. Resolve a path against the selected source. A missing ref or path must be reported without silently switching to a different source or widening the scope.

## 3. Session identity and source selection

The reviewed identity and worktree select the session. The comparison base, initial view, and Path Scope do not divide that session. A source specifies which file contents the reviewer sees. Several sources can belong to one session.

| Entry on `feat/login` | Session in the selected worktree | Code View source | First comparison when entering Diff View |
|---|---|---|---|
| `review` | Local `feat/login` | Working tree | Working Changes if dirty, otherwise Branch Changes |
| `review HEAD` | Local `feat/login` | Resolved `HEAD` | Base branch against `HEAD` |
| `review feat/pay` | Local `feat/pay` | Resolved `feat/pay` tip | Base branch against `feat/pay` |
| `review main` with base `main` | Local `main` | Resolved `main` tip | Empty comparison of `main` with itself |
| `review origin/main` | Remote-tracking `origin/main` | Resolved `origin/main` tip | Base branch against `origin/main` |
| `review <tag>` or `review <commit>` | Resolved commit ID | That commit | First parent against that commit |

Branch comparisons start at the merge base with the repository's default base branch, normally `main` or `master`. Preserve an already chosen comparison when returning to it in the same review. Changing the base keeps the annotations. An explicit commit and a tag pointing to it share a historical session, separate from a branch at the same commit.

**Source consistency.** From Diff View, `Tab` opens the right side of the active comparison. Working Changes and Branch Changes with `-u` show the working tree. A committed diff shows the reviewed revision. Use that same source for the tree, previews, search, line numbers, and new annotations. Resolve a moving ref once per load and refresh it on reload. A historical review stays on its commit.

For example, while checked out on `feat/login` with dirty `src/config.rs`, run `redmark review main`. Opening or searching `src/config.rs` reads `main`. An annotation belongs to `main` and is exported by `redmark feedback main`. Neither the working file nor the checked-out branch changes.

**Storage.** Keep session data in `<git-dir>/redmark/v2/sessions/` using the selected worktree's Git directory. Preserve branch identity across commits. Distinguish local branches, remote-tracking refs, and commit IDs without path collisions. Do not import, overwrite, or delete legacy per-target files. Old drafts remain on disk and are absent from v2 sessions.

## 4. Reading and navigation

Code View defaults to a file tree beside a source pane. Show the reviewed source, active view, file path, cursor line, annotation count, and active filters or scope. Narrow terminals show one pane at a time. The tree includes Git status and per-file annotation counts. Source uses line numbers, syntax highlighting, optional soft wrapping, change markers, and annotations. Only Diff View renders removed lines. `F` continues to control the amount of context in one diff.

| Input | Behavior |
|---|---|
| `Tab` | Switch views while browsing. Preserve file and source line where possible. Otherwise restore the destination's last location. |
| `j` / `k`, `h` / `l` in tree | Move with preview, collapse or expand directories. Previewing leaves keyboard focus in the tree. |
| `Enter`, `Esc` | Focus the selected source, then return to the tree. Active dialogs handle their own keys first. |
| `b`, `T`, `W` | Toggle the tree pane, tree/flat layout, and wrapping respectively. |
| `Ctrl-P` | Quick Open by fuzzy file name or path, including directory prefixes and an optional `:line` suffix. |
| `:` | Jump to a source line in the current file. |
| `/`, `Ctrl-F`, `*` | Search the file, search the project, or search for the word under the cursor. Text search offers regex mode. |
| `n` / `N` | Move between matches while search is active. Resume annotation navigation when search exits. |
| `Ctrl-O` | Return through reading history. Forward navigation must use a key distinct from `Tab` and `Ctrl-I`. |
| `f`, `t`, `v` | Open filters, toggle tests, or toggle Viewed in the active view. |
| `C`, `?` | Open the shared Annotation List or help. |

Group project search results by file. Selecting a result opens the matching source line for reading or annotation. Keep the two views' navigation and filter state independent. Returning from an unchanged file restores the previous diff location. A removed file has no source on the right, so retain the diff location for the return trip.

**File membership.** For the working tree, show tracked files present on disk and non-ignored untracked files, including dotfiles. For a revision, list only its own entries. Exclude Git metadata. A tracked file remains eligible even if an ignore pattern matches it. Code View initially includes tests, locks, snapshots, and generated files. Diff View keeps its existing defaults. Category toggles reset on exit.

**Path Scope.** Limit browsing, Quick Open, and project search to requested paths. Show all session annotations in `C` by default, label entries outside the scope, and offer a scope-only filter. A scope containing 3 of 10 drafts still gives 10 drafts for the session-wide send action. An explicit scoped export can select the 3. A filter never deletes annotations or changes their validity.

## 5. Annotations, progress, and reload

Both views support `a` for a line or selected range, `A` for a file, and `M` for a global note. Keep edit, delete, resolve, folding, multi-select, copy, and send actions. The editor uses `Ctrl-S` to save locally. Store the original excerpt and source location with each line annotation. Code View ranges use contiguous source lines. Diff View preserves old/new sides and existing hunk boundaries.

On reload, validate against actual source on the anchored side, even if a path is filtered out or absent from the diff. Follow a Git-detected rename before checking the new path. Preserve the saved excerpt for feedback.

| Event | Expected validity |
|---|---|
| The file leaves the diff or is hidden | Unchanged if the anchored source still matches. |
| The file changes elsewhere | Current if the same lines still match at the same location. |
| The selected lines change or move away from their saved range | Outdated. No fuzzy relocation in this release. |
| Git reports a rename and the range matches | Follow the new path and keep the annotation current. |
| The file disappears on the anchored side | File and line annotations become Outdated. A deleted-line comment checks its old side. |
| Any source change | Global annotations remain current. File annotations stay current while the file exists. |

Outdated is independent of Draft, Sent, and Resolved. Editing a Sent comment returns it to Draft. Use the existing reload notification and `R`, or `auto_reload` with position preservation. Maintain separate Viewed marks for examining a patch and reading a complete file. Clear a mark when the reviewed content changes. A view switch or filter toggle alone leaves both marks intact.

## 6. Feedback and delivery

`redmark feedback` selects the current session. An explicit ref follows the same identity rules as `review`. Export without starting the TUI or changing annotation state.

| Invocation | Selection and output |
|---|---|
| `redmark feedback` | Session drafts in numbered Markdown, including comments from both views. |
| `redmark feedback main` | Drafts in the local `main` session. |
| `redmark feedback -- src/auth/` | Drafts matching the requested path. |
| `redmark feedback --all` | Draft, Sent, and Resolved entries with each state identified. |
| `redmark feedback --format json` | Structured output suitable for a script. Combine with a ref, `--all`, or paths. |

Markdown retains `feedback.template`, the reviewed source, paths, line ranges, code excerpts, and global or whole-file labels. JSON must preserve session identity, annotation kind, path and side where applicable, range, excerpt, comment, lifecycle state, and Outdated flag. Keep diagnostics off stdout. The root object has `session`, `source`, and `annotations`. Each entry has `id`, `kind`, `path`, `comment`, `state`, and `outdated`; line comments add `side`, `start`, `end`, and `snapshot`.

`y` / `Y` copy the current comment or all drafts. `p` / `P` send the current comment or all drafts through Rex. `Ctrl-S` while browsing sends all drafts and submits. The annotation editor and active dialogs take precedence. `Ctrl-P` only opens Quick Open. Plain `s` keeps its diff layout action. Only successful Rex delivery marks the delivered drafts Sent. With Rex unavailable, keep clipboard and stdout available.

## 7. Large repositories

- Enumerate paths and essential metadata in bulk. Expand and render tree rows as needed. Startup must avoid reading every file body or invoking Git once per path.
- Debounce rapid preview changes. Cancel superseded work and ignore late results. Cache source and highlighting in a bounded LRU keyed by source identity and path. Invalidate stale entries on reload.
- Run project search in the background, deliver partial results, and support cancellation. A cancelled search cannot replace results from a newer query or source.
- Above 1 MiB skip syntax highlighting. Above 5 MiB show an oversized-file notice by default. Show binary metadata including size when available. Avoid presenting either placeholder as annotatable source lines.
- Revalidate only paths with annotations or Viewed marks. Batch Git reads, including for unchanged paths. Keep [full-context diff rendering](../adr/0004-full-context-diff-per-file.md) for changed files.

## 8. Boundary defaults for implementation

The following defaults cover cases beyond the confirmed examples. Verify them during implementation.

- A detached `HEAD` uses its resolved commit identity. Compare a root commit with Git's empty tree. If a base cannot be resolved, keep Code View usable and explain why the diff is unavailable.
- Use `Alt-Right` for forward navigation where the terminal supports it. Keep `Tab` reserved for switching views.
- A path-only export omits global notes because they have no matching path. An unscoped export includes them.
- For a new diff comparison, invalidate Diff Viewed when the patch changes even if the right-side file is identical. Preserve Code Viewed when that file's contents still match.

## 9. Acceptance checks

| Case | Action and observable result |
|---|---|
| Clean base | On clean `main`, bare `redmark` opens an empty diff. `Tab` shows tracked files. `redmark review` goes directly to them. |
| Two versions of one path | Dirty a committed line. Compare `review`, `review HEAD`, and a committed diff followed by `Tab`. Only the working-tree source shows the edit. |
| Another branch | Run the `feat/login` and `main` example in section 3. Verify preview, search, export, and unchanged checkout. |
| Shared feedback | Complete section 1. Verify both paths appear once in the same feedback. Reload with the second file unchanged and verify its comment stays current. |
| Independent progress | Mark a diff Viewed, switch to source, and verify the source mark is clear. Toggle a source filter and verify the diff filter is unchanged. |
| Lifecycle | Rename, edit, then delete an annotated file across separate reloads. Verify path following, snapshot mismatch, deletion, and global notes against section 5. |
| Scope and search | Use two directories, a single `file:line`, and a directory with 3 of 10 drafts. Verify Quick Open, search, list labels, scope filter, scoped export, and all-draft delivery. |
| Input dispatch | In a narrow and wide terminal, test preview focus, view restoration, search exit, and editor save. Use a fake Rex sink to verify `Ctrl-P` never sends and editor `Ctrl-S` never submits. |
| Persistence | Restart, change the comparison base, and commit on the same branch. Verify drafts persist. Switch worktrees or branches and verify isolation. A tag and its commit ID reopen the same historical review. Legacy files remain byte-identical. |
| Export | Parse JSON, check Markdown templates, combine paths with `--all`, and compare lifecycle states before and after export. Simulate failed Rex delivery and verify drafts remain unsent. |
| Scale | Instrument a large file tree. Check bulk listing, bounded caching, delayed previews, cancellation, and stale-result rejection. Test files exactly at and just above each size threshold plus a binary file. |

## 10. Implementation sequence

1. Resolve CLI sources, comparisons, and session identities. Add Git fixture tests for clean, dirty, historical, and alternate-worktree cases. Introduce isolated v2 storage.
2. Add bulk source listing and lazy file access. Build the tree, preview, single-pane fallback, source display, and `Tab` transitions.
3. Share annotations, split Viewed progress, validate anchors, and implement the scoped Markdown and JSON exports. Test with fake delivery sinks.
4. Add Quick Open, search, navigation history, and key dispatch. Exercise cancellation and resource limits. Update help and README with the new CLI and legacy-data behavior before release.

Source editing, LSP-based navigation, fuzzy annotation relocation, automatic migration, and arbitrary two-ref diff syntax remain outside this release.
