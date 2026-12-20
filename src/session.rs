//! The comparison and the source browser share a worktree-local review identity.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path};

use anyhow::{Result, ensure};

use crate::annotation::{Anchor, Store, content_hash};
use crate::git::{Git, parse_name_status};
use crate::model::{FileChange, FileDiff, Side, Status};
use crate::target::{Resolved, ReviewTarget, Right};
use crate::{patch, source};

pub struct Session {
    pub git: Git,
    pub target: ReviewTarget,
    pub resolved: Resolved,
    pub identity: String,
    pub label: String,
    /// Always the full change set, even when the browser is restricted to a subtree.
    pub files: Vec<FileChange>,
    pub scopes: Vec<String>,
    pub source_paths: Option<Vec<String>>,
    stats_pending: bool,
    source_commit: Option<String>,
}

impl Session {
    pub fn load(git: Git, target: ReviewTarget, ignore_ws: bool) -> Result<Self> {
        Self::open(git, target, ignore_ws, false)
    }

    pub fn load_code(git: Git, target: ReviewTarget, ignore_ws: bool) -> Result<Self> {
        Self::open(git, target, ignore_ws, true)
    }

    fn open(git: Git, target: ReviewTarget, ignore_ws: bool, lightweight: bool) -> Result<Self> {
        let identity = target.identity(&git)?;
        let (resolved, label) = target.resolve_with_label(&git)?;
        let source_commit = match &resolved.right {
            Right::Rev(sha) => Some(sha.clone()),
            Right::Worktree => git
                .run_str(&["rev-parse", "--verify", "HEAD^{commit}"])
                .ok(),
        };
        let files = changes(&git, &resolved, ignore_ws, lightweight)?;
        Ok(Self {
            git,
            target,
            resolved,
            identity,
            label,
            files,
            scopes: vec![],
            source_paths: None,
            stats_pending: lightweight,
            source_commit,
        })
    }

    pub fn reload(&mut self, ignore_ws: bool) -> Result<()> {
        let mut next = Self::open(
            self.git.clone(),
            self.target.clone(),
            ignore_ws,
            self.stats_pending,
        )?;
        ensure!(
            next.identity == self.identity,
            "checkout changed; reopen redmark to review the new branch"
        );
        next.scopes = self.scopes.clone();
        *self = next;
        Ok(())
    }

    /// Detect source transitions, not moves already present in a comparison.
    /// A read-only export uses exactly the same projection without saving it.
    pub fn align_store(&self, store: &mut Store) -> Result<(BTreeMap<String, String>, bool)> {
        let mut moves = BTreeMap::new();
        let Some(tip) = self.source_commit.as_deref() else {
            return Ok((moves, false));
        };
        let advanced = store.data.source_commit.as_deref() != Some(tip);
        let mut previous = store.data.worktree_renames.clone();
        if advanced
            && let Some(old) = &store.data.source_commit
            && matches!(old.len(), 40 | 64)
            && old.bytes().all(|b| b.is_ascii_hexdigit())
            && self.git.rev_exists(old)
        {
            for (old, new) in self.renames_since(old, Some(tip))? {
                // A staged move may now be committed. Don't move a replacement
                // file's annotations from the original pathname a second time.
                let from = previous.remove(&old).unwrap_or(old);
                if from != new {
                    moves.insert(from, new);
                }
            }
        }
        if self.resolved.includes_worktree() {
            let local = if self.resolved.left == tip && !self.resolved.unavailable {
                rename_map(&self.files)
            } else {
                self.renames_since(tip, None)?
            };
            // Compose the two steps, including a committed a → b followed by
            // a local b → c, before updating any annotation or Viewed mark.
            let origins: HashMap<_, _> = moves
                .iter()
                .map(|(from, to)| (to.clone(), from.clone()))
                .collect();
            for (old, new) in &local {
                let from = previous
                    .get(old)
                    .or_else(|| origins.get(old))
                    .unwrap_or(old);
                if from != new {
                    moves.insert(from.clone(), new.clone());
                }
            }
            previous = local;
        }
        let dirty = advanced || previous != store.data.worktree_renames;
        store.follow_renames(&moves);
        store.data.source_commit = self.source_commit.clone();
        store.data.worktree_renames = previous;
        Ok((moves, dirty))
    }

