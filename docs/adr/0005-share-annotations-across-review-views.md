# 5. Share annotations across views of a review session

Date: 2026-12-20
Status: Accepted for implementation

A reviewer following a change into an untouched file needs to send both findings to the agent together. A branch review therefore belongs to a worktree and branch, and a historical commit review is separate. Switching views, changing the comparison base, or committing on the same branch preserves the branch's annotations.

Use the reviewed branch even when another branch is checked out. Local and remote-tracking branches have distinct identities. Tags and explicit commits use the resolved commit ID within the worktree. Path restrictions affect navigation and explicit exports only.

Each view keeps its own Viewed marks because reviewing a patch can cover just a few lines of a large file. This supersedes the per-target storage scope in [ADR 0002](0002-annotation-anchor-and-storage.md). Its snapshot anchors and Git-directory storage still apply.

Persist the last reviewed source commit and the working-tree renames already applied to it. Follow transitions between those sources, not every rename in the current comparison. This keeps a new file that reuses a renamed path distinct from its predecessor. On export, project the same transitions in memory without advancing the stored baseline.

Each interactive review holds an exclusive lock on a stable file beside the session JSON. Acquire it before loading annotations and keep it across comparison changes within the session. Save through a unique temporary file and atomic replacement. Read-only exports can read the last complete save while the reviewer works. The operating system releases the lock when the process exits.

Legacy keys name a comparison and can omit the reviewed branch. Automatic migration could attribute comments to the wrong branch. Store new sessions under `<git-dir>/redmark/v2/sessions/` and leave legacy files untouched. Earlier drafts remain on disk and do not appear in new sessions.
