//! Scoped file picker, source search and reading history.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use ratatui::Frame;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::layout::{Constraint, Rect};
use ratatui::style::Style;
use ratatui::text::Line;
use ratatui::widgets::{Block, Clear, Paragraph};
use ratatui_textarea::TextArea;
use regex::Regex;

use super::app::{App, Screen};
use super::theme::Theme;
use crate::source;

type Location = (String, u32);

#[derive(Default)]
pub struct Search {
    picker: Option<Picker>,
    last: Option<Location>,
    back: Vec<Location>,
    forward: Vec<Location>,
}

impl Search {
    pub(super) fn is_modal(&self) -> bool {
        self.picker
            .as_ref()
            .is_some_and(|p| p.state != State::Browsing)
    }

    fn record(&mut self, current: Option<Location>, destination: &Location) {
        if current.as_ref() != Some(destination) {
            self.back.extend(current);
            self.forward.clear();
        }
        self.last = None;
    }

    // Remember file changes made outside the picker (tree, annotations, etc.)
    // without pushing every movement within a file onto the jump list.
    fn observe(&mut self, current: Option<Location>) {
        if let Some(previous) = self.last.take()
            && let Some(dest) = &current
            && previous.0 != dest.0
        {
            self.record(Some(previous), dest);
        }
        self.last = current;
    }

    fn travel(&mut self, current: Option<Location>, forward: bool) -> Option<Location> {
        let (from, to) = if forward {
            (&mut self.forward, &mut self.back)
        } else {
            (&mut self.back, &mut self.forward)
        };
        let dest = from.pop()?;
        to.extend(current);
        self.last = None;
        Some(dest)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Open,
    Line,
    File,
    Project,
}

#[derive(PartialEq, Eq)]
enum State {
    Editing,
    // Enter before the first result should still open that result.
    Waiting,
    Browsing,
}

struct Picker {
    mode: Mode,
    state: State,
    paths: Arc<Vec<String>>,
    input: TextArea<'static>,
    regex: bool,
    selected: usize,
    ranked: Vec<usize>,
    ranked_query: Option<String>,
    hits: Vec<Hit>,
    error: Option<String>,
    deadline: Option<Instant>,
    job: Option<Job>,
}

struct Hit {
    location: Location,
    line_hash: String,
    preview: String,
}

enum Update {
    Seed(String),
    Match(Hit),
    Done(anyhow::Result<()>),
}

// Each query owns its receiver. Dropping it on edits, Esc or reload also
// disconnects the old worker, so even already-queued matches cannot leak in.
struct Job {
    cancelled: Arc<AtomicBool>,
    rx: mpsc::Receiver<Update>,
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn line_number(s: &str) -> Result<u32, &'static str> {
    s.parse::<u32>()
        .ok()
        .filter(|&line| line > 0)
        .ok_or("Enter a positive line number")
}

fn open_query(s: &str) -> Result<(&str, u32), &'static str> {
    match s.rsplit_once(':') {
        Some((path, suffix)) if suffix.bytes().all(|b| b.is_ascii_digit()) => {
            Ok((path, line_number(suffix)?))
        }
        _ => Ok((s, 1)),
    }
}

// Prefer literal names and directory prefixes, then compact subsequences.
fn rank(path: &str, query: &str) -> Option<(u8, usize)> {
    let path = path.to_lowercase();
    let name = path.rsplit('/').next()?;
    let tier = if path == query || name == query {
        0
    } else if name.starts_with(query) || path.starts_with(query) {
        1
    } else if name.contains(query) {
        2
    } else if path.contains(query) {
        3
    } else {
        let span = |s: &str| {
            let mut chars = query.chars();
            let (_, tail) = s.split_once(chars.next()?)?;
            let rest = chars.try_fold(tail, |rest, c| Some(rest.split_once(c)?.1))?;
            Some(tail.len() - rest.len())
        };
        return span(name)
            .map(|n| (4, n))
            .or_else(|| span(&path).map(|n| (5, n)));
    };
    Some((tier, path.len()))
}

