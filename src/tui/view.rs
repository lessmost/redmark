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
use crate::tui::theme::{self, Theme};

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowMark {
    None,
    Cursor,
    Selected,
}

impl RowMark {
    fn style(self, t: &Theme, base: Style) -> Style {
        match self {
            RowMark::None => base,
            RowMark::Cursor => t.cursor_style(base),
            RowMark::Selected => base.bg(t.select_bg),
        }
    }

    fn diff_style(self, t: &Theme, kind: LineKind, base: Style) -> Style {
        match self {
            RowMark::None => base,
            RowMark::Cursor => t.diff_cursor_style(kind, base),
            RowMark::Selected => base.bg(t.select_bg),
        }
    }
}

pub fn draw(f: &mut Frame, app: &mut App) {
    let area = f.area();
    let t = &app.theme;
    if t.bg != Color::Reset || t.fg != Color::Reset {
        f.render_widget(Block::default().style(t.base_style()), area);
    }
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
        Screen::FileList | Screen::FileDiff
            if app.code.active && app.sidebar_on() && area.width >= 80 =>
        {
            let cols = RLayout::horizontal([
                Constraint::Length((area.width / 4).clamp(26, 48)),
                Constraint::Min(1),
            ])
            .split(chunks[1]);
            draw_file_list(f, app, cols[0], false);
            draw_diff(f, app, cols[1]);
        }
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
    super::search::draw(app, f, area);
    draw_overlay(f, app, area);
}

fn draw_header(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let mut spans = vec![
        Span::styled(
            " redmark ",
            Style::default()
                .fg(t.accent_fg)
                .bg(t.accent)
                .add_modifier(Modifier::BOLD),
        ),
        Span::raw(" "),
        Span::styled(
            if app.code.active {
                let name = app
                    .session
                    .identity
                    .strip_prefix("refs/heads/")
                    .or_else(|| app.session.identity.strip_prefix("refs/remotes/"))
                    .unwrap_or(&app.session.identity);
                let version = match &app.session.resolved.right {
                    crate::target::Right::Worktree => "working tree",
                    crate::target::Right::Rev(sha) => &sha[..sha.len().min(8)],
                };
                format!("Code · {name} · {version}")
            } else {
                app.session.label.clone()
            },
            Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
        ),
    ];
    if app.code.active && app.screen != Screen::AnnotationList {
        if let Some(v) = &app.view {
            spans.push(Span::styled(
                format!("  │  {}", app.files()[v.file_idx].path),
                Style::default().fg(t.info),
            ));
        }
        if !app.session.scopes.is_empty() {
            spans.push(Span::styled(
                format!("  [{}]", app.session.scopes.join(", ")),
                Style::default().fg(t.dim),
            ));
        }
    } else if app.screen == Screen::FileDiff
        && let Some(v) = &app.view
    {
        let file = &app.session.files[v.file_idx];
        spans.push(Span::styled("  │  ", Style::default().fg(t.gutter)));
        if let Some(old) = &file.old_path {
            spans.push(Span::styled(
                format!("{old} → "),
                Style::default().fg(t.dim),
            ));
        }
        spans.push(Span::styled(file.path.clone(), Style::default().fg(t.fg)));
        spans.push(Span::styled(
            format!("  +{}", file.added),
            Style::default().fg(t.added),
        ));
        spans.push(Span::styled(
            format!(" -{}", file.removed),
            Style::default().fg(t.deleted),
        ));
        if app.is_viewed(&file.path) {
            spans.push(Span::styled("  ✓ viewed", Style::default().fg(t.added)));
        }
    }
    if app.screen == Screen::AnnotationList {
        spans.push(Span::styled(
            if app.session.scopes.is_empty() {
                "  │  Annotations"
            } else if app.scoped_annotations {
                "  │  In scope · o all"
            } else {
                "  │  All annotations · o scope"
            },
            Style::default().fg(t.gutter),
        ));
    }
    f.render_widget(
        Paragraph::new(Line::from(spans)).style(t.base_style()),
        area,
    );
}

