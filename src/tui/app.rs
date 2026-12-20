//! Application state and key handling.

use std::collections::{HashMap, HashSet};
use std::time::{Duration, Instant};

use anyhow::Result;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui_textarea::TextArea;

use super::{code::Browser, search};
use crate::annotation::{Anchor, AnnState, Annotation, Store};
use crate::category::{Categorizer, FileFilter};
use crate::config::Config;
use crate::feedback;
use crate::model::{FileDiff, LineKind, Side};
use crate::rex::{Candidate, Resolution, RexCli};
use crate::session::Session;
use crate::tui::highlight::{self, Highlighted};
use crate::tui::rows::{self, Anchorage, Layout, Row, RowOptions};
use crate::tui::theme::{self, Theme};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Screen {
    FileList,
    FileDiff,
    AnnotationList,
}

pub enum EditTarget {
    New { path: String, anchor: Anchor },
    Existing(u64),
}

pub enum Overlay {
    Editor {
        area: Box<TextArea<'static>>,
        target: EditTarget,
        confirm_discard: bool,
    },
    Picker {
        items: Vec<Candidate>,
        cursor: usize,
        pending: PendingSend,
    },
    Filter {
        cursor: usize,
    },
    Theme {
        cursor: usize,
        previous: Theme,
    },
    Help,
    ConfirmDelete(u64),
}

#[derive(Debug, Clone)]
pub struct PendingSend {
    pub ids: Vec<u64>,
    pub submit: bool,
}

/// Side effects the event loop must perform (needs the terminal).
pub enum Action {
    ExternalEdit(String),
}

pub struct DiffView {
    pub file_idx: usize,
    pub diff: FileDiff,
    pub expanded: HashSet<usize>,
    pub rows: Vec<Row>,
    pub cursor: usize,
    pub scroll: usize,
    pub selection: Option<usize>,
    pub hl: Highlighted,
    /// Generation id of the pending background highlight job.
    pub hl_gen: u64,
    pub words: HashMap<usize, Vec<std::ops::Range<usize>>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ListRow {
    Dir(String, usize),
    File(usize, usize),
}

pub struct App {
    pub code: Browser,
    pub search: search::Search,
    pub scoped_annotations: bool,
    pub ann_return: Screen,
    pub session: Session,
    pub cfg: Config,
    pub categorizer: Categorizer,
    pub filter: FileFilter,
    pub store: Store,
    pub rex: Option<RexCli>,
    pub agent_flag: Option<String>,
    pub agent_block: Option<Candidate>,

    pub screen: Screen,
    pub overlay: Option<Overlay>,
    pub list_cursor: usize,
    pub list_scroll: usize,
    pub tree: bool,
    pub view: Option<DiffView>,
    pub layout: Option<Layout>,
    pub full_file: bool,
    pub ignore_ws: bool,
    pub sidebar: Option<bool>,
    pub fold_bodies: bool,
    pub side: Side,

    pub ann_cursor: usize,
    pub ann_scroll: usize,
    pub ann_selected: HashSet<u64>,

    pub outdated: HashSet<u64>,
    pub changed_since_load: HashSet<String>,
    signatures: HashMap<String, String>,
    pub changes_pending: bool,
    pub(super) checkout_changed: bool,
    pub message: Option<(String, Instant)>,
    pub quit: bool,
    /// Category of each file in `session.files` (cached; recomputed on load).
    pub file_cats: Vec<Option<String>>,
    /// Horizontal scroll (display columns) for long lines in the File Diff.
    pub hscroll: usize,
    /// Soft-wrap long lines in File Diff (`W`).
    pub wrap: bool,
    /// Channel for background jobs; `None` runs them synchronously (tests).
    pub bg_tx: Option<std::sync::mpsc::Sender<crate::tui::Msg>>,
    pub theme: Theme,
    /// Terminal theme (upgraded with probed RGB tints when the terminal replies).
    pub terminal_theme: Theme,
    hl_counter: u64,
    pub(super) highlights: super::worker::Latest,
    pub(super) queries: super::worker::Latest,
    /// Last drawn body height / width, for paging and layout defaults.
    pub viewport: (u16, u16),
}

const MSG_TTL: Duration = Duration::from_secs(4);

impl App {
    pub fn new(
        session: Session,
        cfg: Config,
        store: Store,
        rex: Option<RexCli>,
        agent_flag: Option<String>,
    ) -> Result<Self> {
        let theme = *theme::by_name(&cfg.theme).ok_or_else(|| {
            anyhow::anyhow!(
                "unknown theme `{}` (available: {})",
                cfg.theme,
                theme::names().join(", ")
            )
        })?;
        let categorizer = Categorizer::new(&cfg)?;
        let filter = FileFilter::from_config(&cfg);
        let mut app = Self {
            code: Browser::default(),
            search: search::Search::default(),
            scoped_annotations: false,
            ann_return: Screen::FileList,
            session,
            cfg,
            categorizer,
            filter,
            store,
            rex,
            agent_flag,
            agent_block: None,
            screen: Screen::FileList,
            overlay: None,
            list_cursor: 0,
            list_scroll: 0,
            tree: false,
            view: None,
            layout: None,
            full_file: false,
            ignore_ws: false,
            sidebar: None,
            fold_bodies: false,
            side: Side::New,
            ann_cursor: 0,
            ann_scroll: 0,
            ann_selected: HashSet::new(),
            outdated: HashSet::new(),
            changed_since_load: HashSet::new(),
            signatures: HashMap::new(),
            changes_pending: false,
            checkout_changed: false,
            message: None,
            quit: false,
            file_cats: Vec::new(),
            hscroll: 0,
            wrap: false,
            bg_tx: None,
            theme,
            terminal_theme: theme::TERMINAL,
            hl_counter: 0,
            highlights: Default::default(),
            queries: Default::default(),
            viewport: (40, 120),
        };
        app.recategorize();
        app.align_store(None)?;
        app.signatures = app.compute_signatures();
        app.refresh_viewed();
        app.recompute_outdated();
        Ok(app)
    }

    // ---------- derived state ----------

    pub fn effective_layout(&self) -> Layout {
        if self.code.active {
            return Layout::Inline;
        }
        self.layout.unwrap_or(if self.viewport.1 >= 140 {
            Layout::Split
        } else {
            Layout::Inline
        })
    }

    pub fn sidebar_on(&self) -> bool {
        self.sidebar
            .unwrap_or(self.code.active || self.viewport.1 >= 160)
    }

    pub fn is_viewed(&self, path: &str) -> bool {
        if self.code.active {
            self.store.data.code_viewed.contains_key(path)
        } else {
            self.store.data.viewed.contains_key(path)
        }
    }

    pub fn visible_files(&self) -> Vec<usize> {
        (0..self.files().len())
            .filter(|&i| {
                let p = &self.files()[i].path;
                let cat = self.file_cats.get(i).and_then(|c| c.as_deref());
                crate::session::in_scope(p, &self.session.scopes)
                    && !self.filter.hides(cat, self.is_viewed(p))
            })
            .collect()
    }