fn identifier(line: &str) -> Option<&str> {
    line.split(|c: char| c != '_' && !c.is_alphanumeric())
        .find(|word| {
            word.starts_with(|c: char| c == '_' || c.is_alphabetic())
                && !matches!(
                    *word,
                    "pub"
                        | "fn"
                        | "let"
                        | "mut"
                        | "const"
                        | "return"
                        | "async"
                        | "def"
                        | "function"
                        | "class"
                        | "struct"
                        | "impl"
                        | "var"
                )
        })
}

fn match_preview(text: &str, re: &Regex) -> String {
    if text.len() <= 80 {
        return text.trim_start().to_owned();
    }
    let offset = re.find(text).map_or(0, |m| m.start().saturating_sub(24));
    let start = text.floor_char_boundary(offset);
    let mut preview = String::new();
    if start > 0 {
        preview.push('…');
    }
    preview.extend(text[start..].trim_start().chars().take(160));
    preview
}

fn pattern(query: &str, regex: bool) -> Result<Regex, regex::Error> {
    if regex {
        Regex::new(query)
    } else {
        Regex::new(&regex::escape(query))
    }
}

impl Picker {
    fn new(mode: Mode, paths: Vec<String>) -> Self {
        let mut input = TextArea::default();
        input.set_cursor_line_style(Style::default());
        let mut picker = Self {
            mode,
            state: State::Editing,
            paths: Arc::new(paths),
            input,
            regex: false,
            selected: 0,
            ranked: Vec::new(),
            ranked_query: None,
            hits: Vec::new(),
            error: None,
            deadline: None,
            job: None,
        };
        picker.changed();
        picker
    }

    fn changed(&mut self) {
        self.job = None;
        self.deadline = None;
        self.state = State::Editing;
        self.error = None;
        self.hits.clear();
        let query = &self.input.lines()[0];
        match self.mode {
            Mode::Open => {
                let q = match open_query(query) {
                    Ok((path, _)) => path.to_lowercase(),
                    Err(e) => {
                        self.error = Some(e.into());
                        return;
                    }
                };
                // Appending :line preserves the user's selection and avoids a new sort.
                if self.ranked_query.as_ref() == Some(&q) {
                    return;
                }
                self.ranked.clear();
                if q.is_empty() {
                    self.ranked.extend(0..self.paths.len());
                } else {
                    let mut scores: Vec<_> = self
                        .paths
                        .iter()
                        .enumerate()
                        .filter_map(|(i, path)| Some((rank(path, &q)?, i)))
                        .collect();
                    scores.sort_unstable();
                    self.ranked.extend(scores.into_iter().map(|(_, i)| i));
                }
                self.ranked_query = Some(q);
            }
            Mode::Line => self.error = line_number(query).err().map(String::from),
            _ if !query.is_empty() => {
                self.deadline = Some(Instant::now() + Duration::from_millis(100));
            }
            _ => {}
        }
        self.selected = 0;
    }

    fn len(&self) -> usize {
        if self.mode == Mode::Open {
            self.ranked.len()
        } else {
            self.hits.len()
        }
    }

    fn location(&self) -> Option<Location> {
        let query = &self.input.lines()[0];
        match self.mode {
            Mode::Open => Some((
                self.paths[*self.ranked.get(self.selected)?].clone(),
                open_query(query).ok()?.1,
            )),
            Mode::Line => Some((self.paths[0].clone(), line_number(query).ok()?)),
            _ => Some(self.hits.get(self.selected)?.location.clone()),
        }
    }

    fn step(&mut self, forward: bool) {
        let n = self.len();
        if n > 0 {
            self.selected = (self.selected + if forward { 1 } else { n - 1 }) % n;
        }
    }
}

