//! Annotations, their persistence, and staleness (see ADR 0002).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::model::{FileDiff, Side};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Anchor {
    Global,
    File,
    Line {
        side: Side,
        start: u32,
        end: u32,
        snapshot: Vec<String>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnnState {
    Draft,
    Sent,
    Resolved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    pub id: u64,
    pub path: String,
    pub anchor: Anchor,
    pub body: String,
    pub state: AnnState,
    pub created_at: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sent_at: Option<u64>,
}

impl Annotation {
    /// Display / sort key: (line on its side, side). File annotations sort first.
    pub fn sort_key(&self) -> (u32, u8) {
        match &self.anchor {
            Anchor::Global | Anchor::File => (0, 0),
            Anchor::Line { side, start, .. } => (*start, if *side == Side::Old { 1 } else { 2 }),
        }
    }

    /// Outdated when the current content at the anchor no longer matches the snapshot.
    /// `diff` is `None` when the file is no longer part of the review.
    pub fn is_outdated(&self, diff: Option<&FileDiff>) -> bool {
        match &self.anchor {
            Anchor::Global => false,
            Anchor::File => diff.is_none(),
            Anchor::Line {
                side,
                start,
                end,
                snapshot,
            } => match diff {
                None => true,
                Some(d) if d.binary || d.too_large => false,
                Some(d) => d.lines_on_side(*side, *start, *end).as_ref() != Some(snapshot),
            },
        }
    }
}

pub fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreData {
    pub version: u32,
    pub next_id: u64,
    /// Baseline for the next source transition, independent of the diff base.
    #[serde(default)]
    pub source_commit: Option<String>,
    /// Tracked moves already applied before the next commit, by original path.
    #[serde(default)]
    pub worktree_renames: BTreeMap<String, String>,
    pub annotations: Vec<Annotation>,
    /// path → sha256 of the right-side content when marked Viewed.
    #[serde(default)]
    pub viewed: BTreeMap<String, String>,
    #[serde(default)]
    pub code_viewed: BTreeMap<String, String>,
}

pub struct Store {
    path: PathBuf,
    writer: Option<std::fs::File>,
    pub data: StoreData,
}

impl Store {
    pub fn file_path(git_dir: &Path, identity: &str) -> PathBuf {
        // Full ref names can contain slashes, Unicode and case-sensitive components.
        let key = content_hash(identity.as_bytes());
        git_dir
            .join("redmark/v2/sessions")
            .join(format!("{key}.json"))
    }

    /// Lock a stable sibling before reading. Atomic replacement changes the JSON inode.
    pub fn load(path: PathBuf) -> Result<Self> {
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let lock = std::fs::File::options()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        match lock.try_lock() {
            Ok(()) => (),
            Err(std::fs::TryLockError::WouldBlock) => anyhow::bail!(
                "review session already open in another Redmark instance. Use Tab there to switch views or close it first."
            ),
            Err(std::fs::TryLockError::Error(e)) => return Err(e.into()),
        }
        let mut store = Self::snapshot(path)?;
        store.writer = Some(lock);
        Ok(store)
    }

    /// Exports see the last complete save and never create directories or lock files.
    pub fn snapshot(path: PathBuf) -> Result<Self> {
        let data = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("corrupt annotation store {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoreData {
                version: 2,
                next_id: 1,
                ..Default::default()
            },
            Err(e) => return Err(e.into()),
        };
        Ok(Self {
            path,
            data,
            writer: None,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomic write: temp file + rename.
    pub fn save(&self) -> Result<()> {
        anyhow::ensure!(self.writer.is_some(), "read-only review snapshot");
        let dir = self.path.parent().context("missing store directory")?;
        let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
        serde_json::to_writer_pretty(&mut tmp, &self.data)?;
        tmp.persist(&self.path)?;
        Ok(())
    }

    pub fn add(&mut self, path: &str, anchor: Anchor, body: String) -> u64 {
        let id = self.data.next_id.max(1);
        self.data.next_id = id + 1;
        self.data.annotations.push(Annotation {
            id,
            path: path.to_string(),
            anchor,
            body,
            state: AnnState::Draft,
            created_at: now(),
            sent_at: None,
        });
        id
    }

    pub fn get(&self, id: u64) -> Option<&Annotation> {
        self.data.annotations.iter().find(|a| a.id == id)
    }

    pub fn get_mut(&mut self, id: u64) -> Option<&mut Annotation> {
        self.data.annotations.iter_mut().find(|a| a.id == id)
    }

    pub fn remove(&mut self, id: u64) {
        self.data.annotations.retain(|a| a.id != id);
    }

    pub fn for_file<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a Annotation> + 'a {
        self.data.annotations.iter().filter(move |a| a.path == path)
    }

    pub fn mark_sent(&mut self, ids: &[u64]) {
        let t = now();
        for a in self
            .data
            .annotations
            .iter_mut()
            .filter(|a| ids.contains(&a.id))
        {
            if a.state == AnnState::Draft {
                a.state = AnnState::Sent;
            }
            a.sent_at = Some(t);
        }
    }

    /// Apply a source transition simultaneously: a → b and b → c are separate files.
    pub fn follow_renames(&mut self, moves: &BTreeMap<String, String>) {
        if moves.is_empty() {
            return;
        }
        for a in &mut self.data.annotations {
            if let Some(path) = moves.get(&a.path) {
                a.path.clone_from(path);
            }
        }
        for marks in [&mut self.data.viewed, &mut self.data.code_viewed] {
            let moved: Vec<_> = moves
                .iter()
                .filter_map(|(old, new)| marks.remove(old).map(|hash| (new, hash)))
                .collect();
            for (new, hash) in moved {
                marks.entry(new.clone()).or_insert(hash);
            }
        }
    }
}

pub fn content_hash(bytes: &[u8]) -> String {
    let d = Sha256::digest(bytes);
    d.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{DiffLine, LineKind};

    fn diff(texts: &[&str]) -> FileDiff {
        FileDiff {
            lines: texts
                .iter()
                .enumerate()
                .map(|(i, t)| DiffLine {
                    kind: LineKind::Add,
                    old_no: None,
                    new_no: Some(i as u32 + 1),
                    text: t.to_string(),
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn store_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let p = Store::file_path(dir.path(), "working");
        let mut s = Store::load(p.clone()).unwrap();
        let id = s.add(
            "a.rs",
            Anchor::Line {
                side: Side::New,
                start: 1,
                end: 2,
                snapshot: vec!["x".into(), "y".into()],
            },
            "fix".into(),
        );
        s.data.viewed.insert("a.rs".into(), "h".into());
        s.save().unwrap();
        assert!(Store::load(p.clone()).is_err());
        let s2 = Store::snapshot(p).unwrap();
        assert!(s2.save().is_err());
        assert_eq!(s2.data, s.data);
        assert_eq!(s2.get(id).unwrap().state, AnnState::Draft);
    }

    #[test]
    fn outdated_detection() {
        let mut s = Store::snapshot(PathBuf::from("/nonexistent/x.json")).unwrap();
        let id = s.add(
            "a.rs",
            Anchor::Line {
                side: Side::New,
                start: 2,
                end: 2,
                snapshot: vec!["b".into()],
            },
            "c".into(),
        );
        let a = s.get(id).unwrap();
        assert!(!a.is_outdated(Some(&diff(&["a", "b"]))));
        assert!(a.is_outdated(Some(&diff(&["a", "B"]))));
        assert!(a.is_outdated(Some(&diff(&["a"]))));
        assert!(a.is_outdated(None));
    }

    #[test]
    fn mark_sent_keeps_resolved() {
        let mut s = Store::snapshot(PathBuf::from("/nonexistent/x.json")).unwrap();
        let a = s.add("a", Anchor::File, "x".into());
        let b = s.add("b", Anchor::File, "y".into());
        s.get_mut(b).unwrap().state = AnnState::Resolved;
        s.mark_sent(&[a, b]);
        assert_eq!(s.get(a).unwrap().state, AnnState::Sent);
        assert_eq!(s.get(b).unwrap().state, AnnState::Resolved);
    }

    #[test]
    fn follow_renames_moves_annotations_and_viewed() {
        let mut s = Store::snapshot(PathBuf::from("/nonexistent/x.json")).unwrap();
        let id = s.add("old.rs", Anchor::File, "note".into());
        s.data.viewed.insert("old.rs".into(), "hash1".into());
        s.follow_renames(&BTreeMap::from([("old.rs".into(), "new.rs".into())]));
        assert_eq!(s.get(id).unwrap().path, "new.rs");
        assert!(!s.data.viewed.contains_key("old.rs"));
        assert_eq!(
            s.data.viewed.get("new.rs").map(String::as_str),
            Some("hash1")
        );
    }
}
