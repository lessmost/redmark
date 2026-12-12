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

pub const MAX_HIGHLIGHT_BYTES: usize = 1024 * 1024;
const MAX_WORD_DIFF_LEN: usize = 500;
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

pub fn highlight(path: &str, diff: &FileDiff, mode: SyntaxMode) -> Highlighted {
    let mut out = Highlighted::default();
    let size: usize = diff.lines.iter().map(|l| l.text.len() + 1).sum();
    if size > MAX_HIGHLIGHT_BYTES || diff.binary || diff.too_large {
        return out;
    }
    let ss = syntaxes();
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    let fname = path.rsplit('/').next().unwrap_or(path);
    let Some(syntax) = ss
        .find_syntax_by_extension(ext)
        .or_else(|| ss.find_syntax_by_extension(fname))
    else {
        return out;
    };
    let st = syntect_theme(mode);
    for side in [Side::Old, Side::New] {
        let mut h = HighlightLines::new(syntax, st);
        for (i, l) in diff.lines.iter().enumerate() {
            let on_side = match side {
                Side::Old => l.kind != LineKind::Add,
                Side::New => l.kind != LineKind::Del,
            };
            if !on_side {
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
    out
}

/// Changed byte ranges per diff line for paired modified lines.
pub fn word_diff(diff: &FileDiff) -> HashMap<usize, Vec<Range<usize>>> {
    let mut out = HashMap::new();
    for (o, n) in change_pairs(diff) {
        let (a, b) = (&diff.lines[o].text, &diff.lines[n].text);
        if a.len() > MAX_WORD_DIFF_LEN || b.len() > MAX_WORD_DIFF_LEN {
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
        out.insert(o, ra);
        out.insert(n, rb);
    }
    out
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
    fn dissimilar_lines_skip_word_diff() {
        let d = parse_patch(b"@@ -1 +1 @@\n-alpha beta gamma\n+completely different text here\n");
        assert!(word_diff(&d).is_empty());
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