fn start(app: &mut App, seed: Option<Location>) {
    let picker = app.search.picker.as_mut().unwrap();
    picker.deadline = None;
    let git = app.session.git.clone();
    let right = app.session.resolved.right.clone();
    let paths = picker.paths.clone();
    let regex = picker.regex;
    let mut query = picker.input.lines()[0].clone();
    let (tx, rx) = mpsc::sync_channel(1024);
    let cancelled = app.queries.submit(move |cancelled| {
        let run = || -> anyhow::Result<()> {
            if let Some((path, line)) = seed {
                source::search(
                    &git,
                    &right,
                    &[path],
                    &Regex::new("^")?,
                    cancelled,
                    |_, n, text| {
                        if n == line
                            && let Some(word) = identifier(text)
                        {
                            query = word.to_owned();
                        }
                    },
                )?;
                if query.is_empty() {
                    anyhow::bail!("No identifier on this line. Type to search the project");
                }
                tx.send(Update::Seed(query.clone()))?;
            }
            let re = pattern(&query, regex)?;
            source::search(&git, &right, &paths, &re, cancelled, |path, line, text| {
                let hit = Hit {
                    location: (path.to_owned(), line),
                    line_hash: crate::annotation::content_hash(text.as_bytes()),
                    preview: match_preview(text, &re),
                };
                let _ = tx.send(Update::Match(hit));
            })
        };
        let _ = tx.send(Update::Done(run()));
    });
    picker.job = Some(Job { cancelled, rx });
}

/// Drain a bounded amount of work per tick so large streams remain interactive.
pub fn poll(app: &mut App) -> bool {
    if app.checkout_changed {
        return false;
    }
    let Some(picker) = app.search.picker.as_mut() else {
        return false;
    };
    if picker.deadline.is_some_and(|t| t <= Instant::now()) {
        start(app, None);
        return true;
    }
    let Some(job) = &picker.job else { return false };
    const MAX_RESULTS: usize = 20_000;
    let mut dirty = false;
    for update in job.rx.try_iter().take(1024) {
        dirty = true;
        match update {
            Update::Seed(word) => {
                picker.input.insert_str(word);
            }
            Update::Match(hit) => {
                picker.hits.push(hit);
                if picker.hits.len() == MAX_RESULTS {
                    picker.job = None;
                    picker.error = Some(format!(
                        "Showing first {MAX_RESULTS} matches · refine the query"
                    ));
                    break;
                }
            }
            Update::Done(result) => {
                picker.error = result.err().map(|e| e.to_string());
                picker.job = None;
                break;
            }
        }
    }
    if picker.state == State::Waiting && (picker.job.is_none() || !picker.hits.is_empty()) {
        picker.state = State::Editing;
        accept(app);
        if app.changes_pending && app.cfg.auto_reload && !app.search.is_modal() {
            app.reload();
        }
    }
    dirty
}

fn accept(app: &mut App) {
    let picker = app.search.picker.as_mut().unwrap();
    let Some(dest) = picker.location() else {
        if picker.deadline.is_some() || picker.job.is_some() {
            picker.state = State::Waiting;
            if picker.deadline.is_some() {
                start(app, None);
            }
        }
        return;
    };
    let current = app.search_location();
    let picker = app.search.picker.as_mut().unwrap();
    if matches!(picker.mode, Mode::File | Mode::Project) {
        let hash = picker.hits[picker.selected].line_hash.clone();
        if app.session.resolved.includes_worktree()
            && let Err(e) = app.refresh_search_hit(&dest.0, dest.1, &hash)
        {
            let picker = app.search.picker.as_mut().unwrap();
            picker.state = State::Editing;
            picker.error = Some(e.to_string());
            return;
        }
        app.search.picker.as_mut().unwrap().state = State::Browsing;
    } else {
        app.search.picker = None;
    }
    app.search.record(current, &dest);
    app.search_jump(&dest.0, dest.1);
    if let Some(picker) = &app.search.picker {
        app.set_message(format!(
            "Match {}/{} · n/N move · Esc exit search",
            picker.selected + 1,
            picker.len()
        ));
    }
}

fn history(app: &mut App, forward: bool) {
    let current = app.search_location();
    if let Some((path, line)) = app.search.travel(current, forward) {
        app.search_jump(&path, line);
    } else {
        app.set_message("No more reading history");
    }
}

