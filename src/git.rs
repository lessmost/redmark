//! Thin wrapper over the `git` CLI (see ADR 0001).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use crate::model::{FileChange, Status};
use crate::runner::{CommandRunner, Output};

pub const EMPTY_TREE: &str = "4b825dc642cb6eb9a060e54bf8d69288fbee4904";

#[derive(Clone)]
pub struct Git {
    runner: Arc<dyn CommandRunner>,
    /// Repository top level of the reviewed checkout.
    pub root: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Worktree {
    pub path: PathBuf,
    pub branch: Option<String>,
}

impl Git {
    /// Open the checkout containing `dir`.
    pub fn open(runner: Arc<dyn CommandRunner>, dir: &Path) -> Result<Self> {
        let out = runner.run("git", &["rev-parse", "--show-toplevel"], dir, None)?;
        if !out.success() {
            bail!(
                "not a git repository: {} ({})",
                dir.display(),
                out.stderr_str().trim()
            );
        }
        let root = PathBuf::from(out.stdout_str().trim());
        Ok(Self { runner, root })
    }

    pub fn runner(&self) -> Arc<dyn CommandRunner> {
        self.runner.clone()
    }

    pub fn raw(&self, args: &[&str]) -> Result<Output> {
        let mut full = vec!["-c", "core.quotepath=false"];
        full.extend_from_slice(args);
        self.runner.run("git", &full, &self.root, None)
    }

    pub fn raw_stdin(&self, args: &[&str], stdin: &[u8]) -> Result<Output> {
        let mut full = vec!["-c", "core.quotepath=false"];
        full.extend_from_slice(args);
        self.runner.run("git", &full, &self.root, Some(stdin))
    }

    /// Run and require exit status 0.
    pub fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        let out = self.raw(args)?;
        if !out.success() {
            bail!("git {} failed: {}", args.join(" "), out.stderr_str().trim());
        }
        Ok(out.stdout)
    }

    pub fn run_str(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8_lossy(&self.run(args)?).trim().to_string())
    }

    pub fn git_dir(&self) -> Result<PathBuf> {
        Ok(PathBuf::from(
            self.run_str(&["rev-parse", "--absolute-git-dir"])?,
        ))
    }

    /// The common git dir (shared by all worktrees).
    pub fn common_dir(&self) -> Result<PathBuf> {
        let p = PathBuf::from(self.run_str(&["rev-parse", "--git-common-dir"])?);
        Ok(if p.is_absolute() {
            p
        } else {
            self.root.join(p)
        })
    }

    pub fn rev_exists(&self, rev: &str) -> bool {
        let spec = format!("{rev}^{{commit}}");
        self.raw(&["rev-parse", "--verify", "-q", &spec])
            .map(|o| o.success())
            .unwrap_or(false)
    }

    pub fn has_head(&self) -> bool {
        self.rev_exists("HEAD")
    }

    pub fn current_branch(&self) -> Option<String> {
        self.run_str(&["symbolic-ref", "-q", "--short", "HEAD"])
            .ok()
            .filter(|s| !s.is_empty())
    }

    /// The repo's default branch: origin/HEAD's branch, else `main`, else `master`.
    /// Prefers the local branch of that name, falling back to `origin/<name>`.
    pub fn default_base(&self) -> Option<String> {
        let mut names: Vec<String> = Vec::new();
        if let Ok(s) = self.run_str(&["symbolic-ref", "-q", "refs/remotes/origin/HEAD"])
            && let Some(name) = s.strip_prefix("refs/remotes/origin/")
        {
            names.push(name.to_string());
        }
        names.push("main".into());
        names.push("master".into());
        for name in names {
            if self.rev_exists(&format!("refs/heads/{name}")) {
                return Some(name);
            }
            let remote = format!("origin/{name}");
            if self.rev_exists(&format!("refs/remotes/{remote}")) {
                return Some(remote);
            }
        }
        None
    }

    pub fn merge_base(&self, a: &str, b: &str) -> Result<String> {
        self.run_str(&["merge-base", a, b])
            .with_context(|| format!("no merge base between {a} and {b}"))
    }

    pub fn is_dirty(&self) -> Result<bool> {
        let out = self.run(&["status", "--porcelain", "-z", "--untracked-files=normal"])?;
        Ok(!out.is_empty())
    }

    pub fn untracked(&self) -> Result<Vec<String>> {
        let out = self.run(&["ls-files", "--others", "--exclude-standard", "-z"])?;
        Ok(split_z(&out).map(str::to_string).collect())
    }

    pub fn show(&self, rev: &str, path: &str) -> Result<Vec<u8>> {
        self.run(&["show", &format!("{rev}:{path}")])
    }

    pub fn worktrees(&self) -> Result<Vec<Worktree>> {
        let out = self.run(&["worktree", "list", "--porcelain", "-z"])?;
        Ok(parse_worktrees(&out))
    }

    /// Changed files between `diff_args` (e.g. `[left]` or `[left, right]`).
    pub fn changed_files(&self, diff_args: &[String], ignore_ws: bool) -> Result<Vec<FileChange>> {
        let mut base: Vec<&str> = vec!["diff", "--no-color", "--no-ext-diff", "-M", "-z"];
        if ignore_ws {
            base.push("-w");
        }
        let revs: Vec<&str> = diff_args.iter().map(String::as_str).collect();

        let mut ns = base.clone();
        ns.push("--raw");
        ns.extend(&revs);
        let name_status = self.run(&ns)?;

        let mut num = base;
        num.push("--numstat");
        num.extend(&revs);
        let numstat = self.run(&num)?;

        let mut files = parse_name_status(&name_status);
        let stats: std::collections::HashMap<_, _> = parse_numstat(&numstat)
            .into_iter()
            .map(|s| (s.path.clone(), s))
            .collect();
        for f in &mut files {
            if let Some(s) = stats.get(&f.path) {
                f.added = s.added.unwrap_or(0);
                f.removed = s.removed.unwrap_or(0);
                f.binary = s.added.is_none();
            }
        }
        Ok(files)
    }
}

