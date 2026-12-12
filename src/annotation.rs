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
    pub annotations: Vec<Annotation>,
    /// path → sha256 of the right-side content when marked Viewed.
    #[serde(default)]
    pub viewed: BTreeMap<String, String>,
}

pub struct Store {
    path: PathBuf,
    pub data: StoreData,
}

impl Store {
    pub fn file_path(git_dir: &Path, target_key: &str) -> PathBuf {
        git_dir.join("redmark").join(format!("{target_key}.json"))
    }

    pub fn load(path: PathBuf) -> Result<Self> {
        let data = match std::fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .with_context(|| format!("corrupt annotation store {}", path.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => StoreData {
                version: 1,
                next_id: 1,
                ..Default::default()
            },
            Err(e) => return Err(e.into()),
        };
        Ok(Self { path, data })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Atomic write: temp file + rename.
    pub fn save(&self) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        let tmp = self.path.with_extension("json.tmp");
        std::fs::write(&tmp, serde_json::to_vec_pretty(&self.data)?)?;
        std::fs::rename(&tmp, &self.path)?;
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

    /// Move annotations and viewed marks kept under a renamed file's old path
    /// to its new path. Returns `true` when anything moved.
    pub fn follow_renames(&mut self, files: &[crate::model::FileChange]) -> bool {
        let mut moved = false;
        for f in files {
            let Some(old) = &f.old_path else { continue };
            if old == &f.path {
                continue;
            }
            for a in &mut self.data.annotations {
                if a.path == *old {
                    a.path = f.path.clone();
                    moved = true;
                }
            }
            if !self.data.viewed.contains_key(&f.path)
                && let Some(hash) = self.data.viewed.remove(old)
            {
                self.data.viewed.insert(f.path.clone(), hash);
                moved = true;
            }
        }
        moved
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
        let s2 = Store::load(p).unwrap();
        assert_eq!(s2.data, s.data);
        assert_eq!(s2.get(id).unwrap().state, AnnState::Draft);
    }

    #[test]
    fn outdated_detection() {
        let mut s = Store::load(PathBuf::from("/nonexistent/x.json")).unwrap();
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
        let mut s = Store::load(PathBuf::from("/nonexistent/x.json")).unwrap();
        let a = s.add("a", Anchor::File, "x".into());
        let b = s.add("b", Anchor::File, "y".into());
        s.get_mut(b).unwrap().state = AnnState::Resolved;
        s.mark_sent(&[a, b]);
        assert_eq!(s.get(a).unwrap().state, AnnState::Sent);
        assert_eq!(s.get(b).unwrap().state, AnnState::Resolved);
    }

    #[test]
    fn follow_renames_moves_annotations_and_viewed() {
        let mut s = Store::load(PathBuf::from("/nonexistent/x.json")).unwrap();
        let id = s.add("old.rs", Anchor::File, "note".into());
        s.data.viewed.insert("old.rs".into(), "hash1".into());
        let files = vec![crate::model::FileChange {
            path: "new.rs".into(),
            old_path: Some("old.rs".into()),
            status: crate::model::Status::Renamed,
            added: 0,
            removed: 0,
            binary: false,
            untracked: false,
        }];
        assert!(s.follow_renames(&files));
        assert_eq!(s.get(id).unwrap().path, "new.rs");
        assert!(!s.data.viewed.contains_key("old.rs"));
        assert_eq!(
            s.data.viewed.get("new.rs").map(String::as_str),
            Some("hash1")
        );
    }
}