/// Called after other dialogs and before the browsing keymap.
pub fn handle(app: &mut App, key: KeyEvent) -> bool {
    use KeyCode::*;
    let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
    let alt = key.modifiers.contains(KeyModifiers::ALT);
    let plain = !ctrl && !alt;
    if let Some(picker) = app.search.picker.as_mut() {
        if key.code == Esc || (ctrl && key.code == Char('c') && picker.state != State::Browsing) {
            if picker.state == State::Browsing {
                if app.screen == Screen::AnnotationList {
                    return false;
                }
                app.set_message("Search closed");
            }
            app.search.picker = None;
            return true;
        }
        if picker.state != State::Browsing {
            match key.code {
                Enter => accept(app),
                Up => picker.step(false),
                Down => picker.step(true),
                Char('r') if ctrl && matches!(picker.mode, Mode::File | Mode::Project) => {
                    picker.regex = !picker.regex;
                    picker.changed();
                }
                Char('u') if ctrl => {
                    picker.input = TextArea::default();
                    picker.changed();
                }
                Tab | BackTab => {}
                Char('m') if ctrl => {}
                _ => {
                    if picker.input.input(key) {
                        picker.changed();
                    }
                }
            }
            return true;
        }
        if plain && matches!(key.code, Char('n' | 'N')) {
            picker.step(key.code == Char('n'));
            accept(app);
            return true;
        }
    }
    // A tree preview alone isn't a new reading location.
    if app.screen == Screen::FileDiff {
        app.search.observe(app.search_location());
    }
    let mode = match key.code {
        Char('o') if ctrl => {
            history(app, false);
            return true;
        }
        Right if alt => {
            history(app, true);
            return true;
        }
        Char('p') if ctrl => Mode::Open,
        Char('f') if ctrl => Mode::Project,
        Char('*') if plain => Mode::Project,
        Char('/') if plain => Mode::File,
        Char(':') if plain => Mode::Line,
        _ => return false,
    };
    let mut paths = app.search_paths();
    let mut seed = None;
    if matches!(mode, Mode::Line | Mode::File) || key.code == Char('*') {
        let Some(location) = app
            .search_location()
            .filter(|(path, _)| paths.contains(path))
        else {
            app.set_message("Select a source file first");
            return true;
        };
        if mode == Mode::Project {
            seed = Some(location);
        } else {
            paths = vec![location.0];
        }
    }
    app.search.picker = Some(Picker::new(mode, paths));
    if seed.is_some() {
        start(app, seed);
    }
    true
}

impl Picker {
    fn rows(&self, theme: &Theme, height: usize) -> Vec<Line<'_>> {
        let mut rows = Vec::new();
        let dim = Style::default().fg(theme.dim);
        if let Some(error) = &self.error {
            rows.push(Line::styled(
                error.lines().last().unwrap_or(error),
                Style::default().fg(theme.warn),
            ));
        }
        let space = height.saturating_sub(rows.len());
        if self.len() == 0 {
            if self.job.is_some() || self.deadline.is_some() {
                rows.push(Line::styled(" Searching…", dim));
            } else if rows.is_empty()
                && (self.mode == Mode::Open || !self.input.lines()[0].is_empty())
                && self.mode != Mode::Line
            {
                rows.push(Line::styled(" No matches", dim));
            }
            return rows;
        }
        // Include a heading even when scrolling into the middle of a file.
        let grouped = self.mode == Mode::Project && space > 1;
        let mut first = self.selected;
        let mut used = 1 + usize::from(grouped);
        while first > 0 {
            let header = grouped && self.hits[first].location.0 != self.hits[first - 1].location.0;
            used += 1 + usize::from(header);
            if used > space {
                break;
            }
            first -= 1;
        }
        for i in first..self.len() {
            if rows.len() >= height {
                break;
            }
            let row = if self.mode == Mode::Open {
                Line::from(self.paths[self.ranked[i]].as_str())
            } else {
                let hit = &self.hits[i];
                let (path, line) = &hit.location;
                if grouped && (i == first || *path != self.hits[i - 1].location.0) {
                    if rows.len() + 1 == height {
                        break;
                    }
                    rows.push(Line::styled(path.as_str(), Style::default().fg(theme.dir)));
                }
                if self.mode == Mode::Project && !grouped {
                    Line::from(format!("{path}:{line}  {}", hit.preview))
                } else {
                    Line::from(format!(" {line:>5}  {}", hit.preview))
                }
            };
            rows.push(if i == self.selected {
                row.style(theme.cursor_style(Style::default()))
            } else {
                row
            });
        }
        rows
    }
}

