//! Rendering.

use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout as RLayout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph};

use crate::annotation::{Anchor, AnnState};
use crate::feedback;
use crate::model::{DiffLine, LineKind, Side};
use crate::tui::app::{App, ListRow, Overlay, Screen};
use crate::tui::highlight::LineColors;
use crate::tui::rows::{Layout, Row};

const ADD_BG: Color = Color::Rgb(0x1d, 0x36, 0x27);
const ADD_WORD_BG: Color = Color::Rgb(0x2c, 0x63, 0x40);
const DEL_BG: Color = Color::Rgb(0x3f, 0x1e, 0x22);
const DEL_WORD_BG: Color = Color::Rgb(0x7f, 0x2d, 0x36);
const CURSOR_BG: Color = Color::Rgb(0x3b, 0x3f, 0x51);
const SELECT_BG: Color = Color::Rgb(0x2d, 0x3f, 0x6b);
const GUTTER: Color = Color::Rgb(0x6c, 0x70, 0x86);
const ACCENT: Color = Color::Rgb(0xe0, 0x5d, 0x5d);
const DIM: Color = Color::Rgb(0x80, 0x80, 0x80);
const BODY_BG: Color = Color::Rgb(0x26, 0x28, 0x33);

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let chunks = RLayout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(1),
            Constraint::Min(1),
            Constraint::Length(1),
        ])
        .split(area);
    app.viewport = (chunks[1].height, area.width);
    draw_header(f, app, chunks[0]);
    match app.screen {
        Screen::FileList => draw_file_list(f, app, chunks[1], true),
        Screen::FileDiff => {
            if app.sidebar_on() && area.width >= 80 {
                let w = (area.width / 5).clamp(24, 48);
                let cols = RLayout::default()
                    .direction(Direction::Horizontal)
                    .constraints([Constraint::Length(w), Constraint::Min(10)])
                    .split(chunks[1]);
                draw_file_list(f, app, cols[0], false);
                draw_diff(f, app, cols[1]);
            } else {
                draw_diff(f, app, chunks[1]);
            }
        }
        Screen::AnnotationList => draw_ann_list(f, app, chunks[1]),
    }
    draw_status(f, app, chunks[2]);
    draw_overlay(f, app, area);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let mut spans = vec![
        Span::styled(
            " redmark ",
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            app.session.label.clone(),
            Style::default().add_modifier(Modifier::BOLD),
        ),
    ];
    if app.screen == Screen::FileDiff
        && let Some(v) = &app.view
    {
        let file = &app.session.files[v.file_idx];
        spans.push(Span::styled("  │  ", Style::default().fg(GUTTER)));
        if let Some(old) = &file.old_path {
            spans.push(Span::styled(format!("{old} → "), Style::default().fg(DIM)));
        }
        spans.push(Span::raw(file.path.clone()));
        spans.push(Span::styled(
            format!("  +{}", file.added),
            Style::default().fg(Color::Green),
        ));
        spans.push(Span::styled(
            format!(" -{}", file.removed),
            Style::default().fg(Color::Red),
        ));
        if app.is_viewed(&file.path) {
            spans.push(Span::styled(
                "  ✓ viewed",
                Style::default().fg(Color::Green),
            ));
        }
    }
    if app.screen == Screen::AnnotationList {
        spans.push(Span::styled(
            "  │  Annotations",
            Style::default().fg(GUTTER),
        ));
    }
    f.render_widget(Paragraph::new(Line::from(spans)), area);
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let total = app.session.files.len();
    let hidden = app.hidden_count();
    let mut left = vec![Span::styled(
        format!(
            " {} files{} ",
            total - hidden,
            if hidden > 0 {
                format!(" ({hidden} hidden)")
            } else {
                String::new()
            }
        ),
        Style::default().fg(Color::Black).bg(GUTTER),
    )];
    let drafts = app.draft_ids().len();
    if drafts > 0 {
        left.push(Span::styled(
            format!(" {drafts} draft "),
            Style::default().fg(Color::Black).bg(Color::Yellow),
        ));
    }
    if app.screen == Screen::FileDiff {
        let mode = format!(
            " {} · {}{}{}{} ",
            match app.effective_layout() {
                Layout::Inline => "inline",
                Layout::Split => "split",
            },
            if app.full_file { "full" } else { "hunks" },
            if app.ignore_ws { " · -w" } else { "" },
            if app.hscroll > 0 {
                format!(" · →{}", app.hscroll)
            } else {
                String::new()
            },
            if app.effective_layout() == Layout::Split {
                if app.side == Side::Old {
                    " · ◀old"
                } else {
                    " · new▶"
                }
            } else {
                ""
            }
        );
        left.push(Span::styled(mode, Style::default().fg(GUTTER)));
        if app.view.as_ref().is_some_and(|v| v.selection.is_some()) {
            left.push(Span::styled(
                " VISUAL ",
                Style::default().fg(Color::Black).bg(Color::Cyan),
            ));
        }
    }
    if let Some(b) = &app.agent_block {
        let name = if b.process.is_empty() {
            &b.label
        } else {
            &b.process
        };
        left.push(Span::styled(
            format!(" → {name} "),
            Style::default().fg(Color::Cyan),
        ));
    }
    if app.changes_pending {
        left.push(Span::styled(
            " ● changes detected — R to reload ",
            Style::default().fg(Color::Yellow),
        ));
    }
    if let Some(m) = app.current_message() {
        left.push(Span::raw(" "));
        left.push(Span::styled(
            m.to_string(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        ));
    }
    let help = Span::styled(" ? help ", Style::default().fg(GUTTER));
    let used: usize = left.iter().map(|s| s.width()).sum();
    let pad = (area.width as usize).saturating_sub(used + help.width());
    left.push(Span::raw(" ".repeat(pad)));
    left.push(help);
    f.render_widget(Paragraph::new(Line::from(left)), area);
}