    pub(super) fn recategorize(&mut self) {
        let files = if self.code.active {
            &self.code.files
        } else {
            &self.session.files
        };
        let paths: Vec<&str> = files.iter().map(|f| f.path.as_str()).collect();
        self.categorizer.load_generated_attrs(
            &self.session.git,
            &self.session.resolved.right,
            &paths,
        );
        self.file_cats = files
            .iter()
            .map(|f| self.categorizer.categorize(&f.path).map(String::from))
            .collect();
    }

    /// Cycle Working → Branch → Branch + uncommitted → Working.
    pub fn cycle_target(&mut self) {
        use crate::target::ReviewTarget;
        let base = match &self.session.target {
            ReviewTarget::Branch { base, .. } => Some(base.clone()),
            ReviewTarget::Working => self.session.git.default_base(),
            _ => None,
        };
        let next = match &self.session.target {
            ReviewTarget::Working => base.map(|base| ReviewTarget::Branch {
                base,
                include_uncommitted: false,
            }),
            ReviewTarget::Branch {
                base,
                include_uncommitted: false,
            } => Some(ReviewTarget::Branch {
                base: base.clone(),
                include_uncommitted: true,
            }),
            ReviewTarget::Branch { .. } => Some(ReviewTarget::Working),
            _ => {
                self.set_message("comparison fixed for this revision");
                return;
            }
        };
        let Some(next) = next else {
            self.set_message("no default branch found; start with --base <ref>");
            return;
        };
        let git = self.session.git.clone();
        let loaded = Session::load(git, next, self.ignore_ws).and_then(|session| {
            let store = if session.identity != self.session.identity {
                let path = Store::file_path(&session.git.git_dir()?, &session.identity);
                Some(Store::load(path)?)
            } else {
                None
            };
            Ok((session, store))
        });
        match loaded {
            Ok((mut session, store)) => {
                if let Some(store) = store {
                    self.store = store;
                }
                session.scopes = self.session.scopes.clone();
                self.highlights.cancel();
                self.code = Browser::default();
                self.search = search::Search::default();
                self.session = session;
                self.view = None;
                self.screen = Screen::FileList;
                self.list_cursor = 0;
                self.list_scroll = 0;
                self.ann_cursor = 0;
                self.ann_selected.clear();
                self.changed_since_load.clear();
                self.changes_pending = false;
                self.checkout_changed = false;
                self.recategorize();
                let alignment = self.align_store(None);
                self.signatures = self.compute_signatures();
                self.refresh_viewed();
                self.recompute_outdated();
                self.clamp_list();
                match alignment {
                    Ok(()) => self.set_message(format!("now reviewing {}", self.session.label)),
                    Err(e) => self.set_message(format!("cannot follow renames: {e}")),
                }
            }
            Err(e) => self.set_message(format!("cannot switch: {e}")),
        }
    }

    pub fn hidden_count(&self) -> usize {
        if self.code.active {
            self.code.hidden
        } else {
            self.files().len() - self.visible_files().len()
        }
    }

    pub fn list_rows(&self) -> std::rc::Rc<[ListRow]> {
        if self.code.active {
            return self.code.rows.clone();
        }
        let vis = self.visible_files();
        if !self.tree {
            return vis.into_iter().map(|i| ListRow::File(i, 0)).collect();
        }
        let mut out = Vec::new();
        let mut cur_dirs: Vec<String> = Vec::new();
        for i in vis {
            let path = &self.files()[i].path;
            let parts: Vec<&str> = path.split('/').collect();
            let dirs = &parts[..parts.len() - 1];
            let common = cur_dirs
                .iter()
                .zip(dirs)
                .take_while(|(a, b)| a == b)
                .count();
            cur_dirs.truncate(common);
            for (d, name) in dirs.iter().enumerate().skip(common) {
                out.push(ListRow::Dir(name.to_string(), d));
                cur_dirs.push(name.to_string());
            }
            out.push(ListRow::File(i, dirs.len()));
        }
        out.into()
    }

    pub fn annotation_count(&self, path: &str) -> usize {
        self.store
            .for_file(path)
            .filter(|a| a.state != AnnState::Resolved)
            .count()
    }

    pub fn set_message(&mut self, m: impl Into<String>) {
        self.message = Some((m.into(), Instant::now()));
    }

    pub fn current_message(&self) -> Option<&str> {
        if self.checkout_changed {
            return Some("Checkout changed. Restore it and press R, or reopen Redmark");
        }
        self.message
            .as_ref()
            .filter(|(_, t)| t.elapsed() < MSG_TTL)
            .map(|(m, _)| m.as_str())
    }

    /// Annotations ordered by file order then position.
    pub fn ordered_annotations(&self) -> Vec<&Annotation> {
        let mut annotations = feedback::ordered(&self.session, &self.store);
        if self.scoped_annotations && self.screen == Screen::AnnotationList {
            annotations.retain(|a| crate::session::in_scope(&a.path, &self.session.scopes));
        }
        annotations
    }

    // ---------- loading ----------

    fn compute_signatures(&self) -> HashMap<String, String> {
        let root = &self.session.git.root;
        self.session
            .files
            .iter()
            .map(|f| {
                let meta = self
                    .session
                    .resolved
                    .includes_worktree()
                    .then(|| std::fs::symlink_metadata(root.join(&f.path)).ok())
                    .flatten();
                let stamp = meta
                    .map(|m| format!("{}:{:?}", m.len(), m.modified().ok()))
                    .unwrap_or_default();
                (
                    f.path.clone(),
                    format!(
                        "{:?}|{}|{}|{:?}|{stamp}",
                        f.status, f.added, f.removed, f.old_path
                    ),
                )
            })
            .collect()
    }

    /// Clear Viewed marks whose content changed.
    pub fn refresh_viewed(&mut self) {
        let mut changed = false;
        for (code, marks) in [
            (false, &mut self.store.data.viewed),
            (true, &mut self.store.data.code_viewed),
        ] {
            let paths: Vec<_> = marks.keys().cloned().collect();
            if let Ok(hashes) = self.session.fingerprints(&paths, code) {
                marks.retain(|p, hash| {
                    let valid = hashes.get(p) == Some(hash);
                    changed |= !valid;
                    valid
                });
            }
        }
        if changed {
            self.save_store();
        }
    }

    pub fn recompute_outdated(&mut self) {
        self.outdated = crate::session::outdated(&self.session, &self.store);
    }

    fn save_store(&mut self) {
        if let Err(e) = self.store.save() {
            self.set_message(format!("failed to save annotations: {e}"));
        }
    }

    fn align_store(&mut self, current: Option<&mut String>) -> Result<()> {
        let (moves, dirty) = self.session.align_store(&mut self.store)?;
        if let Some(path) = current
            && let Some(dest) = moves.get(path)
        {
            path.clone_from(dest);
        }
        if dirty && self.store.path().exists() {
            self.store.save()?;
        }
        Ok(())
    }

