//! Navigation between the patch and the read-only browser for its right side.
use super::app::{App, DiffView, ListRow, Screen};
use super::rows::{self, Anchorage, Row};
use crate::category::FileFilter;
use crate::git::Git;
use crate::model::{FileChange, FileDiff, LineKind, Side, Status};
use crate::session::in_scope;
use crate::source;
use crate::target::Resolved;
use anyhow::{Result, ensure};
use lru::LruCache;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use std::collections::{HashMap, HashSet};
use std::num::NonZeroUsize;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::time::{Duration, Instant};

/// Location of the inactive view. Paths (not indices) survive a reload.
struct Navigation {
    filter: FileFilter,
    tree: bool,
    sidebar: Option<bool>,
    location: Option<(String, Anchorage)>,
    screen: Screen,
    scroll: usize,
    hscroll: usize,
    side: Side,
}

struct Preview {
    diff: FileDiff,
    markers: HashSet<u32>,
    size: Option<u64>,
}

impl Preview {
    fn load(
        git: &Git,
        resolved: &Resolved,
        file: &FileChange,
        ignore_ws: bool,
        cancelled: &AtomicBool,
    ) -> Result<Self> {
        let diff = source::preview_cancellable(git, &resolved.right, &file.path, cancelled)?;
        ensure!(!cancelled.load(Ordering::Relaxed), "preview cancelled");
        let mut markers = HashSet::new();
        let mut size = None;
        if diff.binary || diff.too_large {
            size = source::size(git, &resolved.right, &file.path);
        } else if matches!(file.status, Status::Modified | Status::Renamed)
            && let Ok(patch) = crate::patch::load_file_diff(git, resolved, file, ignore_ws)
        {
            markers.extend(
                patch
                    .lines
                    .iter()
                    .filter(|l| l.kind == LineKind::Add)
                    .filter_map(|l| l.new_no),
            );
        }
        Ok(Self {
            diff,
            markers,
            size,
        })
    }
}

struct Cached {
    view: DiffView,
    markers: HashSet<u32>,
    size: Option<u64>,
}

pub struct Browser {
    pub active: bool,
    pub files: Vec<FileChange>,
    pub rows: Rc<[ListRow]>,
    pub hidden: usize,
    pub collapsed: HashSet<String>,
    pub markers: HashSet<u32>,
    pub size: Option<u64>,
    cache: LruCache<usize, Cached>,
    worker: super::worker::Latest,
    loading: Option<(usize, Receiver<Result<Preview>>)>,
    other: Navigation,
    // If a deleted file has no right side, Tab back should not follow an unrelated preview.
    fallback: Option<(String, u32)>,
    preview: Option<(usize, Instant)>,
    loaded: bool,
}

impl Default for Browser {
    fn default() -> Self {
        Self {
            active: false,
            files: vec![],
            rows: Rc::default(),
            hidden: 0,
            collapsed: HashSet::new(),
            markers: HashSet::new(),
            size: None,
            cache: LruCache::new(NonZeroUsize::new(8).unwrap()),
            fallback: None,
            other: Navigation {
                filter: FileFilter {
                    hidden: Default::default(),
                    hide_viewed: false,
                },
                tree: true,
                sidebar: None,
                location: None,
                screen: Screen::FileList,
                scroll: 0,
                hscroll: 0,
                side: Side::New,
            },
            preview: None,
            worker: Default::default(),
            loading: None,
            loaded: false,
        }
    }
}

impl Browser {
    pub(super) fn clear_cache(&mut self) {
        self.cache.clear();
    }

    pub(super) fn cancel_preview(&mut self) {
        self.preview = None;
        self.worker.cancel();
        self.loading = None;
    }

    pub(super) fn invalidate(&mut self) {
        self.cancel_preview();
        self.files.clear();
        self.rows = Rc::default();
        self.hidden = 0;
        self.cache.clear();
        self.loaded = false;
        self.preview = None;
    }
}

impl App {
    pub fn files(&self) -> &[FileChange] {
        if self.code.active {
            &self.code.files
        } else {
            &self.session.files
        }
    }

    pub(super) fn file_index(&self, path: &str) -> Option<usize> {
        self.files()
            .binary_search_by(|f| f.path.as_str().cmp(path))
            .ok()
    }

