//! Core diff data model.

use std::collections::HashSet;
use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Status {
    Unchanged,
    Added,
    Modified,
    Deleted,
    Renamed,
}

impl Status {
    pub fn letter(self) -> char {
        match self {
            Status::Unchanged => ' ',
            Status::Added => 'A',
            Status::Modified => 'M',
            Status::Deleted => 'D',
            Status::Renamed => 'R',
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    /// Path on the right (new) side; for deleted files, the old path.
    pub path: String,
    /// Previous path for renames.
    pub old_path: Option<String>,
    pub status: Status,
    pub added: u32,
    pub removed: u32,
    pub binary: bool,
    pub untracked: bool,
    /// Git tree modes on the old and new sides of this patch.
    pub modes: Option<(u32, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Context,
    Add,
    Del,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old_no: Option<u32>,
    pub new_no: Option<u32>,
    pub text: String,
}

impl DiffLine {
    pub fn line_no(&self, side: Side) -> Option<u32> {
        match side {
            Side::Old => self.old_no,
            Side::New => self.new_no,
        }
    }
    pub fn is_change(&self) -> bool {
        self.kind != LineKind::Context
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FileDiff {
    /// Every line of the file (full context), in display order.
    pub lines: Vec<DiffLine>,
    pub binary: bool,
    pub too_large: bool,
    /// Raw source length, before line splitting and CRLF normalization.
    pub source_bytes: Option<usize>,
    /// Content shown in Code View, or the two-sided patch in Diff View.
    pub fingerprint: Option<String>,
}

impl FileDiff {
    /// Reconstruct one side's full text from a full-context diff.
    pub fn side_text(&self, side: Side) -> Vec<&str> {
        self.lines
            .iter()
            .filter(|l| match side {
                Side::Old => l.kind != LineKind::Add,
                Side::New => l.kind != LineKind::Del,
            })
            .map(|l| l.text.as_str())
            .collect()
    }

    pub fn has_side(&self, side: Side) -> bool {
        self.lines.iter().any(|l| l.line_no(side).is_some())
    }

    /// Text of lines `start..=end` on `side`, if all present.
    pub fn lines_on_side(&self, side: Side, start: u32, end: u32) -> Option<Vec<String>> {
        let mut out = Vec::new();
        for l in &self.lines {
            if let Some(n) = l.line_no(side)
                && n >= start
                && n <= end
            {
                out.push(l.text.clone());
            }
        }
        (out.len() as u32 == end - start + 1).then_some(out)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Segment {
    Lines(Range<usize>),
    Gap(Range<usize>),
}

/// Collapse unchanged runs farther than `context` lines from any change into gaps.
/// `expanded` holds the start index of gaps the user has expanded.
/// Runs shorter than 2 lines are never collapsed.
pub fn collapse(lines: &[DiffLine], context: usize, expanded: &HashSet<usize>) -> Vec<Segment> {
    let n = lines.len();
    if n == 0 {
        return Vec::new();
    }
    let mut keep = vec![false; n];
    for (i, l) in lines.iter().enumerate() {
        if l.is_change() {
            let lo = i.saturating_sub(context);
            let hi = (i + context + 1).min(n);
            keep[lo..hi].iter_mut().for_each(|k| *k = true);
        }
    }
    let mut segs: Vec<Segment> = Vec::new();
    let mut i = 0;
    while i < n {
        let start = i;
        let k = keep[i];
        while i < n && keep[i] == k {
            i += 1;
        }
        let range = start..i;
        let collapse_it = !k && range.len() >= 2 && !expanded.contains(&start);
        let seg = if collapse_it {
            Segment::Gap(range)
        } else {
            Segment::Lines(range)
        };
        // Merge adjacent Lines segments.
        match (segs.last_mut(), &seg) {
            (Some(Segment::Lines(prev)), Segment::Lines(r)) if prev.end == r.start => {
                prev.end = r.end
            }
            _ => segs.push(seg),
        }
    }
    segs
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ctx(n: u32) -> DiffLine {
        DiffLine {
            kind: LineKind::Context,
            old_no: Some(n),
            new_no: Some(n),
            text: format!("l{n}"),
        }
    }
    fn add(n: u32) -> DiffLine {
        DiffLine {
            kind: LineKind::Add,
            old_no: None,
            new_no: Some(n),
            text: format!("a{n}"),
        }
    }

    #[test]
    fn collapse_keeps_context_and_gaps_rest() {
        let mut lines: Vec<DiffLine> = (1..=20).map(ctx).collect();
        lines.insert(10, add(11));
        let segs = collapse(&lines, 3, &HashSet::new());
        assert_eq!(
            segs,
            vec![
                Segment::Gap(0..7),
                Segment::Lines(7..14),
                Segment::Gap(14..21)
            ]
        );
    }

    #[test]
    fn expanded_gap_becomes_lines() {
        let mut lines: Vec<DiffLine> = (1..=20).map(ctx).collect();
        lines.insert(10, add(11));
        let segs = collapse(&lines, 3, &HashSet::from([0]));
        assert_eq!(segs, vec![Segment::Lines(0..14), Segment::Gap(14..21)]);
    }

    #[test]
    fn single_line_run_not_collapsed() {
        let lines = vec![ctx(1), ctx(2), add(3), ctx(3), ctx(4), ctx(5), ctx(6)];
        let segs = collapse(&lines, 3, &HashSet::new());
        assert_eq!(segs, vec![Segment::Lines(0..7)]);
    }

    #[test]
    fn lines_on_side_requires_full_range() {
        let lines = vec![ctx(1), add(2), ctx(3)];
        let d = FileDiff {
            lines,
            ..Default::default()
        };
        assert_eq!(
            d.lines_on_side(Side::New, 1, 2),
            Some(vec!["l1".into(), "a2".into()])
        );
        assert_eq!(d.lines_on_side(Side::New, 3, 9), None);
    }
}