pub fn draw(app: &App, frame: &mut Frame, area: Rect) {
    let Some(picker) = &app.search.picker else {
        return;
    };
    if picker.state == State::Browsing {
        return;
    }
    let t = &app.theme;
    let mode = match picker.mode {
        Mode::Open => "Quick Open · path[:line]",
        Mode::Line => "Go to line",
        Mode::File => "Find in file",
        Mode::Project => "Find in project",
    };
    let hint = match picker.mode {
        Mode::Open => " ↑/↓ select · Enter open · Esc cancel ",
        Mode::Line => " Enter jump · Esc cancel ",
        _ if picker.regex => " Ctrl-R regex on · ↑/↓ select · Enter open · Esc cancel ",
        _ => " Ctrl-R regex off · ↑/↓ select · Enter open · Esc cancel ",
    };
    let title = if picker.len() == 0 {
        format!(" {mode} ")
    } else {
        let progress = if picker.job.is_some() { "+" } else { "" };
        format!(
            " {mode} · {}/{}{progress} ",
            picker.selected + 1,
            picker.len()
        )
    };
    let (w, h) = if picker.mode == Mode::Line {
        (42, 4)
    } else {
        (96, 18)
    };
    let rect = area.centered(Constraint::Length(w), Constraint::Length(h));
    let block = Block::bordered()
        .style(t.base_style())
        .border_style(Style::default().fg(t.accent))
        .title(title)
        .title_bottom(hint);
    let inner = block.inner(rect);
    frame.render_widget(Clear, rect);
    frame.render_widget(block, rect);
    if inner.is_empty() {
        return;
    }
    frame.render_widget(&picker.input, Rect { height: 1, ..inner });
    if inner.height > 1 {
        let results = Rect {
            y: inner.y + 1,
            height: inner.height - 1,
            ..inner
        };
        frame.render_widget(
            Paragraph::new(picker.rows(t, results.height as usize)),
            results,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_open_ranks_names_prefixes_and_fuzzy_paths_with_line_suffixes() {
        let mut p = Picker::new(
            Mode::Open,
            vec![
                "docs/main.rs.txt".into(),
                "src/main.rs".into(),
                "src/ui/菜单.rs".into(),
            ],
        );
        for (q, path, line) in [
            ("MAIN.rs", "src/main.rs", 1),
            ("src/", "src/main.rs", 1),
            ("s/u菜:17", "src/ui/菜单.rs", 17),
        ] {
            p.input = TextArea::new(vec![q.into()]);
            p.changed();
            assert_eq!(p.location(), Some((path.into(), line)));
        }
        p.input = TextArea::default();
        p.changed();
        p.step(true);
        for c in ":42".chars() {
            p.input.insert_char(c);
            p.changed();
        }
        assert_eq!(p.location(), Some(("src/main.rs".into(), 42)));
        assert!(open_query("main:0").is_err());
        assert!(open_query("main:4294967296").is_err());
        assert_eq!(open_query("file:name:42"), Ok(("file:name", 42)));
    }

    #[test]
    fn history_tracks_file_changes_and_explicit_jumps_and_branches_after_going_back() {
        let mut s = Search::default();
        let a = ("a.rs".to_owned(), 12);
        let b = ("b.rs".to_owned(), 4);
        let c = ("b.rs".to_owned(), 23);
        s.observe(Some(("a.rs".into(), 1)));
        s.observe(Some(a.clone()));
        s.observe(Some(b.clone()));
        s.record(Some(b.clone()), &c);
        assert_eq!(s.travel(Some(c.clone()), false), Some(b.clone()));
        assert_eq!(s.travel(Some(b.clone()), false), Some(a.clone()));
        assert_eq!(s.travel(Some(a.clone()), false), None);
        assert_eq!(s.travel(Some(a.clone()), true), Some(b.clone()));
        s.record(Some(b), &a);
        assert_eq!(s.travel(Some(a), true), None);
    }

    #[test]
    fn text_search_is_literal_until_regex_is_enabled() {
        assert!(!pattern("a.b", false).unwrap().is_match("axb"));
        assert!(pattern("a.b", true).unwrap().is_match("axb"));
        assert!(pattern("[", true).is_err());
        let text = format!("{}xword", "界".repeat(200));
        let preview = match_preview(&text, &pattern("word", false).unwrap());
        assert!(preview.starts_with('…') && preview.ends_with("word"));
        assert_eq!(
            identifier("pub fn validate_token(t: Token)"),
            Some("validate_token")
        );
        assert_eq!(identifier("  }"), None);
    }

    #[test]
    fn scoped_project_search_opens_code_and_releases_navigation_on_escape() -> anyhow::Result<()> {
        use crate::{
            annotation::Store, git::Git, runner::SystemRunner, session::Session,
            target::ReviewTarget,
        };
        use KeyCode::*;
        let dir = tempfile::tempdir()?;
        let root = dir.path();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()?
                .success()
        );
        std::fs::write(root.join("outside.txt"), "word\n")?;
        std::fs::write(root.join("scope.txt"), "first\nword\nthird\nword\n")?;
        let git = Git::open(Arc::new(SystemRunner), root)?;
        let mut session = Session::load(git, ReviewTarget::Working, false)?;
        session.set_scope(&["scope.txt".into()])?;
        let store = Store::load(root.join(".git/test.json"))?;
        let mut app = App::new(session, Default::default(), store, None, None)?;
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        app.on_key(KeyEvent::new(Char('f'), KeyModifiers::CONTROL));
        for c in "word".chars() {
            app.on_key(key(Char(c)));
        }
        app.on_key(key(Enter));
        let timeout = Instant::now() + Duration::from_secs(3);
        while app.search.picker.as_ref().is_some_and(|p| p.job.is_some()) {
            assert!(Instant::now() < timeout, "search timed out");
            poll(&mut app);
            std::thread::yield_now();
        }
        assert_eq!(app.search_location(), Some(("scope.txt".into(), 2)));
        assert!(handle(&mut app, key(Char('n'))));
        assert_eq!(app.search_location(), Some(("scope.txt".into(), 4)));
        assert!(handle(&mut app, key(Esc)));
        assert!(!handle(&mut app, key(Char('n'))));
        assert!(!handle(&mut app, key(Tab)));
        Ok(())
    }

    #[test]
    fn editing_disconnects_queued_and_future_results() {
        let mut picker = Picker::new(Mode::Project, Vec::new());
        let (tx, rx) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        picker.job = Some(Job {
            rx,
            cancelled: cancelled.clone(),
        });
        tx.send(Update::Seed("old".into())).unwrap();
        picker.input.insert_str("new");
        picker.changed();
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(tx.send(Update::Done(Ok(()))).is_err());
        assert_eq!(picker.input.lines(), &["new"]);
    }

    #[test]
    fn project_headings_survive_scrolling_and_match_navigation_wraps() {
        let mut picker = Picker::new(Mode::Project, Vec::new());
        for (file, line) in [("a", 1), ("a", 3), ("b", 5)] {
            picker.hits.push(Hit {
                location: (file.into(), line),
                preview: "word".into(),
                line_hash: String::new(),
            });
        }
        let rows = |p: &Picker, h| {
            p.rows(&super::super::theme::TERMINAL, h)
                .into_iter()
                .map(|l| l.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            rows(&picker, 5),
            ["a", "     1  word", "     3  word", "b", "     5  word"]
        );
        picker.step(false);
        assert_eq!(rows(&picker, 2), ["b", "     5  word"]);
        picker.step(true);
        assert_eq!(picker.location(), Some(("a".into(), 1)));
    }
}