    pub fn reload(&mut self) {
        let mut keep_path = if self.code.active && self.screen == Screen::FileList {
            self.selected_file().map(|i| self.files()[i].path.clone())
        } else {
            self.view
                .as_ref()
                .map(|v| self.files()[v.file_idx].path.clone())
        };
        let keep_loc = self.view.as_ref().and_then(|v| {
            v.rows
                .get(v.cursor)
                .map(|r| rows::row_location(&v.diff, r, self.side))
        });
        if let Err(e) = self.session.reload(self.ignore_ws) {
            self.check_checkout();
            self.set_message(format!("reload failed: {e}"));
            return;
        }
        self.checkout_changed = false;
        let alignment = self.align_store(keep_path.as_mut());
        self.search = search::Search::default();
        self.highlights.cancel();
        self.view = None;
        self.code.invalidate();
        if self.code.active
            && let Err(e) = self.load_tree()
        {
            self.set_message(format!("tree reload failed: {e}"));
            self.screen = Screen::FileList;
            return;
        }
        self.recategorize();
        let new_sigs = self.compute_signatures();
        self.changed_since_load = new_sigs
            .iter()
            .filter(|(p, s)| self.signatures.get(*p) != Some(*s))
            .map(|(p, _)| p.clone())
            .collect();
        self.signatures = new_sigs;
        self.refresh_viewed();
        self.recompute_outdated();
        self.changes_pending = false;
        let changed = self.changed_since_load.len();
        let hscroll = self.hscroll;
        if self.code.active {
            self.rebuild_tree();
        }
        let saved_screen = self.screen;
        match keep_path.and_then(|p| self.file_index(&p)) {
            Some(idx)
                if self.screen == Screen::FileDiff
                    || self.code.active
                    || self.screen == Screen::AnnotationList =>
            {
                self.open_file(idx);
                self.screen = saved_screen;
                self.sync_list_cursor(idx);
                self.hscroll = hscroll;
                if let (Some(v), Some(loc)) = (self.view.as_mut(), keep_loc) {
                    v.cursor = rows::find_location(&v.diff, &v.rows, &loc);
                }
            }
            _ => {
                self.view = None;
                if self.screen == Screen::FileDiff {
                    self.screen = Screen::FileList;
                }
            }
        }
        let n = self.list_rows().len();
        self.list_cursor = self.list_cursor.min(n.saturating_sub(1));
        match alignment {
            Ok(()) => self.set_message(format!("reloaded ({changed} changed)")),
            Err(e) => self.set_message(format!("cannot follow renames: {e}")),
        }
    }

    pub(super) fn start_highlight(&mut self, path: &str, diff: &FileDiff) -> (Highlighted, u64) {
        self.highlights.cancel();
        if !highlight::eligible(diff) {
            return (Highlighted::default(), 0);
        }
        self.hl_counter += 1;
        let hl_gen = self.hl_counter;
        let mode = self.theme.syntax;
        let hl = match &self.bg_tx {
            Some(tx) => {
                let (tx, p, d) = (tx.clone(), path.to_string(), diff.clone());
                self.highlights.submit(move |cancelled| {
                    if let Some(hl) = highlight::highlight_cancellable(&p, &d, mode, cancelled) {
                        let _ = tx.send(crate::tui::Msg::Highlighted(hl_gen, hl));
                    }
                });
                Highlighted::default()
            }
            None => highlight::highlight(path, diff, mode),
        };
        (hl, if self.bg_tx.is_some() { hl_gen } else { 0 })
    }

    pub fn set_terminal_theme(&mut self, t: Theme) {
        self.terminal_theme = t;
        if self.theme.name == "terminal" {
            self.set_theme(t);
        }
    }

    pub fn set_theme(&mut self, t: Theme) {
        let syntax_changed = self.theme.syntax != t.syntax;
        self.theme = t;
        if syntax_changed {
            self.code.clear_cache();
        }
        if syntax_changed
            && let Some((path, diff)) = self
                .view
                .as_ref()
                .map(|v| (self.files()[v.file_idx].path.clone(), v.diff.clone()))
        {
            let (hl, hl_gen) = self.start_highlight(&path, &diff);
            if let Some(v) = self.view.as_mut() {
                v.hl = hl;
                v.hl_gen = hl_gen;
            }
        }
    }

    pub fn on_highlighted(&mut self, gen_id: u64, hl: Highlighted) {
        if let Some(v) = self.view.as_mut()
            && v.hl_gen == gen_id
        {
            v.hl = hl;
            v.hl_gen = 0;
        }
    }

    // Rejecting a reload alone would leave lazy reads pointed at the new checkout.
    fn check_checkout(&mut self) -> bool {
        if self.session.resolved.includes_worktree() {
            self.checkout_changed = self
                .session
                .target
                .identity(&self.session.git)
                .as_ref()
                .ok()
                != Some(&self.session.identity);
            if self.checkout_changed {
                self.code.cancel_preview();
                self.queries.cancel();
                self.highlights.cancel();
                self.changes_pending = true;
            }
        }
        !self.checkout_changed
    }

    pub fn on_fs_change(&mut self) {
        if self.cfg.auto_reload && self.overlay.is_none() && !self.search.is_modal() {
            self.reload();
        } else {
            self.check_checkout();
            self.changes_pending = true;
        }
    }

    pub fn open_file(&mut self, idx: usize) {
        if self.code.active {
            self.open_source(idx);
            return;
        }
        let path = self.session.files[idx].path.clone();
        let fingerprint = self
            .session
            .fingerprints(std::slice::from_ref(&path), false)
            .ok()
            .and_then(|mut hashes| hashes.remove(&path));
        let diff = match self.session.file_diff(idx, self.ignore_ws) {
            Ok(mut d) => {
                d.fingerprint = fingerprint;
                d
            }
            Err(e) => {
                self.set_message(format!("diff failed: {e}"));
                FileDiff::default()
            }
        };
        let words = highlight::word_diff(&diff);
        let (hl, hl_gen) = self.start_highlight(&path, &diff);
        self.hscroll = 0;
        // Default side: new, unless the file only has an old side.
        if !diff.has_side(Side::New) {
            self.side = Side::Old;
        } else if !diff.has_side(Side::Old) {
            self.side = Side::New;
        }
        self.view = Some(DiffView {
            file_idx: idx,
            diff,
            expanded: HashSet::new(),
            rows: Vec::new(),
            cursor: 0,
            scroll: 0,
            selection: None,
            hl,
            hl_gen,
            words,
        });
        self.rebuild_rows(None);
        // Start at the first change.
        if let Some(v) = self.view.as_mut()
            && let Some(first) = v.rows.iter().position(|r| row_is_change(&v.diff, r))
        {
            v.cursor = first;
            v.scroll = first.saturating_sub(5);
        }
        self.screen = Screen::FileDiff;
        self.changed_since_load.remove(&path);
    }