pub fn split_z(buf: &[u8]) -> impl Iterator<Item = &str> {
    buf.split(|b| *b == 0)
        .filter(|s| !s.is_empty())
        .map(|s| std::str::from_utf8(s).unwrap_or(""))
}

pub fn parse_name_status(buf: &[u8]) -> Vec<FileChange> {
    let parts: Vec<&str> = split_z(buf).collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        // --raw -z has the same path records as --name-status -z, with modes
        // and object IDs before the status letter.
        let mut fields = parts[i].trim_start_matches(':').split_ascii_whitespace();
        let modes = if parts[i].starts_with(':') {
            let mut mode = || u32::from_str_radix(fields.next()?, 8).ok();
            mode().zip(mode())
        } else {
            None
        };
        let code = parts[i].split_ascii_whitespace().next_back().unwrap_or("");
        let kind = code.chars().next().unwrap_or('M');
        match kind {
            'R' | 'C' => {
                let (old, new) = (parts[i + 1], parts.get(i + 2).copied().unwrap_or(""));
                out.push(FileChange {
                    path: new.to_string(),
                    old_path: Some(old.to_string()),
                    status: if kind == 'R' {
                        Status::Renamed
                    } else {
                        Status::Added
                    },
                    added: 0,
                    removed: 0,
                    binary: false,
                    untracked: false,
                    modes,
                });
                i += 3;
            }
            _ => {
                let path = parts.get(i + 1).copied().unwrap_or("");
                let status = match kind {
                    'A' => Status::Added,
                    'D' => Status::Deleted,
                    _ => Status::Modified,
                };
                out.push(FileChange {
                    path: path.to_string(),
                    old_path: None,
                    status,
                    added: 0,
                    removed: 0,
                    binary: false,
                    untracked: false,
                    modes,
                });
                i += 2;
            }
        }
    }
    out
}

#[derive(Debug, PartialEq)]
pub struct NumStat {
    pub path: String,
    pub added: Option<u32>,
    pub removed: Option<u32>,
}

/// `--numstat -z`: `A\tR\tpath\0` or for renames `A\tR\t\0old\0new\0`.
pub fn parse_numstat(buf: &[u8]) -> Vec<NumStat> {
    let parts: Vec<&str> = buf
        .split(|b| *b == 0)
        .map(|s| std::str::from_utf8(s).unwrap_or(""))
        .collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i < parts.len() {
        let p = parts[i];
        if p.is_empty() {
            i += 1;
            continue;
        }
        let mut it = p.splitn(3, '\t');
        let a = it.next().unwrap_or("-");
        let r = it.next().unwrap_or("-");
        let path = it.next().unwrap_or("");
        let (path, step) = if path.is_empty() {
            (parts.get(i + 2).copied().unwrap_or("").to_string(), 3)
        } else {
            (path.to_string(), 1)
        };
        out.push(NumStat {
            path,
            added: a.parse().ok(),
            removed: r.parse().ok(),
        });
        i += step;
    }
    out
}

pub fn parse_worktrees(buf: &[u8]) -> Vec<Worktree> {
    let mut out = Vec::new();
    let mut cur: Option<Worktree> = None;
    for field in buf
        .split(|b| *b == 0)
        .map(|s| String::from_utf8_lossy(s).into_owned())
    {
        if field.is_empty() {
            if let Some(w) = cur.take() {
                out.push(w);
            }
            continue;
        }
        if let Some(p) = field.strip_prefix("worktree ") {
            if let Some(w) = cur.take() {
                out.push(w);
            }
            cur = Some(Worktree {
                path: PathBuf::from(p),
                branch: None,
            });
        } else if let Some(b) = field.strip_prefix("branch ")
            && let Some(w) = cur.as_mut()
        {
            w.branch = Some(b.strip_prefix("refs/heads/").unwrap_or(b).to_string());
        }
    }
    if let Some(w) = cur {
        out.push(w);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_status_with_rename() {
        let buf = b"M\0src/a.rs\0R087\0old.rs\0new.rs\0A\0b.txt\0D\0c.txt\0";
        let f = parse_name_status(buf);
        assert_eq!(f.len(), 4);
        assert_eq!(f[1].status, Status::Renamed);
        assert_eq!(f[1].old_path.as_deref(), Some("old.rs"));
        assert_eq!(f[1].path, "new.rs");
        assert_eq!(f[3].status, Status::Deleted);
    }

    #[test]
    fn numstat_with_rename_and_binary() {
        let buf = b"3\t1\tsrc/a.rs\0" as &[u8];
        let mut v = buf.to_vec();
        v.extend_from_slice(b"2\t2\t\0old.rs\0new.rs\0-\t-\timg.png\0");
        let s = parse_numstat(&v);
        assert_eq!(
            s[0],
            NumStat {
                path: "src/a.rs".into(),
                added: Some(3),
                removed: Some(1)
            }
        );
        assert_eq!(s[1].path, "new.rs");
        assert_eq!(s[2].added, None);
    }

    #[test]
    fn worktree_porcelain() {
        let buf = b"worktree /r\0HEAD abc\0branch refs/heads/main\0\0worktree /r-wt\0HEAD def\0branch refs/heads/feat\0\0";
        let w = parse_worktrees(buf);
        assert_eq!(w.len(), 2);
        assert_eq!(w[1].branch.as_deref(), Some("feat"));
    }
}