    fn renames_since(&self, old: &str, new: Option<&str>) -> Result<BTreeMap<String, String>> {
        let mut args = vec![
            "diff",
            "--no-ext-diff",
            "--name-status",
            "--diff-filter=R",
            "-M",
            "-z",
            old,
        ];
        args.extend(new);
        args.push("--");
        Ok(rename_map(&parse_name_status(&self.git.run(&args)?)))
    }

    pub fn ensure_stats(&mut self, ignore_ws: bool) -> Result<()> {
        if self.stats_pending {
            self.files = list_files(&self.git, &self.resolved, ignore_ws)?;
            self.stats_pending = false;
        }
        Ok(())
    }

    pub fn paths(&mut self) -> Result<&[String]> {
        if self.source_paths.is_none() {
            self.source_paths = Some(source::paths(&self.git, &self.resolved.right)?);
        }
        Ok(self.source_paths.as_deref().unwrap())
    }

    fn has_path(&mut self, path: &str, directory: bool) -> Result<bool> {
        let matches = |p: &str| Path::new(p).starts_with(path) && (!directory || p != path);
        Ok(self.paths()?.iter().any(|p| matches(p)) || self.files.iter().any(|f| matches(&f.path)))
    }

    /// Paths are repository-relative, with a literal `:` taking precedence over `:line`.
    pub fn set_scope(&mut self, paths: &[String]) -> Result<Option<u32>> {
        let mut line = None;
        let mut scopes = vec![];
        for raw in paths {
            let mut path = raw.trim_start_matches("./").trim_end_matches('/');
            if raw == "." || raw == "./" {
                scopes.push(String::new());
                continue;
            }
            let directory = raw.ends_with('/');
            if paths.len() == 1
                && !directory
                && let Some((file, num)) = path.rsplit_once(':')
                && let Ok(n) = num.parse::<u32>()
                && !self.has_path(path, false)?
            {
                ensure!(
                    n > 0 && self.paths()?.iter().any(|p| p == file),
                    "invalid file or line: {raw}"
                );
                line = Some(n);
                path = file;
            }
            ensure!(
                !path.is_empty()
                    && Path::new(path)
                        .components()
                        .all(|p| matches!(p, Component::Normal(_))),
                "invalid review path: {raw}"
            );
            ensure!(
                self.has_path(path, directory)?,
                "path not found in review: {path}"
            );
            scopes.push(path.to_owned());
        }
        self.scopes = scopes;
        Ok(line)
    }

    pub fn file_diff(&self, idx: usize, ignore_ws: bool) -> Result<FileDiff> {
        patch::load_file_diff(&self.git, &self.resolved, &self.files[idx], ignore_ws)
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.files
            .binary_search_by(|f| f.path.as_str().cmp(path))
            .ok()
    }

    fn old_path<'a>(&'a self, path: &'a str) -> &'a str {
        self.find(path)
            .and_then(|i| self.files[i].old_path.as_deref())
            .unwrap_or(path)
    }

    /// A patch changes when either side changes. Code progress only covers the source.
    pub fn fingerprints(&self, paths: &[String], code: bool) -> Result<HashMap<String, String>> {
        let mut hashes = HashMap::new();
        if paths.is_empty() {
            return Ok(hashes);
        }
        source::visit(
            &self.git,
            &self.resolved.right,
            paths,
            patch::MAX_PATCH_BYTES,
            |p, data| {
                if let Some(bytes) = data {
                    hashes.insert(p.to_owned(), content_hash(bytes));
                }
                true
            },
        )?;
        if code {
            return Ok(hashes);
        }
        let mut left = HashMap::new();
        let old: Vec<_> = paths
            .iter()
            .filter(|p| self.find(p).is_some())
            .map(|p| self.old_path(p).to_owned())
            .collect();
        if !old.is_empty() {
            source::visit(
                &self.git,
                &Right::Rev(self.resolved.left.clone()),
                &old,
                patch::MAX_PATCH_BYTES,
                |p, data| {
                    if let Some(bytes) = data {
                        left.insert(p.to_owned(), content_hash(bytes));
                    }
                    true
                },
            )?;
        }
        let mut result = HashMap::new();
        for p in paths {
            let Some(i) = self.find(p) else { continue };
            let f = &self.files[i];
            let old = left.get(self.old_path(p));
            let new = hashes.get(p);
            if (old.is_some() || f.status == Status::Added)
                && (new.is_some() || f.status == Status::Deleted)
            {
                result.insert(
                    p.clone(),
                    format!(
                        "{}:{:?}:{:?}:{old:?}:{new:?}",
                        f.status.letter(),
                        f.old_path,
                        f.modes
                    ),
                );
            }
        }
        Ok(result)
    }
}