    pub(super) fn load_tree(&mut self) -> Result<()> {
        if !self.code.loaded {
            self.session.paths()?;
            self.code.files = self
                .session
                .source_paths
                .as_ref()
                .unwrap()
                .iter()
                .filter(|path| in_scope(path, &self.session.scopes))
                .map(|path| {
                    self.session
                        .find(path)
                        .map(|idx| self.session.files[idx].clone())
                        .unwrap_or_else(|| FileChange {
                            path: path.clone(),
                            old_path: None,
                            status: Status::Unchanged,
                            added: 0,
                            removed: 0,
                            binary: false,
                            untracked: false,
                            modes: None,
                        })
                })
                .collect();
            self.code.loaded = true;
        }
        Ok(())
    }

    pub fn search_paths(&mut self) -> Vec<String> {
        if let Err(e) = self.load_tree() {
            self.set_message(e.to_string());
        }
        self.code.files.iter().map(|f| f.path.clone()).collect()
    }

    pub fn search_location(&self) -> Option<(String, u32)> {
        if self.screen == Screen::FileList {
            return self
                .selected_file()
                .map(|i| (self.files()[i].path.clone(), 1));
        }
        let v = self.view.as_ref()?;
        let line = match v
            .rows
            .get(v.cursor)
            .map(|r| rows::row_location(&v.diff, r, Side::New))
        {
            Some(Anchorage::Line(_, n)) => n,
            Some(Anchorage::Ann(id)) => match self.store.get(id).map(|a| &a.anchor) {
                Some(crate::annotation::Anchor::Line { start, .. }) => *start,
                _ => 1,
            },
            _ => 1,
        };
        Some((self.files()[v.file_idx].path.clone(), line))
    }

    pub fn search_jump(&mut self, path: &str, line: u32) {
        if !self.code.active
            && let Err(e) = self.enter_code(None)
        {
            self.set_message(e.to_string());
            return;
        }
        if let Some(i) = self.file_index(path) {
            self.open_at(i, line);
        } else {
            self.set_message(format!("File not available: {path}"));
        }
    }

    /// Search scans live bytes, not the LRU. Re-read the selected result and
    /// refuse to jump if it also changed between the match and confirmation.
    pub(super) fn refresh_search_hit(&mut self, path: &str, line: u32, hash: &str) -> Result<()> {
        self.load_tree()?;
        let Ok(idx) = self
            .code
            .files
            .binary_search_by(|f| f.path.as_str().cmp(path))
        else {
            anyhow::bail!("File unavailable. Reload and search again");
        };
        let preview = Preview::load(
            &self.session.git,
            &self.session.resolved,
            &self.code.files[idx],
            self.ignore_ws,
            &AtomicBool::new(false),
        )?;
        ensure!(
            preview
                .diff
                .lines
                .get(line as usize - 1)
                .is_some_and(|l| crate::annotation::content_hash(l.text.as_bytes()) == hash),
            "Search result changed. Search again"
        );
        if !self.code.active {
            self.enter_code(None)?;
        }
        self.code.cancel_preview();
        self.code.cache.pop(&idx);
        if let Some(view) = &self.view
            && view.file_idx == idx
        {
            if view.diff.fingerprint == preview.diff.fingerprint {
                return Ok(());
            }
            self.view = None;
        }
        self.finish_source(idx, Ok(preview));
        Ok(())
    }

    fn open_at(&mut self, i: usize, line: u32) {
        self.open_anchor(i, Anchorage::Line(Side::New, line));
    }

    fn open_anchor(&mut self, i: usize, mut loc: Anchorage) {
        if self.view.as_ref().is_none_or(|v| v.file_idx != i) {
            self.open_file(i);
        }
        if !self.view.as_ref().is_some_and(|v| v.file_idx == i) {
            return;
        }
        self.screen = Screen::FileDiff;
        self.sync_list_cursor(i);
        let Some(v) = self.view.as_mut() else { return };
        if self.code.active
            && let Anchorage::Line(_, n) = &mut loc
        {
            *n = (*n).min(v.diff.lines.len() as u32).max(1);
        }
        v.cursor = rows::find_location(&v.diff, &v.rows, &loc);
        if let Some(Row::Gap(gap)) = v.rows.get(v.cursor) {
            v.expanded.insert(gap.start);
            self.rebuild_rows(Some(loc));
        }
    }