fn draw_file_list(f: &mut Frame, app: &mut App, area: Rect, full: bool) {
    let rows = app.list_rows();
    let block = if full {
        Block::default()
    } else {
        Block::default()
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(GUTTER))
    };
    let inner = block.inner(area);
    f.render_widget(block, area);
    if rows.is_empty() {
        let msg = if app.session.files.is_empty() {
            format!("No changes in {}", app.session.label)
        } else {
            "All files are hidden by the filter (f to change)".into()
        };
        f.render_widget(Paragraph::new(msg).style(Style::default().fg(DIM)), inner);
        return;
    }
    let height = inner.height as usize;
    let current_file = app.view.as_ref().map(|v| v.file_idx);
    let cursor = if full || current_file.is_none() {
        app.list_cursor
    } else {
        rows.iter()
            .position(|r| matches!(r, ListRow::File(i, _) if Some(*i) == current_file))
            .unwrap_or(0)
    };
    crate::tui::app::ensure_visible(&mut app.list_scroll, cursor, height);
    let scroll = app.list_scroll.min(rows.len().saturating_sub(1));
    let mut lines = Vec::new();
    for (ri, row) in rows.iter().enumerate().skip(scroll).take(height) {
        let selected = ri == cursor;
        let line = match row {
            ListRow::Dir(name, depth) => Line::from(Span::styled(
                format!("{}{}/", "  ".repeat(*depth), name),
                Style::default().fg(Color::Blue),
            )),
            ListRow::File(i, depth) => {
                let fc = &app.session.files[*i];
                let viewed = app.is_viewed(&fc.path);
                let status_color = match fc.status.letter() {
                    'A' => Color::Green,
                    'D' => Color::Red,
                    'R' => Color::Magenta,
                    _ => Color::Yellow,
                };
                let name = if app.tree {
                    fc.path.rsplit('/').next().unwrap_or(&fc.path).to_string()
                } else {
                    fc.path.clone()
                };
                let mut spans = vec![
                    Span::raw("  ".repeat(*depth)),
                    Span::styled(
                        if viewed { "✓ " } else { "  " },
                        Style::default().fg(Color::Green),
                    ),
                    Span::styled(
                        format!("{} ", fc.status.letter()),
                        Style::default().fg(status_color),
                    ),
                    Span::styled(
                        name,
                        if viewed {
                            Style::default().fg(DIM)
                        } else {
                            Style::default()
                        },
                    ),
                ];
                if full {
                    if let Some(old) = &fc.old_path {
                        spans.push(Span::styled(format!(" ← {old}"), Style::default().fg(DIM)));
                    }
                    if fc.binary {
                        spans.push(Span::styled("  binary", Style::default().fg(DIM)));
                    } else {
                        spans.push(Span::styled(
                            format!("  +{}", fc.added),
                            Style::default().fg(Color::Green),
                        ));
                        spans.push(Span::styled(
                            format!(" -{}", fc.removed),
                            Style::default().fg(Color::Red),
                        ));
                    }
                    if let Some(c) = app.file_cats.get(*i).and_then(|c| c.as_deref()) {
                        spans.push(Span::styled(format!("  [{c}]"), Style::default().fg(DIM)));
                    }
                }
                let n = app.annotation_count(&fc.path);
                if n > 0 {
                    spans.push(Span::styled(
                        format!("  ●{n}"),
                        Style::default().fg(Color::Yellow),
                    ));
                }
                if app.changed_since_load.contains(&fc.path) {
                    spans.push(Span::styled(" •", Style::default().fg(Color::Cyan)));
                }
                Line::from(spans)
            }
        };
        let line = if selected {
            line.style(Style::default().bg(CURSOR_BG))
        } else {
            line
        };
        lines.push(line);
    }
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_diff(f: &mut Frame, app: &mut App, area: Rect) {
    let height = area.height as usize;
    let layout = app.effective_layout();
    let side_pref = app.side;
    let hs = app.hscroll;
    let Some(v) = app.view.as_mut() else { return };
    if v.diff.binary || v.diff.too_large {
        let fc = &app.session.files[v.file_idx];
        let msg = if v.diff.binary {
            format!("Binary file changed ({})", fc.path)
        } else {
            "File too large to display".into()
        };
        f.render_widget(Paragraph::new(msg).style(Style::default().fg(DIM)), area);
        return;
    }
    if v.rows.is_empty() {
        let msg = if v.diff.lines.is_empty() {
            "No content changes (rename or mode change only)"
        } else {
            ""
        };
        f.render_widget(Paragraph::new(msg).style(Style::default().fg(DIM)), area);
        return;
    }
    crate::tui::app::ensure_visible(&mut v.scroll, v.cursor, height);
    // Don't leave blank space below the last row.
    v.scroll = v.scroll.min(v.rows.len().saturating_sub(height));
    let max_no = v
        .diff
        .lines
        .iter()
        .filter_map(|l| l.old_no.max(l.new_no))
        .max()
        .unwrap_or(1);
    let numw = max_no.to_string().len().max(3);
    let sel = v.selection.map(|s| (s.min(v.cursor), s.max(v.cursor)));
    let split = layout == Layout::Split && v.diff.has_side(Side::Old) && v.diff.has_side(Side::New);
    let path = app.session.files[v.file_idx].path.clone();
    let marks = live_marks(&app.store, &app.outdated, &path);
    let mut lines: Vec<Line> = Vec::with_capacity(height);
    for ri in v.scroll..(v.scroll + height).min(v.rows.len()) {
        let row = &v.rows[ri];
        let is_cursor = ri == v.cursor;
        let in_sel = sel.is_some_and(|(a, b)| ri >= a && ri <= b);
        let mark_bg = if is_cursor {
            Some(CURSOR_BG)
        } else if in_sel {
            Some(SELECT_BG)
        } else {
            None
        };
        let line = match row {
            Row::Gap(r) => Line::from(vec![Span::styled(
                format!(
                    "{:>w$}  ⋯ {} unchanged lines (Enter to expand)",
                    "",
                    r.len(),
                    w = numw * 2 + 1
                ),
                Style::default()
                    .fg(GUTTER)
                    .bg(mark_bg.unwrap_or(Color::Reset)),
            )]),
            Row::Body { ann, line } => body_line(
                app_store_get(&app.store, *ann),
                *line,
                app.fold_bodies,
                &app.outdated,
                mark_bg,
                area.width,
                numw,
            ),
            Row::Line(i) => {
                let l = &v.diff.lines[*i];
                let mut spans = gutter_inline(l, numw, mark_bg);
                spans.push(ann_marker(&marks, l));
                spans.extend(skip_cols(
                    code_spans(l, v.hl.colors.get(i), v.words.get(i)),
                    hs,
                ));
                Line::from(spans)
            }
            Row::Pair(o, n) => {
                if split {
                    let half = (area.width as usize).saturating_sub(1) / 2;
                    let mut spans = split_half(
                        &v.diff.lines,
                        *o,
                        Side::Old,
                        numw,
                        half,
                        mark_bg.filter(|_| side_pref == Side::Old || in_sel),
                        &v.hl.colors,
                        &v.words,
                        hs,
                        &marks,
                    );
                    spans.push(Span::styled("│", Style::default().fg(GUTTER)));
                    spans.extend(split_half(
                        &v.diff.lines,
                        *n,
                        Side::New,
                        numw,
                        half,
                        mark_bg.filter(|_| side_pref == Side::New || in_sel),
                        &v.hl.colors,
                        &v.words,
                        hs,
                        &marks,
                    ));
                    Line::from(spans)
                } else {
                    // One side empty: single column.
                    let i = o.or(*n).expect("pair has a side");
                    let l = &v.diff.lines[i];
                    let mut spans = gutter_inline(l, numw, mark_bg);
                    spans.push(ann_marker(&marks, l));
                    spans.extend(skip_cols(
                        code_spans(l, v.hl.colors.get(&i), v.words.get(&i)),
                        hs,
                    ));
                    Line::from(spans)
                }
            }
        };
        lines.push(line);
    }
    f.render_widget(Paragraph::new(lines), area);
}