fn draw_status(f: &mut Frame, app: &App, area: Rect) {
    let t = &app.theme;
    let total = app.files().len();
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
        Style::default().fg(t.status_fg).bg(t.status_bg),
    )];
    let drafts = app
        .store
        .data
        .annotations
        .iter()
        .filter(|a| a.state == AnnState::Draft)
        .count();
    if drafts > 0 {
        left.push(Span::styled(
            format!(" {drafts} draft "),
            Style::default().fg(t.badge_draft_fg).bg(t.badge_draft_bg),
        ));
    }
    if app.code.active && app.screen != Screen::AnnotationList {
        let focus = if app.screen == Screen::FileList {
            "Tree · Enter read"
        } else {
            "Source · Esc tree"
        };
        left.push(Span::styled(
            format!(" {focus} · Tab diff · ^P open "),
            Style::default().fg(t.gutter),
        ));
        if let Some(v) = &app.view {
            let line = v.rows.get(v.cursor).and_then(|r| match r {
                Row::Line(i) => v.diff.lines[*i].new_no,
                _ => None,
            });
            if let Some(n) = line {
                left.push(Span::raw(format!(" {n}/{} ", v.diff.lines.len())));
            }
            if v.selection.is_some() {
                left.push(Span::styled(
                    " VISUAL ",
                    Style::default().bg(t.info).fg(t.accent_fg),
                ));
            }
        }
    } else if app.screen == Screen::FileDiff {
        let mode = format!(
            " {} · {}{}{}{}{} ",
            match app.effective_layout() {
                Layout::Inline => "inline",
                Layout::Split => "split",
            },
            if app.full_file { "full" } else { "hunks" },
            if app.ignore_ws { " · -w" } else { "" },
            if app.wrap { " · wrap" } else { "" },
            if !app.wrap && app.hscroll > 0 {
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
        left.push(Span::styled(mode, Style::default().fg(t.gutter)));
        if app.view.as_ref().is_some_and(|v| v.selection.is_some()) {
            left.push(Span::styled(
                " VISUAL ",
                Style::default().fg(t.accent_fg).bg(t.info),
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
            Style::default().fg(t.info),
        ));
    }
    if app.changes_pending {
        left.push(Span::styled(
            " ● changes detected — R to reload ",
            Style::default().fg(t.warn),
        ));
    }
    if let Some(m) = app.current_message() {
        left.push(Span::raw(" "));
        left.push(Span::styled(
            m.to_string(),
            Style::default().fg(t.fg).add_modifier(Modifier::BOLD),
        ));
    }
    let help = Span::styled(" ? help ", Style::default().fg(t.gutter));
    let used: usize = left.iter().map(|s| s.width()).sum();
    let pad = (area.width as usize).saturating_sub(used + help.width());
    left.push(Span::raw(" ".repeat(pad)));
    left.push(help);
    f.render_widget(Paragraph::new(Line::from(left)).style(t.base_style()), area);
}

fn draw_file_list(f: &mut Frame, app: &mut App, area: Rect, full: bool) {
    let t = &app.theme;
    let rows = app.list_rows();
    let block = if full {
        Block::default().style(t.base_style())
    } else {
        Block::default()
            .borders(Borders::RIGHT)
            .border_style(Style::default().fg(t.gutter))
            .style(t.base_style())
    };
    let inner = block.inner(area);
    f.render_widget(block, area);
    if rows.is_empty() {
        let msg = if app.code.active {
            "No files in this view · f filters".to_owned()
        } else if app.session.files.is_empty() {
            format!("No changes in {} · Tab to browse code", app.session.label)
        } else {
            "All files are hidden by the filter (f to change)".into()
        };
        f.render_widget(Paragraph::new(msg).style(t.base_style().fg(t.dim)), inner);
        return;
    }
    let height = inner.height as usize;
    let current_file = app.view.as_ref().map(|v| v.file_idx);
    let cursor = if full || app.code.active || current_file.is_none() {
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
                if app.code.active {
                    let glyph = if app.code.collapsed.contains(name) {
                        "▸"
                    } else {
                        "▾"
                    };
                    format!(
                        "{}{} {}/",
                        "  ".repeat(*depth),
                        glyph,
                        name.rsplit('/').next().unwrap_or(name)
                    )
                } else {
                    format!("{}{}/", "  ".repeat(*depth), name)
                },
                Style::default().fg(t.dir),
            )),
            ListRow::File(i, depth) => {
                let fc = &app.files()[*i];
                let viewed = app.is_viewed(&fc.path);
                let status_color = match fc.status.letter() {
                    'A' => t.added,
                    'D' => t.deleted,
                    'R' => t.renamed,
                    _ => t.modified,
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
                        Style::default().fg(t.added),
                    ),
                    Span::styled(
                        format!("{} ", fc.status.letter()),
                        Style::default().fg(status_color),
                    ),
                    Span::styled(
                        name,
                        if viewed {
                            Style::default().fg(t.dim)
                        } else {
                            Style::default().fg(t.fg)
                        },
                    ),
                ];
                if full && !app.code.active {
                    if let Some(old) = &fc.old_path {
                        spans.push(Span::styled(
                            format!(" ← {old}"),
                            Style::default().fg(t.dim),
                        ));
                    }
                    if fc.binary {
                        spans.push(Span::styled("  binary", Style::default().fg(t.dim)));
                    } else {
                        spans.push(Span::styled(
                            format!("  +{}", fc.added),
                            Style::default().fg(t.added),
                        ));
                        spans.push(Span::styled(
                            format!(" -{}", fc.removed),
                            Style::default().fg(t.deleted),
                        ));
                    }
                    if let Some(c) = app.file_cats.get(*i).and_then(|c| c.as_deref()) {
                        spans.push(Span::styled(format!("  [{c}]"), Style::default().fg(t.dim)));
                    }
                }
                let n = app.annotation_count(&fc.path);
                if n > 0 {
                    spans.push(Span::styled(format!("  ●{n}"), Style::default().fg(t.warn)));
                }
                if app.changed_since_load.contains(&fc.path) {
                    spans.push(Span::styled(" •", Style::default().fg(t.info)));
                }
                Line::from(spans)
            }
        };
        let line = if selected {
            line.style(t.cursor_style(Style::default()))
        } else {
            line
        };
        lines.push(line);
    }
    f.render_widget(Paragraph::new(lines).style(t.base_style()), inner);
}

