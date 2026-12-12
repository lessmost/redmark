//! Review Target: which two states are compared.

use std::path::Path;

use anyhow::{Result, bail};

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
}

impl Resolved {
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

impl ReviewTarget {
    /// Stable storage key; deliberately excludes commit ids so annotations
    /// survive the agent committing.
    pub fn key(&self) -> String {
        match self {
            ReviewTarget::Working => "working".into(),
            ReviewTarget::Branch {
                base,
                include_uncommitted,
            } => {
                let safe: String = base
                    .chars()
                    .map(|c| {
                        if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                            c
                        } else {
                            '_'
                        }
                    })
                    .collect();
                format!(
                    "branch-{safe}{}",
                    if *include_uncommitted { "+wt" } else { "" }
                )
            }
        }
    }

    pub fn label(&self, git: &Git) -> String {
        match self {
            ReviewTarget::Working => "Working Changes: HEAD vs working tree".into(),
            ReviewTarget::Branch {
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
        }
    }

    pub fn resolve(&self, git: &Git) -> Result<Resolved> {
        match self {
            ReviewTarget::Working => Ok(Resolved {
                left: if git.has_head() {
                    "HEAD".into()
                } else {
                    EMPTY_TREE.into()
                },
                right: Right::Worktree,
            }),
            ReviewTarget::Branch {
                base,
                include_uncommitted,
            } => {
                if !git.has_head() {
                    bail!("branch review needs at least one commit");
                }
                if !git.rev_exists(base) {
                    bail!("base `{base}` does not exist (use --base <ref>)");
                }
                let mb = git.merge_base(base, "HEAD")?;
                Ok(Resolved {
                    left: mb,
                    right: if *include_uncommitted {
                        Right::Worktree
                    } else {
                        Right::Rev("HEAD".into())
                    },
                })
            }
        }
    }
}

/// Pick the target: explicit kind wins; otherwise dirty tree → Working, else Branch.
pub fn choose_target(
    git: &Git,
    kind: Option<TargetKind>,
    base_override: Option<&str>,
    include_uncommitted: bool,
) -> Result<ReviewTarget> {
    let base = || -> Result<String> {
        match base_override {
            Some(b) => Ok(b.to_string()),
            None => git.default_base().ok_or_else(|| {
                anyhow::anyhow!("cannot find default branch (main/master); pass --base <ref>")
            }),
        }
    };
    let kind = match kind {
        Some(k) => k,
        None if base_override.is_some() => TargetKind::Branch,
        None if git.is_dirty()? || !git.has_head() => TargetKind::Working,
        None => TargetKind::Branch,
    };
    Ok(match kind {
        TargetKind::Working => ReviewTarget::Working,
        TargetKind::Branch => ReviewTarget::Branch {
            base: base()?,
            include_uncommitted,
        },
    })
}

/// Resolve `--worktree <path|branch>` to a directory.
pub fn find_worktree(git: &Git, spec: &str) -> Result<std::path::PathBuf> {
    let p = Path::new(spec);
    if p.is_dir() {
        return Ok(p.canonicalize()?);
    }
    for w in git.worktrees()? {
        if w.branch.as_deref() == Some(spec)
            || w.path.file_name().and_then(|n| n.to_str()) == Some(spec)
        {
            return Ok(w.path);
        }
    }
    bail!("no worktree matches `{spec}`")
}