fn app_store_get(
    store: &crate::annotation::Store,
    id: u64,
) -> Option<&crate::annotation::Annotation> {
    store.get(id)
}

fn gutter_inline(l: &DiffLine, numw: usize, mark_bg: Option<Color>) -> Vec<Span<'static>> {
    let n = |x: Option<u32>| x.map(|v| v.to_string()).unwrap_or_default();
    let sign = match l.kind {
        LineKind::Add => "+",
        LineKind::Del => "-",
        LineKind::Context => " ",
    };
    let style = Style::default()
        .fg(GUTTER)
        .bg(mark_bg.unwrap_or(Color::Reset));
    vec![Span::styled(
        format!("{:>numw$} {:>numw$} {sign}", n(l.old_no), n(l.new_no)),
        style,
    )]
}

/// Lines covered by live (unresolved, not outdated) annotations.
fn live_marks(
    store: &crate::annotation::Store,
    outdated: &std::collections::HashSet<u64>,
    path: &str,
) -> std::collections::HashSet<(Side, u32)> {
    let mut set = std::collections::HashSet::new();
    for a in store.for_file(path) {
        if a.state == AnnState::Resolved || outdated.contains(&a.id) {
            continue;
        }
        if let Anchor::Line {
            side, start, end, ..
        } = &a.anchor
        {
            for n in *start..=*end {
                set.insert((*side, n));
            }
        }
    }
    set
}

