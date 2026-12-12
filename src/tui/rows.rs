//! Virtual rows for the File Diff view.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

use crate::annotation::{Anchor, Annotation};
use crate::model::{FileDiff, LineKind, Segment, Side, collapse};

pub const CONTEXT: usize = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    Inline,
    Split,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// Inline: one diff line.
    Line(usize),
    /// Split: paired old/new line indices.
    Pair(Option<usize>, Option<usize>),
    /// Collapsed unchanged lines.
    Gap(Range<usize>),
    /// Annotation body; `line` 0 is the header.
    Body { ann: u64, line: usize },
}

pub struct RowOptions<'a> {
    pub layout: Layout,
    pub full_file: bool,
    pub expanded: &'a HashSet<usize>,
    pub fold_bodies: bool,
}

/// Number of rendered rows for an annotation body.
pub fn body_height(a: &Annotation, folded: bool) -> usize {
    if folded {
        1
    } else {
        1 + a.body.lines().count().max(1)
    }
}

pub fn build_rows(diff: &FileDiff, anns: &[&Annotation], opts: &RowOptions) -> Vec<Row> {
    let mut rows = Vec::new();
    let push_body = |rows: &mut Vec<Row>, a: &Annotation| {
        for line in 0..body_height(a, opts.fold_bodies) {
            rows.push(Row::Body { ann: a.id, line });
        }
    };
    for a in anns.iter().filter(|a| a.anchor == Anchor::File) {
        push_body(&mut rows, a);
    }
    // Line annotations keyed by (side, end line).
    let mut by_end: HashMap<(Side, u32), Vec<&Annotation>> = HashMap::new();
    for a in anns {
        if let Anchor::Line { side, end, .. } = &a.anchor {
            by_end.entry((*side, *end)).or_default().push(a);
        }
    }
    let mut emitted: HashSet<u64> = HashSet::new();
    let mut bodies_after = |rows: &mut Vec<Row>, idxs: &[usize]| {
        for &i in idxs {
            let l = &diff.lines[i];
            for side in [Side::Old, Side::New] {
                if let Some(n) = l.line_no(side)
                    && let Some(list) = by_end.get(&(side, n))
                {
                    for a in list {
                        if emitted.insert(a.id) {
                            push_body(rows, a);
                        }
                    }
                }
            }
        }
    };

    let segs = if opts.full_file {
        if diff.lines.is_empty() {
            vec![]
        } else {
            vec![Segment::Lines(0..diff.lines.len())]
        }
    } else {
        collapse(&diff.lines, CONTEXT, opts.expanded)
    };
    for seg in segs {
        match seg {
            Segment::Gap(r) => rows.push(Row::Gap(r)),
            Segment::Lines(r) => match opts.layout {
                Layout::Inline => {
                    for i in r {
                        rows.push(Row::Line(i));
                        bodies_after(&mut rows, &[i]);
                    }
                }
                Layout::Split => {
                    for (o, n) in pair_lines(diff, r) {
                        rows.push(Row::Pair(o, n));
                        let idxs: Vec<usize> = o.into_iter().chain(n).collect();
                        bodies_after(&mut rows, &idxs);
                    }
                }
            },
        }
    }
    // Annotations whose anchors no longer exist in the diff: show at the end.
    for a in anns {
        if matches!(a.anchor, Anchor::Line { .. }) && !emitted.contains(&a.id) {
            push_body(&mut rows, a);
        }
    }
    rows
}

/// Pair lines for side-by-side: context lines pair with themselves; within a
/// change block of unequal size, shift the shorter side to align similar lines.
pub fn pair_lines(diff: &FileDiff, r: Range<usize>) -> Vec<(Option<usize>, Option<usize>)> {
    let mut out = Vec::new();
    let mut i = r.start;
    while i < r.end {
        if diff.lines[i].kind == LineKind::Context {
            out.push((Some(i), Some(i)));
            i += 1;
            continue;
        }
        let mut dels = Vec::new();
        let mut adds = Vec::new();
        while i < r.end && diff.lines[i].kind != LineKind::Context {
            match diff.lines[i].kind {
                LineKind::Del => dels.push(i),
                _ => adds.push(i),
            }
            i += 1;
        }
        let old_texts: Vec<&str> = dels
            .iter()
            .map(|&idx| diff.lines[idx].text.as_str())
            .collect();
        let new_texts: Vec<&str> = adds
            .iter()
            .map(|&idx| diff.lines[idx].text.as_str())
            .collect();
        let shift = best_shift(&old_texts, &new_texts);
        if adds.len() >= dels.len() {
            for &a in &adds[..shift] {
                out.push((None, Some(a)));
            }
            for k in 0..dels.len() {
                out.push((Some(dels[k]), Some(adds[shift + k])));
            }
            for &a in &adds[shift + dels.len()..] {
                out.push((None, Some(a)));
            }
        } else {
            for &d in &dels[..shift] {
                out.push((Some(d), None));
            }
            for k in 0..adds.len() {
                out.push((Some(dels[shift + k]), Some(adds[k])));
            }
            for &d in &dels[shift + adds.len()..] {
                out.push((Some(d), None));
            }
        }
    }
    out
}

