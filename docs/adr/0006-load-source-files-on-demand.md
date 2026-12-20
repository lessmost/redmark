# 6. Load source files on demand from the reviewed state

Date: 2026-12-20
Status: Accepted for implementation

An unchanged file has no patch, and a branch under review may never have been checked out. Code View therefore lists paths and minimal metadata from the selected working tree or Git revision, then reads source from that same state on demand. [ADR 0004](0004-full-context-diff-per-file.md) continues to govern Diff View.

A full repository can contain hundreds of thousands of paths. Enumerate paths in bulk, batch Git object reads, and bound the cache of source and highlighting data. Preview requests can become obsolete as the cursor moves, so cancel stale work and discard late results. Search streams results from the selected source and supports cancellation.

## Consequences

- Revision browsing, search, previews, and annotation checks must agree on the resolved revision. A local file with the same path can contain different code.
- Preview loading, highlighting, and search each have a single worker and one replaceable pending request. Cancellation is cooperative: a Git operation or a syntax line already in progress may finish before the worker picks up the latest request.
- Working-tree search results are checked against freshly read source before navigation. If the matching line has changed, ask the reviewer to search again rather than selecting an unrelated line in an older preview.
- Reload invalidates affected cached data. Checking stored progress and annotations requires reading only marked or annotated paths, including paths missing from the diff.
- The first preview of a file may take longer. Startup avoids reading every file body or spawning a Git process for each path. See the [Code View specification](../specs/0001-code-review.md) for limits and acceptance checks.