fn ann_marker(marks: &std::collections::HashSet<(Side, u32)>, l: &DiffLine) -> Span<'static> {
    let hit = [Side::Old, Side::New]
        .iter()
        .any(|s| l.line_no(*s).is_some_and(|n| marks.contains(&(*s, n))));
    if hit {
        Span::styled("●", Style::default().fg(Color::Yellow))
    } else {
        Span::raw(" ")
    }
}

fn code_spans(
    l: &DiffLine,
    colors: Option<&LineColors>,
    words: Option<&Vec<std::ops::Range<usize>>>,
) -> Vec<Span<'static>> {
    let (bg, word_bg) = match l.kind {
        LineKind::Add => (Some(ADD_BG), ADD_WORD_BG),
        LineKind::Del => (Some(DEL_BG), DEL_WORD_BG),
        LineKind::Context => (None, Color::Reset),
    };
    let text = &l.text;
    // Collect boundaries from color runs and word ranges.
    let mut cuts = vec![0, text.len()];
    if let Some(c) = colors {
        for (r, _) in c {
            cuts.push(r.start);
            cuts.push(r.end);
        }
    }
    if let Some(w) = words {
        for r in w {
            cuts.push(r.start.min(text.len()));
            cuts.push(r.end.min(text.len()));
        }
    }
    cuts.retain(|&c| text.is_char_boundary(c));
    cuts.sort_unstable();
    cuts.dedup();
    let mut spans = Vec::new();
    for w in cuts.windows(2) {
        let (a, b) = (w[0], w[1]);
        if a >= b {
            continue;
        }
        let fg = colors.and_then(|c| {
            c.iter()
                .find(|(r, _)| r.start <= a && a < r.end)
                .map(|(_, c)| *c)
        });
        let in_word = words.is_some_and(|ws| ws.iter().any(|r| r.start <= a && a < r.end));
        let mut style = Style::default();
        if let Some(fg) = fg {
            style = style.fg(fg);
        }
        if let Some(bg) = bg {
            style = style.bg(if in_word { word_bg } else { bg });
        }
        spans.push(Span::styled(text[a..b].replace('\t', "    "), style));
    }
    if let Some(bg) = bg {
        // Extend the background to the line end.
        spans.push(Span::styled(" ".repeat(300), Style::default().bg(bg)));
    }
    spans
}