/// Optimal shift of the shorter side along the longer side of a change block.
fn best_shift(old: &[&str], new: &[&str]) -> usize {
    const MAX_COMPARISONS: usize = 4096;
    const MIN_IMPROVEMENT_PER_PAIR: f32 = 0.25;

    let pairs = old.len().min(new.len());
    let surplus = old.len().abs_diff(new.len());
    if pairs == 0 || surplus == 0 || pairs.saturating_mul(surplus + 1) > MAX_COMPARISONS {
        return 0;
    }
    let strip = |s: &str| -> String { s.chars().filter(|c| !c.is_whitespace()).collect() };
    let old_s: Vec<String> = old.iter().map(|s| strip(s)).collect();
    let new_s: Vec<String> = new.iter().map(|s| strip(s)).collect();
    let new_longer = new_s.len() > old_s.len();

    let score = |offset: usize| -> f32 {
        (0..pairs)
            .map(|k| {
                let (a, b) = if new_longer {
                    (&old_s[k], &new_s[k + offset])
                } else {
                    (&old_s[k + offset], &new_s[k])
                };
                if a.is_empty() && b.is_empty() {
                    1.0
                } else {
                    similar::TextDiff::from_chars(a.as_str(), b.as_str()).ratio()
                }
            })
            .sum()
    };

    let base = score(0);
    let mut best = base + (pairs as f32) * MIN_IMPROVEMENT_PER_PAIR;
    let mut best_offset = 0;
    for shift in 1..=surplus {
        let s = score(shift);
        if s > best {
            best = s;
            best_offset = shift;
        }
    }
    best_offset
}

/// Pairs (del idx, add idx) over the whole file, used for word-level diff.
pub fn change_pairs(diff: &FileDiff) -> Vec<(usize, usize)> {
    pair_lines(diff, 0..diff.lines.len())
        .into_iter()
        .filter_map(|(o, n)| match (o, n) {
            (Some(o), Some(n)) if o != n => Some((o, n)),
            _ => None,
        })
        .collect()
}

/// A stable cursor location that survives row rebuilds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Anchorage {
    Line(Side, u32),
    Ann(u64),
    Top,
}

pub fn row_location(diff: &FileDiff, row: &Row, pref: Side) -> Anchorage {
    let loc = |i: usize, pref: Side| {
        let l = &diff.lines[i];
        match (l.line_no(pref), l.line_no(other(pref))) {
            (Some(n), _) => Anchorage::Line(pref, n),
            (None, Some(n)) => Anchorage::Line(other(pref), n),
            _ => Anchorage::Top,
        }
    };
    match row {
        Row::Line(i) => loc(*i, pref),
        Row::Pair(o, n) => match (pref, o, n) {
            (Side::Old, Some(i), _) | (Side::New, _, Some(i)) => loc(*i, pref),
            (_, Some(i), _) | (_, _, Some(i)) => loc(*i, pref),
            _ => Anchorage::Top,
        },
        Row::Gap(r) => loc(r.start, pref),
        Row::Body { ann, .. } => Anchorage::Ann(*ann),
    }
}

