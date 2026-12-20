# Redmark

Redmark helps reviewers read code, annotate it, and send feedback to a coding agent.

## Review scope

**Review Session**

A review in one worktree of a named branch or a specific commit. Its **Diff View** and **Code View** share annotations and track **Viewed** marks separately.

**Diff View**

The view of changes between two states in a **Review Session**. It can show **Working Changes**, **Branch Changes**, or the changes introduced by a historical commit.

**Working Changes**

The changes from the current commit to the working tree, including staged, unstaged, and untracked work.

**Branch Changes**

The changes from the common ancestor of the base and reviewed branches to the reviewed branch tip, optionally including uncommitted work on the checked-out branch.

**Code View**

The view of source files in a working tree or revision, including unchanged files. When opened from **Diff View**, it shows the source on the right side of the comparison.

**Full File**

A presentation of one file in **Diff View** with all unchanged lines visible.

**Path Scope**

The files and directories selected for browsing, searching, or an explicit feedback export. A **Review Session** can contain annotations outside the current **Path Scope**.

## Review progress and feedback

**Viewed**

A reviewer's mark that they have examined a file's changes in **Diff View** or its complete contents in **Code View**. Each mark records progress in its own view.

**Annotation**

A reviewer's comment on the whole **Review Session**, a file, or a range of source lines. Its lifecycle state is Draft, Sent, or Resolved.

**Line Anchor**

The source location and excerpt that a line **Annotation** refers to. It can identify a line that was removed in **Diff View**.

**Outdated**

A flag on an **Annotation** whose file is gone or whose **Line Anchor** no longer matches the source. It is independent of the annotation's lifecycle state.

**Review Feedback**

A set of annotations from a **Review Session** prepared for a coding agent. It can include comments on both changed and unchanged files in the same message.