    fn exchange_views(&mut self) -> Option<(String, Anchorage)> {
        use std::mem::{replace, swap};
        if self.screen == Screen::AnnotationList {
            self.screen = self.ann_return;
        }
        let location = if self.screen == Screen::FileList {
            self.selected_file()
                .map(|i| (self.files()[i].path.clone(), Anchorage::Top))
        } else {
            self.view.as_ref().map(|v| {
                let anchor = v
                    .rows
                    .get(v.cursor)
                    .map(|r| rows::row_location(&v.diff, r, self.side))
                    .unwrap_or(Anchorage::Top);
                (self.files()[v.file_idx].path.clone(), anchor)
            })
        };
        self.highlights.cancel();
        if self.code.active {
            self.cache_source();
        }
        self.view = None;
        self.code.cancel_preview();
        self.code.active = !self.code.active;
        let other = &mut self.code.other;
        swap(&mut other.tree, &mut self.tree);
        swap(&mut other.sidebar, &mut self.sidebar);
        swap(&mut other.filter, &mut self.filter);
        swap(&mut other.screen, &mut self.screen);
        swap(&mut other.scroll, &mut self.list_scroll);
        swap(&mut other.hscroll, &mut self.hscroll);
        swap(&mut other.side, &mut self.side);
        let previous = replace(&mut other.location, location);
        self.list_cursor = 0;
        self.recategorize();
        previous
    }

    pub fn enter_code(&mut self, line: Option<u32>) -> Result<()> {
        if self.code.active {
            return Ok(());
        }
        self.load_tree()?;
        ensure!(
            self.session.scopes.is_empty() || !self.code.files.is_empty(),
            "no files match this scope"
        );
        let from_diff = (self.screen == Screen::FileDiff)
            .then(|| self.search_location())
            .flatten();
        let previous = self.exchange_views();
        let missing = from_diff
            .as_ref()
            .is_some_and(|(p, _)| self.file_index(p).is_none());
        self.rebuild_tree();
        let requested = from_diff
            .as_ref()
            .filter(|_| !missing)
            .map(|(path, n)| (path.clone(), Anchorage::Line(Side::New, *n)))
            .or(previous);
        let focused = self.screen == Screen::FileDiff
            || (from_diff.is_some() && !missing)
            || line.is_some()
            || (self.session.scopes.len() == 1
                && self.file_index(&self.session.scopes[0]).is_some());
        if let Some((path, anchor)) = requested
            && let Some(i) = self.file_index(&path)
        {
            self.open_anchor(i, line.map_or(anchor, |n| Anchorage::Line(Side::New, n)));
        } else if let Some(i) = self.visible_files().first().copied() {
            self.open_at(i, line.unwrap_or(1));
        } else {
            self.screen = Screen::FileList;
        }
        if !focused {
            self.screen = Screen::FileList;
        }
        if missing {
            self.code.fallback = self.search_location();
            self.set_message("Deleted file · Tab returns to the deletion");
        }
        Ok(())
    }

    pub(super) fn switch_view(&mut self) -> Result<()> {
        if !self.code.active {
            let selected = self.selected_file().map(|i| self.files()[i].path.clone());
            let list = self.screen == Screen::FileList;
            self.enter_code(None)?;
            if list && let Some(path) = selected {
                if let Some(i) = self.file_index(&path) {
                    self.open_at(i, 1);
                    self.screen = Screen::FileList;
                } else {
                    self.code.fallback = self.search_location();
                    self.set_message("Deleted file · Tab returns to the deletion");
                }
            }
            return Ok(());
        }
        self.session.ensure_stats(self.ignore_ws)?;
        let fallback = self.code.fallback.take();
        let source = self
            .search_location()
            .filter(|loc| fallback.as_ref() != Some(loc));
        let focus = self.screen == Screen::FileDiff;
        let previous = self.exchange_views();
        if let Some((path, n)) = source
            && let Some(i) = self.session.find(&path)
            && self.visible_files().contains(&i)
        {
            if focus {
                self.open_at(i, n);
            } else {
                self.sync_list_cursor(i);
                self.screen = Screen::FileList;
            }
        } else if let Some((path, anchor)) = previous
            && let Some(i) = self.session.find(&path)
        {
            if self.screen == Screen::FileDiff {
                self.open_anchor(i, anchor);
            } else {
                self.sync_list_cursor(i);
            }
        } else {
            self.screen = Screen::FileList;
        }
        Ok(())
    }