fn draw_diff(f: &mut Frame, app: &mut App, mut area: Rect) {
    let t = &app.theme;
    let layout = app.effective_layout();
    let side_pref = app.side;
    let hs = app.hscroll;
    let wrap = app.wrap;
    let Some(idx) = app.view.as_ref().map(|v| v.file_idx) else {
        return;
    };
    let path = app.files()[idx].path.clone();
    let Some(v) = app.view.as_mut() else { return };
    // Keep the notice outside the selectable rows. With only one row of space,
    // give an existing annotation's cursor priority over the notice.
    if (v.diff.binary || v.diff.too_large) && (v.rows.is_empty() || area.height > 1) {
        let msg = if app.code.active {
            let kind = if v.diff.binary {
                "Binary file"
            } else {
                "File too large to display"
            };
            let size = app
                .code
                .size
                .map(|n| format!(" · {n} bytes"))
                .unwrap_or_default();
            format!("{kind} · {path}{size}")
        } else if v.diff.binary {
            format!("Binary file changed ({path})")
        } else {
            "File too large to display".into()
        };
        let [notice, body] =
            RLayout::vertical([Constraint::Length(1), Constraint::Min(0)]).areas(area);
        f.render_widget(Paragraph::new(msg).style(t.base_style().fg(t.dim)), notice);
        if v.rows.is_empty() {
            return;
        }
        area = body;
        if app.screen == Screen::FileDiff {
            app.viewport.0 = area.height;
        }
    }
    if v.rows.is_empty() {
        let msg = if app.code.active {
            "Empty file"
        } else if v.diff.lines.is_empty() {
            "No content changes (rename or mode change only)"
        } else {
            ""
        };
        f.render_widget(Paragraph::new(msg).style(t.base_style().fg(t.dim)), area);
        return;
    }
    let height = area.height as usize;
    crate::tui::app::ensure_visible(&mut v.scroll, v.cursor, height);
    // Don't leave blank space below the last row.
    v.scroll = v.scroll.min(v.rows.len().saturating_sub(height));
    let max_no = if app.code.active {
        v.diff.lines.len() as u32
    } else {
        v.diff
            .lines
            .iter()
            .filter_map(|l| l.old_no.max(l.new_no))
            .max()
            .unwrap_or(1)
    };
    let numw = max_no.to_string().len().max(3);
    let sel = v.selection.map(|s| (s.min(v.cursor), s.max(v.cursor)));
    let split = layout == Layout::Split && v.diff.has_side(Side::Old) && v.diff.has_side(Side::New);

    let marks = live_marks(&app.store, &app.outdated, &path);
    let mut lines: Vec<Line> = Vec::with_capacity(height);
    for ri in v.scroll..(v.scroll + height).min(v.rows.len()) {
        if lines.len() >= height {
            break;
        }
        let row = &v.rows[ri];
        let is_cursor = ri == v.cursor;
        let in_sel = sel.is_some_and(|(a, b)| ri >= a && ri <= b);
        let mark = if is_cursor {
            RowMark::Cursor
        } else if in_sel {
            RowMark::Selected
        } else {
            RowMark::None
        };
        match row {
            Row::Gap(r) => lines.push(Line::from(vec![Span::styled(
                format!(
                    "{:>w$}  ⋯ {} unchanged lines (Enter to expand)",
                    "",
                    r.len(),
                    w = numw * 2 + 1
                ),
                mark.style(t, Style::default().fg(t.gutter)),
            )])),
            Row::Body { ann, line } => lines.push(body_line(
                t,
                app_store_get(&app.store, *ann),
                *line,
                app.fold_bodies,
                &app.outdated,
                mark,
                area.width,
                numw,
            )),
            Row::Line(i) => {
                let l = &v.diff.lines[*i];
                push_inline_row(
                    &mut lines,
                    t,
                    l,
                    numw,
                    mark,
                    &marks,
                    app.code.active.then_some(
                        app.code
                            .files
                            .get(idx)
                            .is_some_and(|f| f.status == crate::model::Status::Added)
                            || l.new_no.is_some_and(|n| app.code.markers.contains(&n)),
                    ),
                    v.hl.colors.get(i),
                    v.words.get(i),
                    hs,
                    wrap,
                    area.width as usize,
                );
            }
            Row::Pair(o, n) => {
                if split {
                    let half = (area.width as usize).saturating_sub(1) / 2;
                    let left_mark = if side_pref == Side::Old || in_sel {
                        mark
                    } else {
                        RowMark::None
                    };
                    let right_mark = if side_pref == Side::New || in_sel {
                        mark
                    } else {
                        RowMark::None
                    };
                    if wrap {
                        let left = split_half_wrapped(
                            t,
                            &v.diff.lines,
                            *o,
                            Side::Old,
                            numw,
                            half,
                            left_mark,
                            &v.hl.colors,
                            &v.words,
                            &marks,
                        );
                        let right = split_half_wrapped(
                            t,
                            &v.diff.lines,
                            *n,
                            Side::New,
                            numw,
                            half,
                            right_mark,
                            &v.hl.colors,
                            &v.words,
                            &marks,
                        );
                        let blank_half = || vec![Span::raw(" ".repeat(half))];
                        for k in 0..left.len().max(right.len()) {
                            let mut spans = left.get(k).cloned().unwrap_or_else(blank_half);
                            spans.push(Span::styled("│", Style::default().fg(t.gutter)));
                            spans.extend(right.get(k).cloned().unwrap_or_else(blank_half));
                            lines.push(Line::from(spans));
                        }
                    } else {
                        let mut spans = split_half(
                            t,
                            &v.diff.lines,
                            *o,
                            Side::Old,
                            numw,
                            half,
                            left_mark,
                            &v.hl.colors,
                            &v.words,
                            hs,
                            &marks,
                        );
                        spans.push(Span::styled("│", Style::default().fg(t.gutter)));
                        spans.extend(split_half(
                            t,
                            &v.diff.lines,
                            *n,
                            Side::New,
                            numw,
                            half,
                            right_mark,
                            &v.hl.colors,
                            &v.words,
                            hs,
                            &marks,
                        ));
                        lines.push(Line::from(spans));
                    }
                } else {
                    // One side empty: single column.
                    let i = o.or(*n).expect("pair has a side");
                    let l = &v.diff.lines[i];
                    push_inline_row(
                        &mut lines,
                        t,
                        l,
                        numw,
                        mark,
                        &marks,
                        None,
                        v.hl.colors.get(&i),
                        v.words.get(&i),
                        hs,
                        wrap,
                        area.width as usize,
                    );
                }
            }
        }
    }
    lines.truncate(height);
    f.render_widget(Paragraph::new(lines).style(t.base_style()), area);
}