    /// Rebuild rows, keeping the cursor on `keep` (or the current location).
    pub fn rebuild_rows(&mut self, keep: Option<Anchorage>) {
        let layout = self.effective_layout();
        let side = self.side;
        let Some(idx) = self.view.as_ref().map(|v| v.file_idx) else {
            return;
        };
        let path = self.files()[idx].path.clone();
        let Some(v) = self.view.as_mut() else { return };
        let keep = keep.or_else(|| {
            v.rows
                .get(v.cursor)
                .map(|r| rows::row_location(&v.diff, r, side))
        });
        let mut anns: Vec<&Annotation> = self.store.for_file(&path).collect();
        anns.sort_by_key(|a| (a.sort_key(), a.id));
        let opts = RowOptions {
            layout,
            full_file: self.code.active || self.full_file,
            expanded: &v.expanded,
            fold_bodies: self.fold_bodies,
        };
        v.rows = rows::build_rows(&v.diff, &anns, &opts);
        if let Some(k) = keep {
            v.cursor = rows::find_location(&v.diff, &v.rows, &k);
        }
        v.cursor = v.cursor.min(v.rows.len().saturating_sub(1));
        v.selection = None;
    }

    // ---------- key handling ----------

    pub fn on_key(&mut self, key: KeyEvent) -> Option<Action> {
        if self.overlay.is_some() {
            return self.on_overlay_key(key);
        }
        if self.checkout_changed {
            if self.search.is_modal() {
                if key.code == KeyCode::Esc {
                    self.search = search::Search::default();
                }
            } else {
                match key.code {
                    KeyCode::Char('R') => self.reload(),
                    KeyCode::Char('q') => self.quit = true,
                    KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                        self.quit = true
                    }
                    _ => (),
                }
            }
            return None;
        }
        if search::handle(self, key) {
            if self.changes_pending && self.cfg.auto_reload && !self.search.is_modal() {
                self.reload();
            }
            return None;
        }
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        if key.code == KeyCode::Tab && self.screen != Screen::AnnotationList {
            if let Err(e) = self.switch_view() {
                self.set_message(e.to_string());
            }
            return None;
        }
        if self.code.active && self.screen != Screen::AnnotationList && self.code_key(key) {
            return None;
        }
        // Global keys.
        match key.code {
            KeyCode::Char('c') if ctrl => {
                self.quit = true;
                return None;
            }
            KeyCode::Char('?') => {
                self.overlay = Some(Overlay::Help);
                return None;
            }
            KeyCode::Char('R') => {
                self.reload();
                return None;
            }
            KeyCode::Char('f') if !ctrl => {
                self.overlay = Some(Overlay::Filter { cursor: 0 });
                return None;
            }
            KeyCode::Char('t') if ctrl => {
                let cursor = theme::ALL
                    .iter()
                    .position(|t| t.name == self.theme.name)
                    .unwrap_or(0);
                self.overlay = Some(Overlay::Theme {
                    cursor,
                    previous: self.theme,
                });
                return None;
            }
            KeyCode::Char('t') if !ctrl => {
                self.filter.toggle("test");
                let shown = !self.filter.hidden.contains("test");
                self.set_message(if shown {
                    "showing test files"
                } else {
                    "hiding test files"
                });
                self.clamp_list();
                return None;
            }
            KeyCode::Char('w') => {
                self.ignore_ws = !self.ignore_ws;
                self.set_message(if self.ignore_ws {
                    "ignoring whitespace"
                } else {
                    "showing whitespace changes"
                });
                self.reload();
                return None;
            }
            KeyCode::Char('C') => {
                if self.screen != Screen::AnnotationList {
                    self.ann_return = self.screen;
                }
                self.screen = Screen::AnnotationList;
                return None;
            }
            KeyCode::Char('m') if !self.code.active => {
                self.cycle_target();
                return None;
            }
            KeyCode::Char('M') => {
                self.open_editor(
                    EditTarget::New {
                        path: String::new(),
                        anchor: Anchor::Global,
                    },
                    "",
                );
                return None;
            }
            KeyCode::Char('n') if !ctrl => {
                self.jump_annotation(true);
                return None;
            }
            KeyCode::Char('N') => {
                self.jump_annotation(false);
                return None;
            }
            KeyCode::Char('Y') => {
                let ids = self.draft_ids();
                self.copy_ids(&ids);
                return None;
            }
            KeyCode::Char('P') => {
                let ids = self.draft_ids();
                self.send_ids(ids, self.cfg.rex_submit);
                return None;
            }
            KeyCode::Char('s') if ctrl => {
                let ids = self.draft_ids();
                self.send_ids(ids, true);
                return None;
            }
            _ => {}
        }
        match self.screen {
            Screen::FileList => self.on_list_key(key),
            Screen::FileDiff => self.on_diff_key(key),
            Screen::AnnotationList => self.on_ann_list_key(key),
        }
    }

    fn clamp_list(&mut self) {
        if self.code.active {
            self.rebuild_tree();
        }
        let rows = self.list_rows();
        self.list_cursor = self.list_cursor.min(rows.len().saturating_sub(1));
        if matches!(rows.get(self.list_cursor), Some(ListRow::Dir(..))) {
            self.move_list(1);
        }
        if self.code.active {
            self.sync_preview();
        }
    }

    fn move_list(&mut self, delta: isize) {
        let rows = self.list_rows();
        if rows.is_empty() {
            return;
        }
        let mut i = self.list_cursor as isize;
        loop {
            let next = i + delta.signum();
            if next < 0 || next >= rows.len() as isize {
                break;
            }
            i = next;
            if matches!(rows[i as usize], ListRow::File(..)) {
                let moved = (i - self.list_cursor as isize).abs();
                if moved >= delta.abs() {
                    break;
                }
            }
        }
        if matches!(rows[i as usize], ListRow::File(..)) {
            self.list_cursor = i as usize;
        }
    }

    pub fn selected_file(&self) -> Option<usize> {
        match self.list_rows().get(self.list_cursor) {
            Some(ListRow::File(i, _)) => Some(*i),
            _ => None,
        }
    }

    fn on_list_key(&mut self, key: KeyEvent) -> Option<Action> {
        let page = (self.viewport.0 as isize / 2).max(1);
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('q') | KeyCode::Esc => self.quit = true,
            KeyCode::Char('j') | KeyCode::Down => self.move_list(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_list(-1),
            KeyCode::Char('d') if ctrl => self.move_list(page),
            KeyCode::Char('u') if ctrl => self.move_list(-page),
            KeyCode::PageDown => self.move_list(page),
            KeyCode::PageUp => self.move_list(-page),
            KeyCode::Char('g') | KeyCode::Home => {
                self.list_cursor = 0;
                self.clamp_list();
            }
            KeyCode::Char('G') | KeyCode::End => {
                self.list_cursor = self.list_rows().len().saturating_sub(1);
            }
            KeyCode::Char('T') => {
                let cur = self.selected_file();
                self.tree = !self.tree;
                if let Some(c) = cur {
                    self.list_cursor = self
                        .list_rows()
                        .iter()
                        .position(|r| matches!(r, ListRow::File(i, _) if *i == c))
                        .unwrap_or(0);
                }
            }
            KeyCode::Enter | KeyCode::Char('l') | KeyCode::Right => {
                if let Some(i) = self.selected_file() {
                    self.open_file(i);
                }
            }
            KeyCode::Char('v') => {
                if let Some(i) = self.selected_file() {
                    self.toggle_viewed(i);
                }
            }
            KeyCode::Char('A') => {
                if let Some(i) = self.selected_file() {
                    let path = self.files()[i].path.clone();
                    self.open_editor(
                        EditTarget::New {
                            path,
                            anchor: Anchor::File,
                        },
                        "",
                    );
                }
            }
            _ => {}
        }
        None
    }