#[allow(clippy::too_many_arguments)]
fn split_half(
    lines: &[DiffLine],
    idx: Option<usize>,
    side: Side,
    numw: usize,
    width: usize,
    mark_bg: Option<Color>,
    colors: &std::collections::HashMap<usize, LineColors>,
    words: &std::collections::HashMap<usize, Vec<std::ops::Range<usize>>>,
    hs: usize,
    marks: &std::collections::HashSet<(Side, u32)>,
) -> Vec<Span<'static>> {
    let gutter_style = Style::default()
        .fg(GUTTER)
        .bg(mark_bg.unwrap_or(Color::Reset));
    let Some(i) = idx else {
        return vec![
            Span::styled(format!("{:>numw$}  ", ""), gutter_style),
            Span::styled(
                " ".repeat(width.saturating_sub(numw + 2)),
                Style::default().fg(GUTTER),
            ),
        ];
    };
    let l = &lines[i];
    let no = l.line_no(side).map(|n| n.to_string()).unwrap_or_default();
    let mut spans = vec![
        Span::styled(format!("{no:>numw$} "), gutter_style),
        ann_marker(marks, l),
    ];
    let body_w = width.saturating_sub(numw + 2);
    let code = skip_cols(code_spans(l, colors.get(&i), words.get(&i)), hs);
    spans.extend(clip(code, body_w));
    spans
}

