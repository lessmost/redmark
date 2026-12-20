//! Review source, session identity, and the comparison shown in Diff View.

use anyhow::{Context, Result, bail, ensure};

use crate::git::{EMPTY_TREE, Git};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReviewTarget {
    /// `HEAD` vs working tree (staged + unstaged + untracked).
    Working,
    /// `merge-base(base, HEAD)` vs `HEAD` (or vs working tree).
    Branch {
        base: String,
        include_uncommitted: bool,
    },
    /// A named branch, not necessarily checked out. Keep the full ref for reload.
    Revision {
        reference: String,
        base: Option<String>,
        worktree: bool,
    },
    /// Tags and explicit commits stay pinned, even if a tag is moved.
    Commit { sha: String, worktree: bool },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetKind {
    Working,
    Branch,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Right {
    Worktree,
    Rev(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    pub left: String,
    pub right: Right,
    /// The source remains readable, but there is no meaningful diff to list.
    pub unavailable: bool,
}

impl Resolved {
    fn comparison(left: String, right: Right) -> Self {
        Self {
            left,
            right,
            unavailable: false,
        }
    }

    fn branch(
        git: &Git,
        reference: &str,
        base: Option<&str>,
        worktree: bool,
        label: &mut String,
    ) -> Result<Self> {
        // A missing source is fatal. A missing or unrelated default base only
        // disables the diff; keep the pinned source available for browsing.
        let tip = commit(git, reference)?;
        let left = match base {
            None => Err(anyhow::anyhow!("no default base branch (main/master)")),
            Some(base) if base == short_ref(reference) => Ok(tip.clone()),
            Some(base) => commit(git, base).and_then(|base_sha| {
                git.merge_base(&base_sha, &tip)
                    .with_context(|| format!("no merge base with {base}"))
            }),
        };
        let unavailable = left.is_err();
        let left = left.unwrap_or_else(|err| {
            label.push_str(&format!(" (diff unavailable: {err})"));
            tip.clone()
        });
        let right = if worktree {
            Right::Worktree
        } else {
            Right::Rev(tip)
        };
        Ok(Self {
            left,
            right,
            unavailable,
        })
    }

    /// Revision arguments for `git diff`.
    pub fn diff_args(&self) -> Vec<String> {
        match &self.right {
            Right::Worktree => vec![self.left.clone()],
            Right::Rev(r) => vec![self.left.clone(), r.clone()],
        }
    }
    pub fn includes_worktree(&self) -> bool {
        self.right == Right::Worktree
    }
}

fn commit(git: &Git, reference: &str) -> Result<String> {
    git.run_str(&[
        "rev-parse",
        "--verify",
        "--end-of-options",
        &format!("{reference}^{{commit}}"),
    ])
    .with_context(|| format!("cannot resolve `{reference}` to a commit"))
}

fn head_identity(git: &Git) -> Result<String> {
    // symbolic-ref also works on unborn branches. Don't use --short: it can
    // disambiguate a branch from a tag by returning a different spelling.
    git.run_str(&["symbolic-ref", "-q", "HEAD"])
        .or_else(|_| commit(git, "HEAD"))
}

fn short_ref(reference: &str) -> &str {
    reference
        .strip_prefix("refs/heads/")
        .or_else(|| reference.strip_prefix("refs/remotes/"))
        .unwrap_or(reference)
}

impl ReviewTarget {
    /// Select Code View's source and its first comparison, without checking out
    /// another branch. No ref always means the working tree, even when clean.
    pub fn review(git: &Git, reference: Option<&str>) -> Result<Self> {
        let Some(reference) = reference else {
            return choose_target(git, None, None, true);
        };
        let out = git.raw(&[
            "rev-parse",
            "--verify",
            "--symbolic-full-name",
            "--end-of-options",
            reference,
        ])?;
        ensure!(out.success(), "cannot resolve review ref `{reference}`");
        let canonical = out.stdout_str().trim().to_owned();
        // Git can return success with no symbolic name for both literal SHAs
        // and ambiguous refs. Never silently treat the latter as a tag.
        ensure!(
            !canonical.is_empty() || out.stderr.is_empty(),
            "ambiguous review ref `{reference}`; specify the full ref name"
        );
        if canonical.starts_with("refs/heads/") || canonical.starts_with("refs/remotes/") {
            Ok(Self::Revision {
                reference: canonical,
                base: git.default_base(),
                worktree: false,
            })
        } else {
            Ok(Self::Commit {
                sha: commit(git, reference)?,
                worktree: false,
            })
        }
    }

    /// Stable within a worktree across view, scope, and comparison changes.
    pub fn identity(&self, git: &Git) -> Result<String> {
        match self {
            Self::Working
            | Self::Branch { .. }
            | Self::Revision { worktree: true, .. }
            | Self::Commit { worktree: true, .. } => head_identity(git),
            Self::Revision { reference, .. } => Ok(reference.clone()),
            Self::Commit { sha, .. } => Ok(sha.clone()),
        }
    }

    pub fn label(&self, git: &Git) -> String {
        match self {
            Self::Working => "Working Changes: HEAD vs working tree".into(),
            Self::Branch {
                base,
                include_uncommitted,
            } => {
                let head = git.current_branch().unwrap_or_else(|| "HEAD".into());
                format!(
                    "Branch Changes: {base}...{head}{}",
                    if *include_uncommitted {
                        " + uncommitted"
                    } else {
                        ""
                    }
                )
            }
            Self::Revision {
                reference,
                base,
                worktree,
            } => {
                let name = short_ref(reference);
                match base {
                    Some(base) => format!("Branch Changes: {base}...{name}"),
                    None if *worktree => format!("Working tree on {name}"),
                    None => format!("Branch: {name}"),
                }
            }
            Self::Commit { sha, worktree } => {
                if *worktree {
                    format!("Working tree on {sha}")
                } else {
                    format!("Commit: {sha}")
                }
            }
        }
    }

    pub fn resolve(&self, git: &Git) -> Result<Resolved> {
        self.resolve_with_label(git).map(|(resolved, _)| resolved)
    }

    /// Only immutable object IDs enter a loaded comparison. Reload resolves a
    /// moving branch again; all reads between loads use this same snapshot.
    pub fn resolve_with_label(&self, git: &Git) -> Result<(Resolved, String)> {
        let mut label = self.label(git);
        let resolved = match self {
            Self::Working => {
                let head = git.raw(&["rev-parse", "--verify", "-q", "HEAD^{commit}"])?;
                let left = match head.status {
                    0 => head.stdout_str().trim().to_owned(),
                    1 => EMPTY_TREE.into(), // unborn branch
                    _ => bail!("cannot resolve HEAD: {}", head.stderr_str().trim()),
                };
                Resolved::comparison(left, Right::Worktree)
            }
            Self::Commit { sha, worktree } => {
                let parents = git.run_str(&["rev-list", "--parents", "-n1", sha])?;
                let left = parents.split_whitespace().nth(1).unwrap_or(EMPTY_TREE);
                let right = if *worktree {
                    Right::Worktree
                } else {
                    Right::Rev(sha.clone())
                };
                Resolved::comparison(left.into(), right)
            }
            Self::Branch {
                base,
                include_uncommitted,
            } => Resolved::branch(git, "HEAD", Some(base), *include_uncommitted, &mut label)?,
            Self::Revision {
                reference,
                base,
                worktree,
            } => Resolved::branch(git, reference, base.as_deref(), *worktree, &mut label)?,
        };
        Ok((resolved, label))
    }
}

/// Explicit kind wins; otherwise a dirty or unborn checkout starts in Working.
pub fn choose_target(
    git: &Git,
    kind: Option<TargetKind>,
    base_override: Option<&str>,
    include_uncommitted: bool,
) -> Result<ReviewTarget> {
    if kind == Some(TargetKind::Working)
        || (kind.is_none() && base_override.is_none() && (git.is_dirty()? || !git.has_head()))
    {
        return Ok(ReviewTarget::Working);
    }
    if let Some(base) = base_override {
        return Ok(ReviewTarget::Branch {
            base: base.into(),
            include_uncommitted,
        });
    }
    let identity = head_identity(git)?;
    if !identity.starts_with("refs/") {
        return Ok(ReviewTarget::Commit {
            sha: identity,
            worktree: include_uncommitted,
        });
    }
    Ok(match git.default_base() {
        Some(base) => ReviewTarget::Branch {
            base,
            include_uncommitted,
        },
        None => ReviewTarget::Revision {
            reference: identity,
            base: None,
            worktree: include_uncommitted,
        },
    })
}

/// Resolve `--worktree <path|branch>` to a directory.
pub fn find_worktree(git: &Git, spec: &str) -> Result<std::path::PathBuf> {
    let trees = git.worktrees()?;
    if let Some(w) = trees.iter().find(|w| w.branch.as_deref() == Some(spec)) {
        return Ok(w.path.clone());
    }
    let path = git.root.join(spec);
    if path.is_dir() {
        return Ok(path.canonicalize()?);
    }
    for w in trees {
        if w.path.file_name().and_then(|n| n.to_str()) == Some(spec) {
            return Ok(w.path);
        }
    }
    bail!("no worktree matches `{spec}`")
}