    fn toggle_viewed(&mut self, idx: usize) {
        let path = self.files()[idx].path.clone();
        let marks = if self.code.active {
            &mut self.store.data.code_viewed
        } else {
            &mut self.store.data.viewed
        };
        if marks.remove(&path).is_none() {
            let hash = match self.view.as_ref().filter(|v| v.file_idx == idx) {
                Some(v) => v.diff.fingerprint.clone(),
                None => self
                    .session
                    .fingerprints(std::slice::from_ref(&path), self.code.active)
                    .ok()
                    .and_then(|mut h| h.remove(&path)),
            };
            let Some(hash) = hash else {
                self.set_message("file unavailable or too large to mark viewed");
                return;
            };
            marks.insert(path.clone(), hash);
            self.set_message(format!("viewed: {path}"));
        }
        self.save_store();
        if self.screen == Screen::FileList || (self.code.active && self.filter.hide_viewed) {
            self.clamp_list();
        }
    }

    fn step_file(&mut self, forward: bool) {
        let Some(v) = &self.view else { return };
        let vis = self.visible_files();
        let cur = v.file_idx;
        let next = if forward {
            vis.iter().copied().find(|&i| i > cur)
        } else {
            vis.iter().rev().copied().find(|&i| i < cur)
        };
        match next {
            Some(i) => {
                self.open_file(i);
                self.sync_list_cursor(i);
            }
            None => self.set_message(if forward { "last file" } else { "first file" }),
        }
    }

    pub(super) fn sync_list_cursor(&mut self, file_idx: usize) {
        if self.code.active {
            self.reveal_file(file_idx);
        }
        if let Some(p) = self
            .list_rows()
            .iter()
            .position(|r| matches!(r, ListRow::File(i, _) if *i == file_idx))
        {
            self.list_cursor = p;
        }
    }

