//! A loaded review: target + changed files.

use anyhow::Result;

use crate::git::Git;
use crate::model::{FileChange, FileDiff, Status};
use crate::patch;
use crate::target::{Resolved, ReviewTarget};

pub struct Session {
    pub git: Git,
    pub target: ReviewTarget,
    pub resolved: Resolved,
    pub label: String,
    pub files: Vec<FileChange>,
}

impl Session {
    pub fn load(git: Git, target: ReviewTarget, ignore_ws: bool) -> Result<Self> {
        let resolved = target.resolve(&git)?;
        let label = target.label(&git);
        let files = list_files(&git, &resolved, ignore_ws)?;
        Ok(Self {
            git,
            target,
            resolved,
            label,
            files,
        })
    }

    pub fn reload(&mut self, ignore_ws: bool) -> Result<()> {
        self.resolved = self.target.resolve(&self.git)?;
        self.label = self.target.label(&self.git);
        self.files = list_files(&self.git, &self.resolved, ignore_ws)?;
        Ok(())
    }

    pub fn file_diff(&self, idx: usize, ignore_ws: bool) -> Result<FileDiff> {
        patch::load_file_diff(&self.git, &self.resolved, &self.files[idx], ignore_ws)
    }

    pub fn find(&self, path: &str) -> Option<usize> {
        self.files.iter().position(|f| f.path == path)
    }
}

pub fn list_files(git: &Git, resolved: &Resolved, ignore_ws: bool) -> Result<Vec<FileChange>> {
    let mut files = git.changed_files(&resolved.diff_args(), ignore_ws)?;
    if resolved.includes_worktree() {
        for path in git.untracked()? {
            if files.iter().any(|f| f.path == path) {
                continue;
            }
            let bytes = std::fs::read(git.root.join(&path)).unwrap_or_default();
            let binary = bytes.iter().take(8000).any(|b| *b == 0);
            let added = if binary {
                0
            } else {
                let n = bytes.iter().filter(|b| **b == b'\n').count();
                (n + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"))) as u32
            };
            files.push(FileChange {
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