    /// Build visible rows once per tree change rather than once per frame.
    pub(super) fn rebuild_tree(&mut self) {
        let visible = self.visible_files();
        self.code.hidden = self.code.files.len().saturating_sub(visible.len());
        let mut out = vec![];
        let mut emitted = HashSet::new();
        'file: for i in visible {
            let path = &self.code.files[i].path;
            let mut depth = 0;
            if self.tree {
                for (end, _) in path.match_indices('/') {
                    let dir = &path[..end];
                    if emitted.insert(dir) {
                        out.push(ListRow::Dir(dir.to_owned(), depth));
                    }
                    if self.code.collapsed.contains(dir) {
                        continue 'file;
                    }
                    depth += 1;
                }
            }
            out.push(ListRow::File(i, depth));
        }
        self.code.rows = out.into();
        self.list_cursor = self.list_cursor.min(self.code.rows.len().saturating_sub(1));
    }

    pub(super) fn reveal_file(&mut self, i: usize) {
        if !self.tree {
            return;
        }
        let path = &self.code.files[i].path;
        let mut changed = false;
        for (end, _) in path.match_indices('/') {
            changed |= self.code.collapsed.remove(&path[..end]);
        }
        if changed {
            self.rebuild_tree();
        }
    }

    fn cache_source(&mut self) {
        if let Some(mut view) = self.view.take() {
            if view.hl_gen != 0 {
                self.highlights.cancel();
            }
            view.selection = None;
            // Rows include annotations which may be edited while another file is active.
            view.rows = Vec::new();
            if view.diff.lines.len() < 50_000 && view.hl_gen == 0 {
                self.code.cache.put(
                    view.file_idx,
                    Cached {
                        view,
                        markers: std::mem::take(&mut self.code.markers),
                        size: self.code.size.take(),
                    },
                );
            }
        }
    }

    pub(super) fn open_source(&mut self, idx: usize) {
        self.code.cancel_preview();
        self.screen = Screen::FileDiff;
        if self.view.as_ref().is_some_and(|v| v.file_idx == idx) {
            return;
        }
        if let Some(cached) = self.code.cache.pop(&idx) {
            self.cache_source();
            self.display_source(cached);
            return;
        }
        let preview = Preview::load(
            &self.session.git,
            &self.session.resolved,
            &self.code.files[idx],
            self.ignore_ws,
            &AtomicBool::new(false),
        );
        if !self.finish_source(idx, preview) {
            self.cache_source();
            self.screen = Screen::FileList;
        }
    }

    fn finish_source(&mut self, idx: usize, result: Result<Preview>) -> bool {
        let path = self.code.files[idx].path.clone();
        let Preview {
            diff,
            markers,
            size,
        } = match result {
            Ok(data) => data,
            Err(e) => {
                self.set_message(format!("Cannot open {path}: {e}"));
                return false;
            }
        };
        self.cache_source();
        let (hl, hl_gen) = self.start_highlight(&path, &diff);
        let view = DiffView {
            file_idx: idx,
            diff,
            hl,
            hl_gen,
            expanded: HashSet::new(),
            rows: Vec::new(),
            cursor: 0,
            scroll: 0,
            selection: None,
            words: HashMap::new(),
        };
        self.display_source(Cached {
            view,
            markers,
            size,
        });
        true
    }

    fn display_source(&mut self, cached: Cached) {
        self.hscroll = 0;
        self.code.markers = cached.markers;
        self.code.size = cached.size;
        self.view = Some(cached.view);
        self.side = Side::New;
        self.rebuild_rows(None);
    }

    pub fn poll_preview(&mut self) {
        if self.checkout_changed || !self.code.active || self.screen != Screen::FileList {
            return;
        }
        if let Some((idx, rx)) = self.code.loading.take() {
            match rx.try_recv() {
                Ok(result) if self.selected_file() == Some(idx) => {
                    self.finish_source(idx, result);
                }
                Err(TryRecvError::Empty) => self.code.loading = Some((idx, rx)),
                _ => (),
            }
        }
        let Some((idx, when)) = self.code.preview else {
            return;
        };
        if when > Instant::now() {
            return;
        }
        self.code.preview = None;
        if self.selected_file() != Some(idx) {
            return;
        }
        if self.bg_tx.is_none()
            || self.code.cache.contains(&idx)
            || self.view.as_ref().is_some_and(|v| v.file_idx == idx)
        {
            self.open_source(idx);
            self.screen = Screen::FileList;
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.code.loading = Some((idx, rx));
        let git = self.session.git.clone();
        let resolved = self.session.resolved.clone();
        let file = self.code.files[idx].clone();
        let ignore_ws = self.ignore_ws;
        self.code.worker.submit(move |cancelled| {
            let _ = tx.send(Preview::load(&git, &resolved, &file, ignore_ws, cancelled));
        });
    }

    pub(super) fn code_key(&mut self, key: KeyEvent) -> bool {
        use KeyCode::*;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let tree_focus = self.screen == Screen::FileList;
        let page = (self.viewport.0 as isize / 2).max(1);
        match key.code {
            Char('T') => {
                let current = self.selected_file();
                self.tree = !self.tree;
                self.rebuild_tree();
                if let Some(i) = current {
                    self.sync_list_cursor(i);
                }
                if tree_focus {
                    self.sync_preview();
                }
                return true;
            }
            Char('b') => {
                self.sidebar = Some(!self.sidebar_on());
                if tree_focus && self.view.is_some() {
                    self.screen = Screen::FileDiff;
                }
                return true;
            }
            Char('W') if tree_focus => {
                self.wrap = !self.wrap;
                return true;
            }
            Char('s' | 'w' | 'F' | 'm' | '{' | '}') if !ctrl => return true,
            Char('h' | 'l') | Left | Right if !tree_focus => return true,
            _ if !tree_focus => return false,
            _ => (),
        }
        let delta = match key.code {
            Char('j') | Down => 1,
            Char('k') | Up => -1,
            Char('g') | Home => -isize::MAX,
            Char('G') | End => isize::MAX,
            Char('d') if ctrl => page,
            Char('u') if ctrl => -page,
            PageDown => page * 2,
            PageUp => -page * 2,
            Char('h' | 'l') | Left | Right | Enter => {
                let closing = matches!(key.code, Char('h') | Left);
                if let Some(ListRow::Dir(dir, _)) = self.code.rows.get(self.list_cursor).cloned() {
                    if closing {
                        self.code.collapsed.insert(dir);
                    } else {
                        self.code.collapsed.remove(&dir);
                    }
                    self.rebuild_tree();
                    self.sync_preview();
                    return true;
                }
                if !closing {
                    return false;
                }
                if let Some(i) = self.selected_file()
                    && let Some((dir, _)) = self.files()[i].path.rsplit_once('/')
                    && let Some(pos) = self
                        .code
                        .rows
                        .iter()
                        .position(|r| matches!(r,ListRow::Dir(d,_) if d==dir))
                {
                    self.list_cursor = pos;
                    self.sync_preview();
                }
                return true;
            }
            _ => return false,
        };
        self.list_cursor = self
            .list_cursor
            .saturating_add_signed(delta)
            .min(self.code.rows.len().saturating_sub(1));
        self.sync_preview();
        true
    }

    pub(super) fn sync_preview(&mut self) {
        let selected = self.selected_file();
        self.code.cancel_preview();
        if self
            .view
            .as_ref()
            .is_some_and(|v| Some(v.file_idx) == selected)
        {
            return;
        }
        self.cache_source();
        if self.screen != Screen::FileList {
            let screen = self.screen;
            if let Some(i) = selected {
                self.open_source(i);
            } else {
                self.screen = Screen::FileList;
            }
            if screen == Screen::AnnotationList {
                self.screen = screen;
            }
            return;
        }
        let wait = if self.bg_tx.is_some() {
            Duration::from_millis(70)
        } else {
            Duration::ZERO
        };
        self.code.preview = selected.map(|i| (i, Instant::now() + wait));
        self.poll_preview();
    }
}