    fn on_diff_key(&mut self, key: KeyEvent) -> Option<Action> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let page = (self.viewport.0 as isize / 2).max(1);
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                if key.code == KeyCode::Esc
                    && self
                        .view
                        .as_mut()
                        .is_some_and(|v| v.selection.take().is_some())
                {
                    return None;
                }
                self.screen = Screen::FileList;
                if self.code.active {
                    self.sync_preview();
                }
            }
            KeyCode::Char('j') | KeyCode::Down => self.move_cursor(1),
            KeyCode::Char('k') | KeyCode::Up => self.move_cursor(-1),
            KeyCode::Char('d') if ctrl => self.move_cursor(page),
            KeyCode::Char('u') if ctrl => self.move_cursor(-page),
            KeyCode::PageDown | KeyCode::Char(' ') => self.move_cursor(page * 2),
            KeyCode::PageUp => self.move_cursor(-page * 2),
            KeyCode::Char('g') | KeyCode::Home => self.move_cursor(isize::MIN / 2),
            KeyCode::Char('G') | KeyCode::End => self.move_cursor(isize::MAX / 2),
            KeyCode::Char('}') => self.jump_change(true),
            KeyCode::Char('{') => self.jump_change(false),
            KeyCode::Char(']') => self.step_file(true),
            KeyCode::Char('[') => self.step_file(false),
            KeyCode::Char('s') => {
                self.layout = Some(match self.effective_layout() {
                    Layout::Inline => Layout::Split,
                    Layout::Split => Layout::Inline,
                });
                self.rebuild_rows(None);
            }
            KeyCode::Char('F') => {
                self.full_file = !self.full_file;
                self.rebuild_rows(None);
                self.set_message(if self.full_file { "full file" } else { "hunks" });
            }
            KeyCode::Char('b') => self.sidebar = Some(!self.sidebar_on()),
            KeyCode::Char('L') => self.hscroll += 8,
            KeyCode::Char('H') => self.hscroll = self.hscroll.saturating_sub(8),
            KeyCode::Char('0') => self.hscroll = 0,
            KeyCode::Char('W') => {
                self.wrap = !self.wrap;
                self.set_message(if self.wrap { "wrap on" } else { "wrap off" });
            }
            KeyCode::Char('z') => {
                self.fold_bodies = !self.fold_bodies;
                self.rebuild_rows(None);
            }
            KeyCode::Char('h') | KeyCode::Left => self.side = Side::Old,
            KeyCode::Char('l') | KeyCode::Right => self.side = Side::New,
            KeyCode::Char('v') => {
                if let Some(i) = self.view.as_ref().map(|v| v.file_idx) {
                    self.toggle_viewed(i);
                }
            }
            KeyCode::Char('V') => {
                if let Some(v) = self.view.as_mut() {
                    v.selection = if v.selection.is_some() {
                        None
                    } else {
                        Some(v.cursor)
                    };
                }
            }
            KeyCode::Enter => self.expand_gap(),
            KeyCode::Char('a') => self.annotate_selection(),
            KeyCode::Char('A') => {
                if let Some(v) = &self.view {
                    let path = self.files()[v.file_idx].path.clone();
                    self.open_editor(
                        EditTarget::New {
                            path,
                            anchor: Anchor::File,
                        },
                        "",
                    );
                }
            }
            KeyCode::Char('e') => {
                if let Some(id) = self.annotation_at_cursor() {
                    let body = self
                        .store
                        .get(id)
                        .map(|a| a.body.clone())
                        .unwrap_or_default();
                    self.open_editor(EditTarget::Existing(id), &body);
                }
            }
            KeyCode::Char('d') => {
                if let Some(id) = self.annotation_at_cursor() {
                    self.overlay = Some(Overlay::ConfirmDelete(id));
                }
            }
            KeyCode::Char('r') => {
                if let Some(id) = self.annotation_at_cursor() {
                    self.toggle_resolved(id);
                }
            }
            KeyCode::Char('y') => {
                if let Some(id) = self.annotation_at_cursor() {
                    self.copy_ids(&[id]);
                }
            }
            KeyCode::Char('p') => {
                if let Some(id) = self.annotation_at_cursor() {
                    self.send_ids(vec![id], self.cfg.rex_submit);
                }
            }
            _ => {}
        }
        None
    }

    pub fn move_cursor(&mut self, delta: isize) {
        let height = self.viewport.0 as usize;
        if let Some(v) = self.view.as_mut() {
            let n = v.rows.len();
            if n == 0 {
                return;
            }
            let c = (v.cursor as isize)
                .saturating_add(delta)
                .clamp(0, n as isize - 1) as usize;
            v.cursor = c;
            ensure_visible(&mut v.scroll, c, height);
        }
    }

    fn jump_change(&mut self, forward: bool) {
        let height = self.viewport.0 as usize;
        let Some(v) = self.view.as_mut() else { return };
        if v.rows.is_empty() {
            return;
        }
        // Jump to the start of the next/previous change block.
        let is_change = |i: usize| row_is_change(&v.diff, &v.rows[i]);
        let n = v.rows.len();
        let mut i = v.cursor;
        if forward {
            while i < n && is_change(i) {
                i += 1;
            }
            while i < n && !is_change(i) {
                i += 1;
            }
            if i < n {
                v.cursor = i;
            }
        } else {
            while i > 0 && is_change(i) {
                i -= 1;
            }
            while i > 0 && !is_change(i) {
                i -= 1;
            }
            while i > 0 && is_change(i - 1) {
                i -= 1;
            }
            if is_change(i) {
                v.cursor = i;
            }
        }
        ensure_visible(&mut v.scroll, v.cursor, height);
    }

    fn expand_gap(&mut self) {
        let Some(v) = self.view.as_mut() else { return };
        if let Some(Row::Gap(r)) = v.rows.get(v.cursor).cloned() {
            v.expanded.insert(r.start);
            let keep = rows::row_location(&v.diff, &Row::Gap(r), self.side);
            self.rebuild_rows(Some(keep));
        } else if let Some(id) = self.annotation_at_cursor() {
            let body = self
                .store
                .get(id)
                .map(|a| a.body.clone())
                .unwrap_or_default();
            self.open_editor(EditTarget::Existing(id), &body);
        }
    }

    pub fn annotation_at_cursor(&self) -> Option<u64> {
        let v = self.view.as_ref()?;
        if let Some(Row::Body { ann, .. }) = v.rows.get(v.cursor) {
            return Some(*ann);
        }
        // Otherwise an annotation whose range covers the cursor line.
        let loc = rows::row_location(&v.diff, v.rows.get(v.cursor)?, self.side);
        let path = &self.files()[v.file_idx].path;
        self.store
            .for_file(path)
            .find_map(|a| match (&a.anchor, &loc) {
                (
                    Anchor::Line {
                        side, start, end, ..
                    },
                    Anchorage::Line(s, n),
                ) if side == s && n >= start && n <= end => Some(a.id),
                _ => None,
            })
    }

    /// Determine (side, start, end) for the cursor line or selection.
    pub fn selection_anchor(&self) -> Result<(String, Side, u32, u32), String> {
        let v = self.view.as_ref().ok_or("no file")?;
        let (a, b) = match v.selection {
            Some(s) => (s.min(v.cursor), s.max(v.cursor)),
            None => (v.cursor, v.cursor),
        };
        let mut idxs: Vec<(Option<usize>, Option<usize>)> = Vec::new();
        for r in v.rows.get(a..=b).ok_or("nothing to annotate here")? {
            match r {
                Row::Line(i) => idxs.push((Some(*i), Some(*i))),
                Row::Pair(o, n) => idxs.push((*o, *n)),
                Row::Gap(_) => {
                    return Err(
                        "selection can't cross collapsed lines; press F for full file".into(),
                    );
                }
                Row::Body { .. } => {}
            }
        }
        if idxs.is_empty() {
            return Err("nothing to annotate here".into());
        }
        let layout = self.effective_layout();
        let lines_for = |side: Side| -> Vec<u32> {
            idxs.iter()
                .filter_map(|(o, n)| match layout {
                    Layout::Inline => o.and_then(|i| v.diff.lines[i].line_no(side)),
                    Layout::Split => match side {
                        Side::Old => o.and_then(|i| v.diff.lines[i].old_no),
                        Side::New => n.and_then(|i| v.diff.lines[i].new_no),
                    },
                })
                .collect()
        };
        let side = match layout {
            Layout::Split => {
                if lines_for(self.side).is_empty() {
                    rows::other(self.side)
                } else {
                    self.side
                }
            }
            Layout::Inline => {
                // All deletions → old side; otherwise new side.
                let all_del = idxs
                    .iter()
                    .all(|(o, _)| o.is_some_and(|i| v.diff.lines[i].kind == LineKind::Del));
                if all_del { Side::Old } else { Side::New }
            }
        };
        let nums = lines_for(side);
        let (Some(&start), Some(&end)) = (nums.iter().min(), nums.iter().max()) else {
            return Err("nothing to annotate here".into());
        };
        Ok((self.files()[v.file_idx].path.clone(), side, start, end))
    }

    fn annotate_selection(&mut self) {
        match self.selection_anchor() {
            Ok((path, side, start, end)) => {
                let snapshot = self
                    .view
                    .as_ref()
                    .and_then(|v| v.diff.lines_on_side(side, start, end))
                    .unwrap_or_default();
                self.open_editor(
                    EditTarget::New {
                        path,
                        anchor: Anchor::Line {
                            side,
                            start,
                            end,
                            snapshot,
                        },
                    },
                    "",
                );
            }
            Err(e) => self.set_message(e),
        }
    }

    fn open_editor(&mut self, target: EditTarget, initial: &str) {
        let lines: Vec<String> = if initial.is_empty() {
            vec![String::new()]
        } else {
            initial.lines().map(String::from).collect()
        };
        let mut area = TextArea::new(lines);
        area.move_cursor(ratatui_textarea::CursorMove::Bottom);
        area.move_cursor(ratatui_textarea::CursorMove::End);
        self.overlay = Some(Overlay::Editor {
            area: Box::new(area),
            target,
            confirm_discard: false,
        });
    }

    pub fn finish_external_edit(&mut self, text: Option<String>) {
        if let (Some(Overlay::Editor { area, .. }), Some(t)) = (self.overlay.as_mut(), text) {
            let lines: Vec<String> = t.trim_end_matches('\n').lines().map(String::from).collect();
            let mut a = TextArea::new(if lines.is_empty() {
                vec![String::new()]
            } else {
                lines
            });
            a.move_cursor(ratatui_textarea::CursorMove::Bottom);
            a.move_cursor(ratatui_textarea::CursorMove::End);
            **area = a;
        }
    }

    fn save_editor(&mut self) {
        if !self.check_checkout() {
            return; // Keep unsaved text in the editor until the checkout is restored.
        }
        let Some(Overlay::Editor { area, target, .. }) = self.overlay.take() else {
            return;
        };
        let body = area.lines().join("\n").trim().to_string();
        if body.is_empty() {
            self.set_message("empty annotation discarded");
            return;
        }
        let new_id = match target {
            EditTarget::New { path, anchor } => {
                let id = self.store.add(&path, anchor, body);
                self.set_message(format!("annotation #{id} added"));
                Some(id)
            }
            EditTarget::Existing(id) => {
                if let Some(a) = self.store.get_mut(id) {
                    a.body = body;
                    if a.state == AnnState::Sent {
                        a.state = AnnState::Draft; // edited after sending → needs re-sending
                    }
                }
                None
            }
        };
        self.save_store();
        if self.view.is_some() {
            let keep = new_id
                .filter(|_| self.screen == Screen::FileDiff)
                .map(Anchorage::Ann);
            self.rebuild_rows(keep);
        }
    }

    fn toggle_resolved(&mut self, id: u64) {
        if let Some(a) = self.store.get_mut(id) {
            a.state = if a.state == AnnState::Resolved {
                if a.sent_at.is_some() {
                    AnnState::Sent
                } else {
                    AnnState::Draft
                }
            } else {
                AnnState::Resolved
            };
        }
        self.save_store();
        self.rebuild_rows(None);
    }

    fn delete_annotation(&mut self, id: u64) {
        self.store.remove(id);
        self.ann_selected.remove(&id);
        self.save_store();
        self.rebuild_rows(None);
        self.set_message(format!("annotation #{id} deleted"));
    }

    fn jump_annotation(&mut self, forward: bool) {
        let ordered: Vec<(String, u64)> = self
            .ordered_annotations()
            .iter()
            .filter(|a| crate::session::in_scope(&a.path, &self.session.scopes))
            .map(|a| (a.path.clone(), a.id))
            .collect();
        if ordered.is_empty() {
            self.set_message("no annotations");
            return;
        }
        let cur_id = if self.screen == Screen::FileDiff {
            self.annotation_at_cursor()
        } else {
            None
        };
        let pos = cur_id.and_then(|id| ordered.iter().position(|(_, i)| *i == id));
        let next = match (pos, forward) {
            (Some(p), true) => (p + 1) % ordered.len(),
            (Some(p), false) => (p + ordered.len() - 1) % ordered.len(),
            (None, true) => 0,
            (None, false) => ordered.len() - 1,
        };
        let (path, id) = ordered[next].clone();
        self.goto_annotation(&path, id);
    }

    pub fn goto_annotation(&mut self, path: &str, id: u64) {
        if path.is_empty() {
            if self.screen != Screen::AnnotationList {
                self.ann_return = self.screen;
            }
            self.screen = Screen::AnnotationList;
            if let Some(p) = self.ordered_annotations().iter().position(|a| a.id == id) {
                self.ann_cursor = p;
            }
            return;
        }
        if !crate::session::in_scope(path, &self.session.scopes) {
            self.set_message("outside current path scope");
            return;
        }
        if self.code.active
            && self.session.find(path).is_some()
            && (self.file_index(path).is_none()
                || matches!(
                    self.store.get(id).map(|a| &a.anchor),
                    Some(Anchor::Line {
                        side: Side::Old,
                        ..
                    })
                ))
            && let Err(e) = self.switch_view()
        {
            self.set_message(e.to_string());
            return;
        }
        if !self.code.active
            && self.session.find(path).is_none()
            && let Err(e) = self.enter_code(None)
        {
            self.set_message(e.to_string());
            return;
        }
        let Some(idx) = self.file_index(path) else {
            self.set_message(format!("{path} is unavailable in this view"));
            return;
        };
        if self.view.as_ref().map(|v| v.file_idx) != Some(idx) || self.screen != Screen::FileDiff {
            self.open_file(idx);
            if self.view.is_none() {
                return;
            }
            self.sync_list_cursor(idx);
        }
        self.rebuild_rows(Some(Anchorage::Ann(id)));
        let h = self.viewport.0 as usize;
        if let Some(v) = self.view.as_mut() {
            v.scroll = v.cursor.saturating_sub(h / 3);
        }
        self.screen = Screen::FileDiff;
    }

    fn on_ann_list_key(&mut self, key: KeyEvent) -> Option<Action> {
        let items: Vec<(String, u64)> = self
            .ordered_annotations()
            .iter()
            .map(|a| (a.path.clone(), a.id))
            .collect();
        let cur = items.get(self.ann_cursor).cloned();
        match key.code {
            KeyCode::Esc | KeyCode::Char('q') => {
                self.screen = if self.view.is_some() {
                    self.ann_return
                } else {
                    Screen::FileList
                };
            }
            KeyCode::Char('o') if !self.session.scopes.is_empty() => {
                self.scoped_annotations = !self.scoped_annotations;
                self.ann_cursor = 0;
                self.ann_selected.clear();
            }
            KeyCode::Char('j') | KeyCode::Down => {
                self.ann_cursor = (self.ann_cursor + 1).min(items.len().saturating_sub(1));
            }
            KeyCode::Char('k') | KeyCode::Up => self.ann_cursor = self.ann_cursor.saturating_sub(1),
            KeyCode::Char('g') => self.ann_cursor = 0,
            KeyCode::Char('G') => self.ann_cursor = items.len().saturating_sub(1),
            KeyCode::Char(' ') => {
                if let Some((_, id)) = cur
                    && !self.ann_selected.remove(&id)
                {
                    self.ann_selected.insert(id);
                }
                self.ann_cursor = (self.ann_cursor + 1).min(items.len().saturating_sub(1));
            }
            KeyCode::Enter => {
                if let Some((path, id)) = cur {
                    self.goto_annotation(&path, id);
                }
            }
            KeyCode::Char('e') => {
                if let Some((_, id)) = cur {
                    let body = self
                        .store
                        .get(id)
                        .map(|a| a.body.clone())
                        .unwrap_or_default();
                    self.open_editor(EditTarget::Existing(id), &body);
                }
            }
            KeyCode::Char('d') => {
                if let Some((_, id)) = cur {
                    self.overlay = Some(Overlay::ConfirmDelete(id));
                }
            }
            KeyCode::Char('r') => {
                if let Some((_, id)) = cur {
                    self.toggle_resolved(id);
                }
            }
            KeyCode::Char('y') => {
                let ids = self.list_target_ids(cur.map(|c| c.1));
                self.copy_ids(&ids);
            }
            KeyCode::Char('p') => {
                let ids = self.list_target_ids(cur.map(|c| c.1));
                self.send_ids(ids, self.cfg.rex_submit);
            }
            _ => {}
        }
        None
    }

    /// Selected annotations if any, else the one under the cursor.
    fn list_target_ids(&self, cur: Option<u64>) -> Vec<u64> {
        if !self.ann_selected.is_empty() {
            return self
                .ordered_annotations()
                .iter()
                .map(|a| a.id)
                .filter(|id| self.ann_selected.contains(id))
                .collect();
        }
        cur.into_iter().collect()
    }

    pub fn draft_ids(&self) -> Vec<u64> {
        feedback::ordered(&self.session, &self.store)
            .iter()
            .filter(|a| a.state == AnnState::Draft)
            .map(|a| a.id)
            .collect()
    }

    pub fn feedback_for(&self, ids: &[u64]) -> String {
        let anns: Vec<&Annotation> = feedback::ordered(&self.session, &self.store)
            .into_iter()
            .filter(|a| ids.contains(&a.id))
            .collect();
        feedback::render_review(
            &self.session,
            &anns,
            self.cfg.feedback_template.as_deref(),
            false,
        )
    }

    fn copy_ids(&mut self, ids: &[u64]) {
        if ids.is_empty() {
            self.set_message("nothing to copy (no Draft annotations)");
            return;
        }
        let text = self.feedback_for(ids);
        match crate::clipboard::copy(&text, self.cfg.osc52, self.cfg.system_clipboard) {
            Ok(how) => self.set_message(format!("copied {} annotation(s) ({how})", ids.len())),
            Err(e) => self.set_message(e),
        }
    }

    fn send_ids(&mut self, ids: Vec<u64>, submit: bool) {
        if self.rex.is_none() {
            self.set_message("Rex not detected — use y to copy");
            return;
        }
        if ids.is_empty() {
            self.set_message("nothing to send (no Draft annotations)");
            return;
        }
        let pending = PendingSend { ids, submit };
        if let Some(b) = self.agent_block.clone() {
            self.deliver(&b, pending);
            return;
        }
        let rex = self.rex.clone().expect("checked");
        match rex.resolve_agent_block(
            &self.session.git.root,
            &self.cfg.agents,
            self.agent_flag.as_deref(),
        ) {
            Ok(Resolution::Found(c)) => {
                self.agent_block = Some(c.clone());
                self.deliver(&c, pending);
            }
            Ok(Resolution::Choose(items)) if !items.is_empty() => {
                self.overlay = Some(Overlay::Picker {
                    items,
                    cursor: 0,
                    pending,
                });
            }
            Ok(Resolution::Choose(_)) => self.set_message("no other Rex blocks in this session"),
            Err(e) => self.set_message(format!("Rex: {e}")),
        }
    }

    fn deliver(&mut self, block: &Candidate, p: PendingSend) {
        let text = self.feedback_for(&p.ids);
        let rex = self.rex.clone().expect("checked");
        match rex.send(&block.id, &text, p.submit) {
            Ok(()) => {
                self.store.mark_sent(&p.ids);
                self.save_store();
                self.ann_selected.clear();
                self.rebuild_rows(None);
                let name = if block.process.is_empty() {
                    block.label.clone()
                } else {
                    block.process.clone()
                };
                self.set_message(format!(
                    "{} {} annotation(s) to {name}",
                    if p.submit { "submitted" } else { "pasted" },
                    p.ids.len()
                ));
            }
            Err(e) => {
                self.agent_block = None;
                self.set_message(format!("send failed: {e}"));
            }
        }
    }

    // ---------- overlays ----------

    fn on_overlay_key(&mut self, key: KeyEvent) -> Option<Action> {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let overlay = self.overlay.as_mut().expect("overlay");
        match overlay {
            Overlay::Help => {
                self.overlay = None;
            }
            Overlay::ConfirmDelete(id) => {
                let id = *id;
                self.overlay = None;
                if matches!(key.code, KeyCode::Char('y') | KeyCode::Enter) {
                    self.delete_annotation(id);
                }
            }
            Overlay::Editor {
                area,
                confirm_discard,
                ..
            } => {
                if *confirm_discard {
                    if matches!(key.code, KeyCode::Char('y')) {
                        self.overlay = None;
                    } else {
                        *confirm_discard = false;
                    }
                    return None;
                }
                match key.code {
                    KeyCode::Char('s') if ctrl => self.save_editor(),
                    KeyCode::Char('e') if ctrl => {
                        return Some(Action::ExternalEdit(area.lines().join("\n")));
                    }
                    KeyCode::Esc => {
                        if area.lines().iter().all(|l| l.trim().is_empty()) {
                            self.overlay = None;
                        } else {
                            *confirm_discard = true;
                        }
                    }
                    _ => {
                        area.input(key);
                    }
                }
            }
            Overlay::Filter { cursor } => {
                let names: Vec<String> = self.categorizer.names().map(String::from).collect();
                let n = names.len() + 1; // + "viewed"
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('f') | KeyCode::Enter => {
                        self.overlay = None
                    }
                    KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(n - 1),
                    KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
                    KeyCode::Char(' ') | KeyCode::Char('x') => {
                        let c = *cursor;
                        if c < names.len() {
                            self.filter.toggle(&names[c]);
                        } else {
                            self.filter.hide_viewed = !self.filter.hide_viewed;
                        }
                        self.clamp_list();
                    }
                    _ => {}
                }
            }
            Overlay::Theme { cursor, previous } => {
                let prev = *previous;
                let n = theme::ALL.len();
                match key.code {
                    KeyCode::Esc | KeyCode::Char('q') => {
                        self.overlay = None;
                        self.set_theme(prev);
                    }
                    KeyCode::Enter => {
                        let name = self.theme.name;
                        self.overlay = None;
                        self.set_message(format!("theme: {name}"));
                    }
                    KeyCode::Char('j') | KeyCode::Down => {
                        *cursor = (*cursor + 1) % n;
                        let idx = *cursor;
                        let t = if idx == 0 {
                            self.terminal_theme
                        } else {
                            theme::ALL[idx]
                        };
                        self.set_theme(t);
                    }
                    KeyCode::Char('k') | KeyCode::Up => {
                        *cursor = (*cursor + n - 1) % n;
                        let idx = *cursor;
                        let t = if idx == 0 {
                            self.terminal_theme
                        } else {
                            theme::ALL[idx]
                        };
                        self.set_theme(t);
                    }
                    _ => {}
                }
            }
            Overlay::Picker {
                items,
                cursor,
                pending,
            } => match key.code {
                KeyCode::Esc | KeyCode::Char('q') => self.overlay = None,
                KeyCode::Char('j') | KeyCode::Down => *cursor = (*cursor + 1).min(items.len() - 1),
                KeyCode::Char('k') | KeyCode::Up => *cursor = cursor.saturating_sub(1),
                KeyCode::Enter => {
                    let c = items[*cursor].clone();
                    let p = pending.clone();
                    self.overlay = None;
                    self.agent_block = Some(c.clone());
                    self.deliver(&c, p);
                }
                _ => {}
            },
        }
        None
    }

    pub fn rex_available(&self) -> bool {
        self.rex.is_some()
    }
}

pub fn row_is_change(diff: &FileDiff, r: &Row) -> bool {
    match r {
        Row::Line(i) => diff.lines[*i].is_change(),
        Row::Pair(o, n) => {
            o.is_some_and(|i| diff.lines[i].is_change())
                || n.is_some_and(|i| diff.lines[i].is_change())
        }
        _ => false,
    }
}

pub fn ensure_visible(scroll: &mut usize, cursor: usize, height: usize) {
    let height = height.max(1);
    let margin = 3.min(height / 3);
    if cursor < *scroll + margin {
        *scroll = cursor.saturating_sub(margin);
    } else if cursor + margin >= *scroll + height {
        *scroll = cursor + margin + 1 - height;
    }
}