pub fn find_location(diff: &FileDiff, rows: &[Row], at: &Anchorage) -> usize {
    let line_matches = |i: usize, side: Side, n: u32| diff.lines[i].line_no(side) == Some(n);
    for (ri, row) in rows.iter().enumerate() {
        let hit = match (at, row) {
            (Anchorage::Ann(id), Row::Body { ann, line: 0 }) => ann == id,
            (Anchorage::Line(s, n), Row::Line(i)) => line_matches(*i, *s, *n),
            (Anchorage::Line(s, n), Row::Pair(o, nn)) => {
                o.is_some_and(|i| line_matches(i, *s, *n))
                    || nn.is_some_and(|i| line_matches(i, *s, *n))
            }
            (Anchorage::Line(s, n), Row::Gap(r)) => r.clone().any(|i| line_matches(i, *s, *n)),
            _ => false,
        };
        if hit {
            return ri;
        }
    }
    // Fall back to the nearest following line on that side.
    if let Anchorage::Line(s, n) = at {
        for (ri, row) in rows.iter().enumerate() {
            let idx = match row {
                Row::Line(i) | Row::Pair(Some(i), _) | Row::Pair(None, Some(i)) => Some(*i),
                Row::Gap(r) => Some(r.start),
                _ => None,
            };
            if let Some(i) = idx
                && diff.lines[i].line_no(*s).is_some_and(|m| m >= *n)
            {
                return ri;
            }
        }
    }
    0
}

pub fn other(s: Side) -> Side {
    match s {
        Side::Old => Side::New,
        Side::New => Side::Old,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::AnnState;
    use crate::patch::parse_patch;

    fn sample() -> FileDiff {
        let mut p = String::from("@@ -1,12 +1,12 @@\n");
        for i in 1..=5 {
            p.push_str(&format!(" c{i}\n"));
        }
        p.push_str("-old1\n-old2\n+new1\n");
        for i in 6..=12 {
            p.push_str(&format!(" c{i}\n"));
        }
        parse_patch(p.as_bytes())
    }

    #[test]
    fn split_pairs_dels_with_adds() {
        let d = sample();
        let pairs = pair_lines(&d, 0..d.lines.len());
        assert_eq!(pairs[5], (Some(5), Some(7)));
        assert_eq!(pairs[6], (Some(6), None));
        assert_eq!(change_pairs(&d), vec![(5, 7)]);
    }

    #[test]
    fn split_shifts_to_align_similar_line() {
        let p = "@@ -1,1 +1,3 @@\n-    return compute_value(alpha, beta);\n+    // newly added comment\n+    let guard = check();\n+    return compute_value(alpha, gamma);\n";
        let d = parse_patch(p.as_bytes());
        let pairs = pair_lines(&d, 0..d.lines.len());
        assert_eq!(
            pairs,
            vec![(None, Some(1)), (None, Some(2)), (Some(0), Some(3))]
        );
        assert_eq!(change_pairs(&d), vec![(0, 3)]);
    }

    #[test]
    fn hunks_mode_has_gaps_and_cursor_survives_mode_switch() {
        let d = sample();
        let ex = HashSet::new();
        let inline = build_rows(
            &d,
            &[],
            &RowOptions {
                layout: Layout::Inline,
                full_file: false,
                expanded: &ex,
                fold_bodies: false,
            },
        );
        assert!(matches!(inline[0], Row::Gap(_)));
        let full = build_rows(
            &d,
            &[],
            &RowOptions {
                layout: Layout::Split,
                full_file: true,
                expanded: &ex,
                fold_bodies: false,
            },
        );
        assert!(!full.iter().any(|r| matches!(r, Row::Gap(_))));
        // Cursor on "new1" (new line 6) in inline → same line in split/full.
        let ri = inline.iter().position(|r| *r == Row::Line(7)).unwrap();
        let at = row_location(&d, &inline[ri], Side::New);
        assert_eq!(at, Anchorage::Line(Side::New, 6));
        let fi = find_location(&d, &full, &at);
        assert_eq!(full[fi], Row::Pair(Some(5), Some(7)));
    }

    #[test]
    fn bodies_follow_anchor_end() {
        let d = sample();
        let a = Annotation {
            id: 9,
            path: "f".into(),
            anchor: Anchor::Line {
                side: Side::Old,
                start: 6,
                end: 7,
                snapshot: vec!["old1".into(), "old2".into()],
            },
            body: "two\nlines".into(),
            state: AnnState::Draft,
            created_at: 0,
            sent_at: None,
        };
        let ex = HashSet::new();
        let rows = build_rows(
            &d,
            &[&a],
            &RowOptions {
                layout: Layout::Inline,
                full_file: true,
                expanded: &ex,
                fold_bodies: false,
            },
        );
        let p = rows.iter().position(|r| *r == Row::Line(6)).unwrap();
        assert_eq!(rows[p + 1], Row::Body { ann: 9, line: 0 });
        assert_eq!(rows[p + 3], Row::Body { ann: 9, line: 2 });
        assert_eq!(rows[p + 4], Row::Line(7));
    }
}
