//! Syntax highlighting (syntect) and word-level diff (similar).

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use ratatui::style::Color;
use similar::{ChangeTag, TextDiff};
use syntect::easy::HighlightLines;
use syntect::highlighting::{Theme, ThemeSet};
use syntect::parsing::SyntaxSet;

use crate::model::{FileDiff, LineKind, Side};
use crate::tui::rows::change_pairs;
use crate::tui::theme::{SyntaxMode, rgb_to_ansi};
use std::sync::atomic::{AtomicBool, Ordering};

pub const MAX_HIGHLIGHT_BYTES: usize = 1024 * 1024;
const MAX_WORD_DIFF_LEN: usize = 1000;
const MIN_WORD_RATIO: f32 = 0.5;

/// Foreground color runs (byte ranges) per line.
pub type LineColors = Vec<(Range<usize>, Color)>;

fn syntaxes() -> &'static SyntaxSet {
    static S: OnceLock<SyntaxSet> = OnceLock::new();
    S.get_or_init(SyntaxSet::load_defaults_newlines)
}

fn themes() -> &'static ThemeSet {
    static TS: OnceLock<ThemeSet> = OnceLock::new();
    TS.get_or_init(ThemeSet::load_defaults)
}

fn syntect_theme(mode: SyntaxMode) -> &'static Theme {
    let ts = themes();
    let name = match mode {
        SyntaxMode::Ansi => "base16-eighties.dark",
        SyntaxMode::Syntect(n) => n,
    };
    ts.themes
        .get(name)
        .or_else(|| ts.themes.get("base16-eighties.dark"))
        .or_else(|| ts.themes.values().next())
        .expect("theme")
}

/// Per diff-line colors, computed over each side's full text.
#[derive(Default)]
pub struct Highlighted {
    pub colors: HashMap<usize, LineColors>,
}

pub fn eligible(diff: &FileDiff) -> bool {
    !diff.binary
        && !diff.too_large
        && diff
            .source_bytes
            .unwrap_or_else(|| diff.lines.iter().map(|l| l.text.len() + 1).sum())
            <= MAX_HIGHLIGHT_BYTES
}

pub fn highlight(path: &str, diff: &FileDiff, mode: SyntaxMode) -> Highlighted {
    highlight_cancellable(path, diff, mode, &AtomicBool::new(false)).unwrap_or_default()
}

pub(super) fn highlight_cancellable(
    path: &str,
    diff: &FileDiff,
    mode: SyntaxMode,
    cancelled: &AtomicBool,
) -> Option<Highlighted> {
    if cancelled.load(Ordering::Relaxed) {
        return None;
    }
    let mut out = Highlighted::default();
    if !eligible(diff) {
        return Some(out);
    }
    let ss = syntaxes();
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let fname = path.rsplit('/').next().unwrap_or(path);
    let Some(syntax) = ss
        .find_syntax_by_extension(ext)
        .or_else(|| ss.find_syntax_by_extension(fname))
    else {
        return Some(out);
    };
    let st = syntect_theme(mode);
    for side in [Side::Old, Side::New] {
        let mut h = HighlightLines::new(syntax, st);
        for (i, l) in diff.lines.iter().enumerate() {
            if cancelled.load(Ordering::Relaxed) {
                return None;
            }
            if l.line_no(side).is_none() {
                continue;
            }
            let line = format!("{}\n", l.text);
            let Ok(regions) = h.highlight_line(&line, ss) else {
                break;
            };
            // Context lines are highlighted twice; keep the new-side result.
            if side == Side::Old && l.kind == LineKind::Context {
                continue;
            }
            let mut pos = 0;
            let mut runs = Vec::new();
            for (style, text) in regions {
                let end = (pos + text.len()).min(l.text.len());
                if end > pos {
                    let c = style.foreground;
                    let color = match mode {
                        SyntaxMode::Ansi => rgb_to_ansi(c.r, c.g, c.b),
                        SyntaxMode::Syntect(_) => Color::Rgb(c.r, c.g, c.b),
                    };
                    runs.push((pos..end, color));
                }
                pos += text.len();
            }
            out.colors.insert(i, runs);
        }
    }
    Some(out)
}

/// Changed byte ranges per diff line for paired modified lines.
pub fn word_diff(diff: &FileDiff) -> HashMap<usize, Vec<Range<usize>>> {
    let mut out = HashMap::new();
    for (o, n) in change_pairs(diff) {
        let (a, b) = (&diff.lines[o].text, &diff.lines[n].text);
        if a.len() > MAX_WORD_DIFF_LEN || b.len() > MAX_WORD_DIFF_LEN {
            let (ra, rb) = outside_shared_ends(a, b);
            if !ra.is_empty() {
                out.insert(o, ra);
            }
            if !rb.is_empty() {
                out.insert(n, rb);
            }
            continue;
        }
        let (ta, tb) = (tokenize(a), tokenize(b));
        let td = TextDiff::configure().diff_slices(&ta, &tb);
        if td.ratio() < MIN_WORD_RATIO {
            continue;
        }
        let (mut pa, mut pb) = (0usize, 0usize);
        let (mut ra, mut rb) = (Vec::new(), Vec::new());
        for ch in td.iter_all_changes() {
            let len = ch.value().len();
            match ch.tag() {
                ChangeTag::Equal => {
                    pa += len;
                    pb += len;
                }
                ChangeTag::Delete => {
                    push_merge(&mut ra, pa..pa + len);
                    pa += len;
                }
                ChangeTag::Insert => {
                    push_merge(&mut rb, pb..pb + len);
                    pb += len;
                }
            }
        }
        out.insert(o, merge_tiny_gaps(a, ra));
        out.insert(n, merge_tiny_gaps(b, rb));
    }
    out
}