fn rename_map(files: &[FileChange]) -> BTreeMap<String, String> {
    files
        .iter()
        .filter(|f| f.status == Status::Renamed)
        .filter_map(|f| Some((f.old_path.clone()?, f.path.clone())))
        .collect()
}

pub fn in_scope(path: &str, scopes: &[String]) -> bool {
    scopes.is_empty()
        || (!path.is_empty()
            && scopes
                .iter()
                .any(|scope| Path::new(path).starts_with(scope)))
}

/// Check actual file contents, not membership in a (possibly filtered) patch.
pub fn outdated(session: &Session, store: &Store) -> HashSet<u64> {
    let files: Vec<_> = store
        .data
        .annotations
        .iter()
        .filter(|a| a.anchor == Anchor::File)
        .collect();
    let paths: Vec<_> = files.iter().map(|a| a.path.clone()).collect();
    let existing =
        source::existing(&session.git, &session.resolved.right, &paths).unwrap_or_default();
    let mut stale: HashSet<_> = files
        .into_iter()
        .filter(|a| !existing.contains(a.path.as_str()))
        .map(|a| a.id)
        .collect();
    for side in [Side::New, Side::Old] {
        let mut by_path = HashMap::<String, Vec<_>>::new();
        for a in &store.data.annotations {
            if !matches!(&a.anchor, Anchor::Line { side: s, .. } if *s == side) {
                continue;
            }
            let path = if side == Side::Old {
                session.old_path(&a.path)
            } else {
                &a.path
            };
            by_path.entry(path.to_owned()).or_default().push(a);
            stale.insert(a.id);
        }
        if by_path.is_empty() {
            continue;
        }
        let left = Right::Rev(session.resolved.left.clone());
        let state = if side == Side::New {
            &session.resolved.right
        } else {
            &left
        };
        // Missing or unreadable anchors stay stale; unrelated annotations still validate.
        for id in source::matching_lines(&session.git, state, &by_path) {
            stale.remove(&id);
        }
    }
    stale
}

pub fn list_files(git: &Git, resolved: &Resolved, ignore_ws: bool) -> Result<Vec<FileChange>> {
    changes(git, resolved, ignore_ws, false)
}

fn changes(
    git: &Git,
    resolved: &Resolved,
    ignore_ws: bool,
    lightweight: bool,
) -> Result<Vec<FileChange>> {
    if resolved.unavailable {
        return Ok(vec![]);
    }
    let revs = resolved.diff_args();
    let mut files = if lightweight {
        let mut args = vec!["diff", "--no-ext-diff", "--raw", "-M", "-z"];
        if ignore_ws {
            args.push("-w");
        }
        args.extend(revs.iter().map(String::as_str));
        args.push("--");
        parse_name_status(&git.run(&args)?)
    } else {
        git.changed_files(&revs, ignore_ws)?
    };
    if resolved.includes_worktree() {
        let known: HashSet<_> = files.iter().map(|f| f.path.clone()).collect();
        for path in git.untracked()? {
            if known.contains(&path) {
                continue;
            }
            let bytes = if lightweight {
                vec![]
            } else {
                source::read(git, &Right::Worktree, &path).unwrap_or_default()
            };
            let binary = bytes.iter().take(8000).any(|b| *b == 0);
            let added = if binary {
                0
            } else {
                let n = bytes.iter().filter(|b| **b == b'\n').count();
                (n + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))) as u32
            };
            files.push(FileChange {
                modes: source::untracked_mode(git, &path).map(|mode| (0, mode)),
                path,
                old_path: None,
                status: Status::Added,
                added,
                removed: 0,
                binary,
                untracked: true,
            });
        }
    }
    files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(files)
}