fn app_store_get(
    store: &crate::annotation::Store,
    id: u64,
) -> Option<&crate::annotation::Annotation> {
    store.get(id)
}

fn gutter_inline(t: &Theme, l: &DiffLine, numw: usize, mark: RowMark) -> Vec<Span<'static>> {
    let n = |x: Option<u32>| x.map(|v| v.to_string()).unwrap_or_default();
    let (sign, sign_fg) = match l.kind {
        LineKind::Add => ("+", t.add_sign),
        LineKind::Del => ("-", t.del_sign),
        LineKind::Context => (" ", t.gutter),
    };
    let num_style = mark.diff_style(t, l.kind, Style::default().fg(t.gutter));
    let sign_style = mark.diff_style(t, l.kind, Style::default().fg(sign_fg));
    vec![
        Span::styled(
            format!("{:>numw$} {:>numw$} ", n(l.old_no), n(l.new_no)),
            num_style,
        ),
        Span::styled(sign, sign_style),
    ]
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

fn ann_marker(
    t: &Theme,
    marks: &std::collections::HashSet<(Side, u32)>,
    l: &DiffLine,
) -> Span<'static> {
    let hit = [Side::Old, Side::New]
        .iter()
        .any(|s| l.line_no(*s).is_some_and(|n| marks.contains(&(*s, n))));
    if hit {
        Span::styled("●", Style::default().fg(t.warn))
    } else {
        Span::raw(" ")
    }
}