/// Drop the first `n` display columns (horizontal scroll).
fn skip_cols(spans: Vec<Span<'static>>, n: usize) -> Vec<Span<'static>> {
    use unicode_width::UnicodeWidthChar;
    if n == 0 {
        return spans;
    }
    let mut skipped = 0;
    let mut out = Vec::new();
    for s in spans {
        if skipped >= n {
            out.push(s);
            continue;
        }
        let mut rest = String::new();
        for ch in s.content.chars() {
            if skipped < n {
                skipped += ch.width().unwrap_or(0);
            } else {
                rest.push(ch);
            }
        }
        if !rest.is_empty() {
            out.push(Span::styled(rest, s.style));
        }
    }
    out
}

/// Clip spans to exactly `width` display columns (pad with spaces).
fn clip(spans: Vec<Span<'static>>, width: usize) -> Vec<Span<'static>> {
    use unicode_width::UnicodeWidthChar;
    let mut out = Vec::new();
    let mut used = 0;
    for s in spans {
        if used >= width {
            break;
        }
        let mut buf = String::new();
        for ch in s.content.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > width {
                break;
            }
            buf.push(ch);
            used += w;
        }
        out.push(Span::styled(buf, s.style));
    }
    if used < width {
        out.push(Span::raw(" ".repeat(width - used)));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn body_line(
    a: Option<&crate::annotation::Annotation>,
    line: usize,
    folded: bool,
    outdated: &std::collections::HashSet<u64>,
    mark_bg: Option<Color>,
    width: u16,
    numw: usize,
) -> Line<'static> {
    let Some(a) = a else { return Line::raw("") };
    let pad = " ".repeat(numw * 2 + 2);
    let resolved = a.state == AnnState::Resolved;
    let is_out = outdated.contains(&a.id);
    let base = Style::default().bg(mark_bg.unwrap_or(BODY_BG));
    let text_style = if resolved || is_out {
        base.fg(DIM)
    } else {
        base.fg(Color::White)
    };
    let mut spans = vec![Span::styled(pad, base)];
    if line == 0 {
        let (state, color) = match a.state {
            AnnState::Draft => ("draft", Color::Yellow),
            AnnState::Sent => ("sent", Color::Cyan),
            AnnState::Resolved => ("resolved ✓", Color::Green),
        };
        spans.push(Span::styled(
            format!("● #{} ", a.id),
            base.fg(Color::Yellow).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(state.to_string(), base.fg(color)));
        if is_out {
            spans.push(Span::styled(" · outdated", base.fg(Color::Magenta)));
        }
        spans.push(Span::styled(
            format!("  {}", feedback::location(a)),
            base.fg(DIM),
        ));
        if folded {
            let first = a.body.lines().next().unwrap_or("");
            spans.push(Span::styled(
                format!("  {first}"),
                text_style.add_modifier(Modifier::ITALIC),
            ));
        }
    } else {
        let text = a.body.lines().nth(line - 1).unwrap_or("");
        spans.push(Span::styled(format!("  {text}"), text_style));
    }
    let used: usize = spans.iter().map(|s| s.width()).sum();
    spans.push(Span::styled(
        " ".repeat((width as usize).saturating_sub(used)),
        base,
    ));
    Line::from(spans)
}

fn draw_ann_list(f: &mut Frame, app: &mut App, area: Rect) {
    let anns = app.ordered_annotations();
    if anns.is_empty() {
        f.render_widget(
            Paragraph::new(
                "No annotations yet. In a file diff press a (line), V…a (range) or A (file).",
            )
            .style(Style::default().fg(DIM)),
            area,
        );
        return;
    }
    let cursor = app.ann_cursor.min(anns.len() - 1);
    let mut lines = Vec::new();
    let mut last_path = "";
    let mut cursor_line = 0;
    for (i, a) in anns.iter().enumerate() {
        if a.path != last_path {
            lines.push(Line::from(Span::styled(
                a.path.clone(),
                Style::default()
                    .fg(Color::Blue)
                    .add_modifier(Modifier::BOLD),
            )));
            last_path = &a.path;
        }
        if i == cursor {
            cursor_line = lines.len();
        }
        let sel = app.ann_selected.contains(&a.id);
        let (state, color) = match a.state {
            AnnState::Draft => ("draft   ", Color::Yellow),
            AnnState::Sent => ("sent    ", Color::Cyan),
            AnnState::Resolved => ("resolved", Color::Green),
        };
        let loc = match &a.anchor {
            Anchor::File => "(file)".to_string(),
            Anchor::Line {
                side: Side::Old,
                start,
                end,
                ..
            } if start == end => format!("-{start}"),
            Anchor::Line {
                side: Side::Old,
                start,
                end,
                ..
            } => format!("-{start}-{end}"),
            Anchor::Line { start, end, .. } if start == end => format!("{start}"),
            Anchor::Line { start, end, .. } => format!("{start}-{end}"),
        };
        let dim = a.state == AnnState::Resolved || app.outdated.contains(&a.id);
        let spans = vec![
            Span::raw(if sel { "  [x] " } else { "  [ ] " }),
            Span::styled(format!("#{:<4}", a.id), Style::default().fg(Color::Yellow)),
            Span::styled(state, Style::default().fg(color)),
            Span::styled(format!(" {loc:>9}  "), Style::default().fg(GUTTER)),
            Span::styled(
                if app.outdated.contains(&a.id) {
                    "outdated  "
                } else {
                    ""
                },
                Style::default().fg(Color::Magenta),
            ),
            Span::styled(
                a.body.lines().next().unwrap_or("").to_string(),
                if dim {
                    Style::default().fg(DIM)
                } else {
                    Style::default()
                },
            ),
        ];
        let mut line = Line::from(spans);
        if i == cursor {
            line = line.style(Style::default().bg(CURSOR_BG));
        }
        lines.push(line);
    }
    let height = area.height as usize;
    crate::tui::app::ensure_visible(&mut app.ann_scroll, cursor_line, height);
    let visible: Vec<Line> = lines
        .into_iter()
        .skip(app.ann_scroll)
        .take(height)
        .collect();
    f.render_widget(Paragraph::new(visible), area);
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width.saturating_sub(2));
    let h = h.min(area.height.saturating_sub(2));
    Rect {
        x: area.x + (area.width - w) / 2,
        y: area.y + (area.height - h) / 2,
        width: w,
        height: h,
    }
}

fn draw_overlay(f: &mut Frame, app: &mut App, area: Rect) {
    let rex = app.rex_available();
    let filter_lines: Option<Vec<Line>> = match &app.overlay {
        Some(Overlay::Filter { cursor }) => {
            let mut v = Vec::new();
            let names: Vec<String> = app.categorizer.names().map(String::from).collect();
            for (i, n) in names.iter().enumerate() {
                let hidden = app.filter.hidden.contains(n);
                let l = Line::from(format!(" [{}] hide {n}", if hidden { "x" } else { " " }));
                v.push(if i == *cursor {
                    l.style(Style::default().bg(CURSOR_BG))
                } else {
                    l
                });
            }
            let l = Line::from(format!(
                " [{}] hide viewed files",
                if app.filter.hide_viewed { "x" } else { " " }
            ));
            v.push(if *cursor == names.len() {
                l.style(Style::default().bg(CURSOR_BG))
            } else {
                l
            });
            v.push(Line::from(""));
            v.push(Line::styled(
                " space toggle · esc close",
                Style::default().fg(DIM),
            ));
            Some(v)
        }
        _ => None,
    };
    match app.overlay.as_mut() {
        None => {}
        Some(Overlay::Help) => {
            let r = centered(area, 76, HELP.len() as u16 + 3);
            f.render_widget(Clear, r);
            let mut text: Vec<Line> = HELP.iter().map(|l| Line::from(*l)).collect();
            if rex {
                text.extend(HELP_REX.iter().map(|l| Line::from(*l)));
            } else {
                text.push(Line::styled(
                    "  (Rex not detected — send keys disabled)",
                    Style::default().fg(DIM),
                ));
            }
            f.render_widget(
                Paragraph::new(text).block(Block::bordered().title(" help — any key to close ")),
                r,
            );
        }
        Some(Overlay::ConfirmDelete(id)) => {
            let r = centered(area, 40, 3);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(format!(" Delete annotation #{id}? (y/n)")).block(Block::bordered()),
                r,
            );
        }
        Some(Overlay::Filter { .. }) => {
            let lines = filter_lines.unwrap_or_default();
            let r = centered(area, 40, lines.len() as u16 + 2);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(lines).block(Block::bordered().title(" file filter ")),
                r,
            );
        }
        Some(Overlay::Picker { items, cursor, .. }) => {
            let r = centered(area, 90, items.len() as u16 + 4);
            f.render_widget(Clear, r);
            let mut lines = vec![Line::styled(
                " Send to which Rex block?",
                Style::default().fg(DIM),
            )];
            for (i, c) in items.iter().enumerate() {
                let tag = if c.is_agent { "agent" } else { "     " };
                let l = Line::from(format!(
                    " {tag}  {:<12} {:<14} {}",
                    c.label, c.process, c.cwd
                ));
                lines.push(if i == *cursor {
                    l.style(Style::default().bg(CURSOR_BG))
                } else {
                    l
                });
            }
            f.render_widget(
                Paragraph::new(lines).block(Block::bordered().title(" agent block ")),
                r,
            );
        }
        Some(Overlay::Editor {
            area: ta,
            confirm_discard,
            target,
        }) => {
            let h = (area.height / 3).clamp(6, 16);
            let r = Rect {
                x: area.x,
                y: area.y + area.height - h - 1,
                width: area.width,
                height: h,
            };
            f.render_widget(Clear, r);
            let title = match target {
                crate::tui::app::EditTarget::New { path, anchor } => {
                    let a = crate::annotation::Annotation {
                        id: 0,
                        path: path.clone(),
                        anchor: anchor.clone(),
                        body: String::new(),
                        state: AnnState::Draft,
                        created_at: 0,
                        sent_at: None,
                    };
                    format!(" new annotation · {} ", feedback::location(&a))
                }
                crate::tui::app::EditTarget::Existing(id) => format!(" edit annotation #{id} "),
            };
            let hint = if *confirm_discard {
                " discard changes? y/n "
            } else {
                " ctrl-s save · esc cancel · ctrl-e $EDITOR "
            };
            ta.set_block(
                Block::bordered()
                    .title(title)
                    .title_bottom(hint)
                    .border_style(Style::default().fg(if *confirm_discard {
                        Color::Red
                    } else {
                        ACCENT
                    })),
            );
            f.render_widget(&**ta, r);
        }
    }
}

const HELP: &[&str] = &[
    "  File list                      File diff",
    "  j/k      move                  j/k ^d/^u g/G  move",
    "  Enter    open file             ]/[   next / prev file",
    "  T        tree / flat           }/{   next / prev change",
    "  v        toggle viewed         s     inline ↔ side-by-side",
    "  A        file annotation       F     hunks ↔ full file",
    "  q        quit                  Enter expand gap",
    "                                 h/l   anchor side (old/new)",
    "  Anywhere                       b     sidebar",
    "  f        filter panel          V     range selection",
    "  t        toggle test files     a / A line / file annotation",
    "  w        ignore whitespace     e d r edit / delete / resolve",
    "  n/N      next / prev annot.    z     fold annotation bodies",
    "  C        annotation list       v     toggle viewed",
    "  R        reload                Esc/q back",
    "  m        switch target         H/L 0 scroll long lines left/right/reset",
    "  y / Y    copy current / all Draft   ?  help   ^c quit",
    "  Annotation list (C): space select · Enter jump · y/p use selection",
];

const HELP_REX: &[&str] =
    &["  p / P    send current / all Draft to agent (paste) · ^p send + submit"];