/// Join two changed ranges separated by only a single unchanged character
/// (like `@pierre/diffs`'s `word-alt`), so `old value` → `new thing` is one span.
fn merge_tiny_gaps(s: &str, ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::with_capacity(ranges.len());
    for r in ranges {
        if let Some(prev) = out.last_mut()
            && prev.end < r.start
            && s.is_char_boundary(prev.end)
            && s.is_char_boundary(r.start)
            && s[prev.end..r.start].chars().count() == 1
        {
            prev.end = r.end;
        } else {
            out.push(r);
        }
    }
    out
}

/// Fallback for very long lines: highlight everything between the common prefix and suffix.
fn outside_shared_ends(a: &str, b: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let prefix: usize = a
        .chars()
        .zip(b.chars())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    let suffix: usize = a[prefix..]
        .chars()
        .rev()
        .zip(b[prefix..].chars().rev())
        .take_while(|(x, y)| x == y)
        .map(|(x, _)| x.len_utf8())
        .sum();
    let range = |len: usize| -> Vec<Range<usize>> {
        let end = len.saturating_sub(suffix);
        (prefix < end).then_some(prefix..end).into_iter().collect()
    };
    (range(a.len()), range(b.len()))
}

fn push_merge(v: &mut Vec<Range<usize>>, r: Range<usize>) {
    match v.last_mut() {
        Some(last) if last.end == r.start => last.end = r.end,
        _ => v.push(r),
    }
}

/// Tokens: identifier runs, whitespace runs, or single punctuation chars.
fn tokenize(s: &str) -> Vec<&str> {
    #[derive(PartialEq)]
    enum K {
        Word,
        Space,
        Punct,
    }
    let kind = |c: char| {
        if c.is_alphanumeric() || c == '_' {
            K::Word
        } else if c.is_whitespace() {
            K::Space
        } else {
            K::Punct
        }
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut prev: Option<K> = None;
    for (i, c) in s.char_indices() {
        let k = kind(c);
        if let Some(p) = &prev
            && (*p != k || k == K::Punct)
        {
            out.push(&s[start..i]);
            start = i;
        }
        prev = Some(k);
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::patch::parse_patch;

    #[test]
    fn word_ranges() {
        let d = parse_patch(b"@@ -1 +1 @@\n-let x = foo(1);\n+let x = bar(1);\n");
        let w = word_diff(&d);
        assert_eq!(&d.lines[0].text[w[&0][0].clone()], "foo");
        assert_eq!(&d.lines[1].text[w[&1][0].clone()], "bar");
    }

    #[test]
    fn merges_single_char_gaps_and_handles_long_lines() {
        let d = parse_patch(b"@@ -1 +1 @@\n-let s = \"old value\" + same_tail;\n+let s = \"new thing\" + same_tail;\n");
        let w = word_diff(&d);
        assert_eq!(w[&0].len(), 1);
        assert_eq!(&d.lines[0].text[w[&0][0].clone()], "old value");
        assert_eq!(&d.lines[1].text[w[&1][0].clone()], "new thing");

        let pad = "a".repeat(1100);
        let p = format!("@@ -1 +1 @@\n-{pad}OLD{pad}\n+{pad}NEW{pad}\n");
        let d2 = parse_patch(p.as_bytes());
        let w2 = word_diff(&d2);
        assert_eq!(&d2.lines[0].text[w2[&0][0].clone()], "OLD");
        assert_eq!(&d2.lines[1].text[w2[&1][0].clone()], "NEW");
    }

    #[test]
    fn dissimilar_lines_skip_word_diff() {
        let d = parse_patch(b"@@ -1 +1 @@\n-alpha beta gamma\n+completely different text here\n");
        assert!(word_diff(&d).is_empty());
    }

    #[test]
    fn cancelled_highlight_produces_no_result() {
        let d = parse_patch(b"@@ -1 +1 @@\n-old\n+new\n");
        assert!(
            highlight_cancellable("x.rs", &d, SyntaxMode::Ansi, &AtomicBool::new(true)).is_none()
        );
    }

    #[test]
    fn highlights_rust() {
        let d = parse_patch(b"@@ -1 +1 @@\n-fn a() {}\n+fn b() {}\n");
        let h = highlight("x.rs", &d, SyntaxMode::Ansi);
        assert!(!h.colors[&1].is_empty());
        let h2 = highlight("x.rs", &d, SyntaxMode::Syntect("InspiredGitHub"));
        assert!(!h2.colors[&1].is_empty());
    }
}