fn code_spans(
    t: &Theme,
    l: &DiffLine,
    colors: Option<&LineColors>,
    words: Option<&Vec<std::ops::Range<usize>>>,
) -> Vec<Span<'static>> {
    code_spans_inner(t, l, colors, words, true)
}

fn code_spans_inner(
    t: &Theme,
    l: &DiffLine,
    colors: Option<&LineColors>,
    words: Option<&Vec<std::ops::Range<usize>>>,
    extend_bg: bool,
) -> Vec<Span<'static>> {
    let (bg, word_style) = match l.kind {
        LineKind::Add => (t.add_bg, Some(t.add_word_style())),
        LineKind::Del => (t.del_bg, Some(t.del_word_style())),
        LineKind::Context => (None, None),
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
        let mut style = Style::default().fg(fg.unwrap_or(t.fg));
        if in_word && let Some(ws) = word_style {
            style = style.patch(ws);
        } else if let Some(bg) = bg {
            style = style.bg(bg);
        }
        spans.push(Span::styled(text[a..b].replace('\t', "    "), style));
    }
    if extend_bg && let Some(bg) = bg {
        // Extend the background to the line end.
        spans.push(Span::styled(" ".repeat(300), Style::default().bg(bg)));
    }
    spans
}

#[allow(clippy::too_many_arguments)]
fn split_half(
    t: &Theme,
    lines: &[DiffLine],
    idx: Option<usize>,
    side: Side,
    numw: usize,
    width: usize,
    mark: RowMark,
    colors: &std::collections::HashMap<usize, LineColors>,
    words: &std::collections::HashMap<usize, Vec<std::ops::Range<usize>>>,
    hs: usize,
    marks: &std::collections::HashSet<(Side, u32)>,
) -> Vec<Span<'static>> {
    let Some(i) = idx else {
        let gutter_style = mark.style(t, Style::default().fg(t.gutter));
        return vec![
            Span::styled(format!("{:>numw$}  ", ""), gutter_style),
            Span::styled(
                " ".repeat(width.saturating_sub(numw + 2)),
                Style::default().fg(t.gutter),
            ),
        ];
    };
    let l = &lines[i];
    let num_fg = match l.kind {
        LineKind::Add => t.add_sign,
        LineKind::Del => t.del_sign,
        LineKind::Context => t.gutter,
    };
    let gutter_style = mark.diff_style(t, l.kind, Style::default().fg(num_fg));
    let no = l.line_no(side).map(|n| n.to_string()).unwrap_or_default();
    let mut spans = vec![
        Span::styled(format!("{no:>numw$} "), gutter_style),
        ann_marker(t, marks, l),
    ];
    let body_w = width.saturating_sub(numw + 2);
    let code = skip_cols(code_spans(t, l, colors.get(&i), words.get(&i)), hs);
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
fn push_inline_row(
    lines: &mut Vec<Line<'static>>,
    t: &Theme,
    l: &DiffLine,
    numw: usize,
    mark: RowMark,
    marks: &std::collections::HashSet<(Side, u32)>,
    source_changed: Option<bool>,
    colors: Option<&LineColors>,
    words: Option<&Vec<std::ops::Range<usize>>>,
    hs: usize,
    wrap: bool,
    total_w: usize,
) {
    let gutter = || {
        if let Some(changed) = source_changed {
            let n = l.new_no.unwrap_or(0);
            let (glyph, color) = if changed {
                ("▎", t.added)
            } else {
                (" ", t.gutter)
            };
            vec![
                Span::styled(
                    format!("{n:>numw$} "),
                    mark.style(t, Style::default().fg(t.gutter)),
                ),
                Span::styled(glyph, mark.style(t, Style::default().fg(color))),
            ]
        } else {
            gutter_inline(t, l, numw, mark)
        }
    };
    if !wrap {
        let mut spans = gutter();
        spans.push(ann_marker(t, marks, l));
        spans.extend(skip_cols(code_spans_inner(t, l, colors, words, true), hs));
        lines.push(Line::from(spans));
        return;
    }
    let gutter_w = if source_changed.is_some() {
        numw + 3
    } else {
        numw * 2 + 4
    };
    let body_w = total_w.saturating_sub(gutter_w).max(1);
    let bg = line_bg(t, l.kind);
    let chunks = wrap_spans(code_spans_inner(t, l, colors, words, false), body_w, bg);
    let cont_gutter = Span::styled(
        format!("{:>w$} ", "", w = gutter_w - 1),
        mark.diff_style(t, l.kind, Style::default().fg(t.gutter)),
    );
    for (k, chunk) in chunks.into_iter().enumerate() {
        let mut spans = if k == 0 {
            let mut g = gutter();
            g.push(ann_marker(t, marks, l));
            g
        } else {
            vec![cont_gutter.clone()]
        };
        spans.extend(chunk);
        lines.push(Line::from(spans));
    }
}

#[allow(clippy::too_many_arguments)]
fn split_half_wrapped(
    t: &Theme,
    lines: &[DiffLine],
    idx: Option<usize>,
    side: Side,
    numw: usize,
    width: usize,
    mark: RowMark,
    colors: &std::collections::HashMap<usize, LineColors>,
    words: &std::collections::HashMap<usize, Vec<std::ops::Range<usize>>>,
    marks: &std::collections::HashSet<(Side, u32)>,
) -> Vec<Vec<Span<'static>>> {
    let Some(i) = idx else {
        let gutter_style = mark.style(t, Style::default().fg(t.gutter));
        return vec![vec![
            Span::styled(format!("{:>numw$}  ", ""), gutter_style),
            Span::styled(
                " ".repeat(width.saturating_sub(numw + 2)),
                Style::default().fg(t.gutter),
            ),
        ]];
    };
    let l = &lines[i];
    let num_fg = match l.kind {
        LineKind::Add => t.add_sign,
        LineKind::Del => t.del_sign,
        LineKind::Context => t.gutter,
    };
    let gutter_style = mark.diff_style(t, l.kind, Style::default().fg(num_fg));
    let no = l.line_no(side).map(|n| n.to_string()).unwrap_or_default();
    let body_w = width.saturating_sub(numw + 2).max(1);
    let bg = line_bg(t, l.kind);
    let chunks = wrap_spans(
        code_spans_inner(t, l, colors.get(&i), words.get(&i), false),
        body_w,
        bg,
    );
    chunks
        .into_iter()
        .enumerate()
        .map(|(k, chunk)| {
            let mut spans = if k == 0 {
                vec![
                    Span::styled(format!("{no:>numw$} "), gutter_style),
                    ann_marker(t, marks, l),
                ]
            } else {
                vec![Span::styled(format!("{:>numw$}  ", ""), gutter_style)]
            };
            spans.extend(chunk);
            spans
        })
        .collect()
}

fn line_bg(t: &Theme, kind: LineKind) -> Option<Color> {
    match kind {
        LineKind::Add => t.add_bg,
        LineKind::Del => t.del_bg,
        LineKind::Context => None,
    }
}

/// Split spans into display-width chunks of `width`, padding each chunk to `width`.
fn wrap_spans(
    spans: Vec<Span<'static>>,
    width: usize,
    pad_bg: Option<Color>,
) -> Vec<Vec<Span<'static>>> {
    use unicode_width::UnicodeWidthChar;
    let width = width.max(1);
    let mut rows: Vec<Vec<Span<'static>>> = Vec::new();
    let mut cur: Vec<Span<'static>> = Vec::new();
    let mut used = 0usize;
    let pad_style = pad_bg.map_or_else(Style::default, |bg| Style::default().bg(bg));

    let flush =
        |rows: &mut Vec<Vec<Span<'static>>>, cur: &mut Vec<Span<'static>>, used: &mut usize| {
            if *used < width {
                cur.push(Span::styled(" ".repeat(width - *used), pad_style));
            }
            rows.push(std::mem::take(cur));
            *used = 0;
        };

    for s in spans {
        let mut buf = String::new();
        for ch in s.content.chars() {
            let w = ch.width().unwrap_or(0);
            if used + w > width && used > 0 {
                if !buf.is_empty() {
                    cur.push(Span::styled(std::mem::take(&mut buf), s.style));
                }
                flush(&mut rows, &mut cur, &mut used);
            }
            buf.push(ch);
            used += w;
        }
        if !buf.is_empty() {
            cur.push(Span::styled(buf, s.style));
        }
    }
    if !cur.is_empty() || rows.is_empty() {
        flush(&mut rows, &mut cur, &mut used);
    }
    rows
}

#[allow(clippy::too_many_arguments)]
fn body_line(
    t: &Theme,
    a: Option<&crate::annotation::Annotation>,
    line: usize,
    folded: bool,
    outdated: &std::collections::HashSet<u64>,
    mark: RowMark,
    width: u16,
    numw: usize,
) -> Line<'static> {
    let Some(a) = a else { return Line::raw("") };
    let pad = " ".repeat(numw * 2 + 2);
    let resolved = a.state == AnnState::Resolved;
    let is_out = outdated.contains(&a.id);
    let base = mark.style(t, Style::default().bg(t.body_bg));
    let text_style = if resolved || is_out {
        base.fg(t.dim)
    } else {
        base.fg(t.body_fg)
    };
    let mut spans = vec![Span::styled(pad, base)];
    if line == 0 {
        let (state, color) = match a.state {
            AnnState::Draft => ("draft", t.warn),
            AnnState::Sent => ("sent", t.info),
            AnnState::Resolved => ("resolved ✓", t.added),
        };
        spans.push(Span::styled(
            format!("● #{} ", a.id),
            base.fg(t.warn).add_modifier(Modifier::BOLD),
        ));
        spans.push(Span::styled(state.to_string(), base.fg(color)));
        if is_out {
            spans.push(Span::styled(" · outdated", base.fg(t.outdated)));
        }
        spans.push(Span::styled(
            format!("  {}", feedback::location(a)),
            base.fg(t.dim),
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
    let t = &app.theme;
    let anns = app.ordered_annotations();
    if anns.is_empty() {
        f.render_widget(
            Paragraph::new(
                "No annotations yet. In a file diff press a (line), V…a (range) or A (file).",
            )
            .style(t.base_style().fg(t.dim)),
            area,
        );
        return;
    }
    let cursor = app.ann_cursor.min(anns.len() - 1);
    let mut lines = Vec::new();
    let mut last_path: Option<&str> = None;
    let mut cursor_line = 0;
    for (i, a) in anns.iter().enumerate() {
        let heading = if a.anchor == Anchor::Global {
            "(overall)"
        } else {
            a.path.as_str()
        };
        if last_path != Some(heading) {
            lines.push(Line::from(Span::styled(
                if !crate::session::in_scope(&a.path, &app.session.scopes) {
                    format!("{heading} · outside scope")
                } else {
                    heading.to_string()
                },
                Style::default().fg(t.dir).add_modifier(Modifier::BOLD),
            )));
            last_path = Some(heading);
        }
        if i == cursor {
            cursor_line = lines.len();
        }
        let sel = app.ann_selected.contains(&a.id);
        let (state, color) = match a.state {
            AnnState::Draft => ("draft   ", t.warn),
            AnnState::Sent => ("sent    ", t.info),
            AnnState::Resolved => ("resolved", t.added),
        };
        let loc = match &a.anchor {
            Anchor::Global => "(all)".to_string(),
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
            Span::styled(format!("#{:<4}", a.id), Style::default().fg(t.warn)),
            Span::styled(state, Style::default().fg(color)),
            Span::styled(format!(" {loc:>9}  "), Style::default().fg(t.gutter)),
            Span::styled(
                if app.outdated.contains(&a.id) {
                    "outdated  "
                } else {
                    ""
                },
                Style::default().fg(t.outdated),
            ),
            Span::styled(
                a.body.lines().next().unwrap_or("").to_string(),
                if dim {
                    Style::default().fg(t.dim)
                } else {
                    Style::default().fg(t.fg)
                },
            ),
        ];
        let mut line = Line::from(spans);
        if i == cursor {
            line = line.style(t.cursor_style(Style::default()));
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
    f.render_widget(Paragraph::new(visible).style(t.base_style()), area);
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
    let t = &app.theme;
    let rex = app.rex_available();
    let filter_lines: Option<Vec<Line>> = match &app.overlay {
        Some(Overlay::Filter { cursor }) => {
            let mut v = Vec::new();
            let names: Vec<String> = app.categorizer.names().map(String::from).collect();
            for (i, n) in names.iter().enumerate() {
                let hidden = app.filter.hidden.contains(n);
                let l = Line::from(format!(" [{}] hide {n}", if hidden { "x" } else { " " }));
                v.push(if i == *cursor {
                    l.style(t.cursor_style(Style::default()))
                } else {
                    l
                });
            }
            let l = Line::from(format!(
                " [{}] hide viewed files",
                if app.filter.hide_viewed { "x" } else { " " }
            ));
            v.push(if *cursor == names.len() {
                l.style(t.cursor_style(Style::default()))
            } else {
                l
            });
            v.push(Line::from(""));
            v.push(Line::styled(
                " space toggle · esc close",
                Style::default().fg(t.dim),
            ));
            Some(v)
        }
        _ => None,
    };
    let modal_block = |title: &str| {
        Block::bordered()
            .title(title.to_string())
            .border_style(Style::default().fg(t.gutter))
            .style(t.base_style())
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
                    Style::default().fg(t.dim),
                ));
            }
            f.render_widget(
                Paragraph::new(text)
                    .style(t.base_style())
                    .block(modal_block(" help — any key to close ")),
                r,
            );
        }
        Some(Overlay::ConfirmDelete(id)) => {
            let r = centered(area, 40, 3);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(format!(" Delete annotation #{id}? (y/n)"))
                    .style(t.base_style())
                    .block(modal_block("")),
                r,
            );
        }
        Some(Overlay::Filter { .. }) => {
            let lines = filter_lines.unwrap_or_default();
            let r = centered(area, 40, lines.len() as u16 + 2);
            f.render_widget(Clear, r);
            f.render_widget(
                Paragraph::new(lines)
                    .style(t.base_style())
                    .block(modal_block(" file filter ")),
                r,
            );
        }
        Some(Overlay::Theme { cursor, .. }) => {
            let r = centered(area, 68, theme::ALL.len() as u16 + 4);
            f.render_widget(Clear, r);
            let mut lines = Vec::new();
            for (i, item) in theme::ALL.iter().enumerate() {
                let active = item.name == t.name;
                let mark = if active { "●" } else { " " };
                let l = Line::from(vec![
                    Span::styled(
                        format!(" {mark} {:<16} ", item.name),
                        Style::default().fg(t.fg),
                    ),
                    Span::styled(item.description, Style::default().fg(t.dim)),
                ]);
                lines.push(if i == *cursor {
                    l.style(t.cursor_style(Style::default()))
                } else {
                    l
                });
            }
            lines.push(Line::from(""));
            lines.push(Line::styled(
                " j/k preview · enter apply · esc cancel",
                Style::default().fg(t.dim),
            ));
            f.render_widget(
                Paragraph::new(lines)
                    .style(t.base_style())
                    .block(modal_block(" theme ")),
                r,
            );
        }
        Some(Overlay::Picker { items, cursor, .. }) => {
            let r = centered(area, 90, items.len() as u16 + 4);
            f.render_widget(Clear, r);
            let mut lines = vec![Line::styled(
                " Send to which Rex block?",
                Style::default().fg(t.dim),
            )];
            for (i, c) in items.iter().enumerate() {
                let tag = if c.is_agent { "agent" } else { "     " };
                let l = Line::from(format!(
                    " {tag}  {:<12} {:<14} {}",
                    c.label, c.process, c.cwd
                ));
                lines.push(if i == *cursor {
                    l.style(t.cursor_style(Style::default()))
                } else {
                    l
                });
            }
            f.render_widget(
                Paragraph::new(lines)
                    .style(t.base_style())
                    .block(modal_block(" agent block ")),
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
                    .style(t.base_style())
                    .border_style(Style::default().fg(if *confirm_discard {
                        t.deleted
                    } else {
                        t.accent
                    })),
            );
            f.render_widget(&**ta, r);
        }
    }
}

const HELP: &[&str] = &[
    "  Tab      Diff ↔ Code           ^P    Quick Open · path:line",
    "  /        file search           ^F    project search · ^R regex",
    "  *        word search           :     jump to line",
    "  ^O       back                  Alt-→ forward",
    "  Code     h/l collapse/expand   b     tree · Enter read · Esc tree",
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
    "  m        switch target         W     wrap long lines",
    "  M        global note           H/L 0 scroll left/right/reset",
    "  ^t       theme picker          y / Y copy current / all Draft",
    "  ?        help    ^c quit       C: space select · Enter jump · y/p use sel",
];

const HELP_REX: &[&str] =
    &["  p / P    send current / all Draft to agent (paste) · ^s send + submit"];
