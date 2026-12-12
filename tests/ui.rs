//! UI tests: drive the App with key events and snapshot the rendered buffer.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

use redmark::annotation::{Anchor, AnnState, Store};
use redmark::config::Config;
use redmark::git::Git;
use redmark::model::Side;
use redmark::runner::SystemRunner;
use redmark::session::Session;
use redmark::target::ReviewTarget;
use redmark::tui::app::{App, Screen};
use redmark::tui::view;

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "init.defaultBranch=main",
        ])
        .args(args)
        .current_dir(dir)
        .status()
        .unwrap()
        .success();
    assert!(ok);
}

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn setup() -> (tempfile::TempDir, App) {
    let d = tempfile::tempdir().unwrap();
    let r = d.path();
    git(r, &["init", "-q"]);
    let body: String = (1..=30).map(|i| format!("    let v{i} = {i};\n")).collect();
    write(r, "src/main.rs", &format!("fn main() {{\n{body}}}\n"));
    write(r, "Cargo.lock", "# lock\n");
    write(r, "tests/it.rs", "#[test]\nfn t() {}\n");
    git(r, &["add", "."]);
    git(r, &["commit", "-qm", "init"]);
    let body2 = body
        .replace("let v15 = 15;", "let v15 = compute(15);")
        .replace("    let v20 = 20;\n", "");
    write(
        r,
        "src/main.rs",
        &format!("fn main() {{\n{body2}    finish();\n}}\n"),
    );
    write(r, "Cargo.lock", "# lock v2\n");
    write(r, "tests/it.rs", "#[test]\nfn t() { assert!(true) }\n");
    write(r, "README.md", "# hi\n");

    let g = Git::open(Arc::new(SystemRunner), r).unwrap();
    let session = Session::load(g.clone(), ReviewTarget::Working, false).unwrap();
    let cfg = Config {
        osc52: false,
        system_clipboard: false,
        ..Default::default()
    };
    let store = Store::load(Store::file_path(&g.git_dir().unwrap(), "working")).unwrap();
    let app = App::new(session, cfg, store, None, None).unwrap();
    (d, app)
}

fn render(app: &mut App, w: u16, h: u16) -> String {
    let mut t = Terminal::new(TestBackend::new(w, h)).unwrap();
    t.draw(|f| view::draw(f, app)).unwrap();
    t.backend().to_string()
}

fn key(app: &mut App, c: KeyCode) {
    app.on_key(KeyEvent::new(c, KeyModifiers::NONE));
}
fn ctrl(app: &mut App, c: char) {
    app.on_key(KeyEvent::new(KeyCode::Char(c), KeyModifiers::CONTROL));
}
fn typ(app: &mut App, s: &str) {
    for c in s.chars() {
        key(app, KeyCode::Char(c));
    }
}

#[test]
fn file_list_hides_lock_and_toggles_tests() {
    let (_d, mut app) = setup();
    insta::assert_snapshot!("file_list", render(&mut app, 100, 10));
    assert_eq!(app.hidden_count(), 1); // Cargo.lock
    key(&mut app, KeyCode::Char('t'));
    assert_eq!(app.hidden_count(), 2); // + tests/it.rs
}

#[test]
fn file_diff_inline_split_full() {
    let (_d, mut app) = setup();
    // Open src/main.rs (second visible row after README.md).
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.screen, Screen::FileDiff);
    insta::assert_snapshot!("diff_inline_hunks", render(&mut app, 100, 24));
    key(&mut app, KeyCode::Char('s'));
    insta::assert_snapshot!("diff_split_hunks", render(&mut app, 100, 24));
    key(&mut app, KeyCode::Char('F'));
    let full = render(&mut app, 100, 40);
    assert!(!full.contains("unchanged lines"));
}

#[test]
fn annotate_copy_and_persist() {
    let (d, mut app) = setup();
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    // Cursor starts on the first change (the v15 deletion/addition pair).
    key(&mut app, KeyCode::Char('j')); // move to the added line in inline view
    key(&mut app, KeyCode::Char('a'));
    typ(&mut app, "Why compute() here?");
    ctrl(&mut app, 's');
    assert!(app.overlay.is_none());
    let anns = &app.store.data.annotations;
    assert_eq!(anns.len(), 1);
    let a = &anns[0];
    assert_eq!(a.state, AnnState::Draft);
    match &a.anchor {
        Anchor::Line {
            side,
            start,
            end,
            snapshot,
        } => {
            assert_eq!((*side, *start, *end), (Side::New, 16, 16));
            assert_eq!(snapshot, &vec!["    let v15 = compute(15);".to_string()]);
        }
        _ => panic!("expected line anchor"),
    }
    let screen = render(&mut app, 100, 24);
    assert!(screen.contains("● #1 draft"), "{screen}");

    // File annotation from the list.
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('A'));
    typ(&mut app, "Revert this file");
    ctrl(&mut app, 's');
    let fb = app.feedback_for(&app.draft_ids());
    insta::assert_snapshot!("feedback", fb);

    // Persisted to <git-dir>/redmark/working.json.
    let store = Store::load(Store::file_path(&d.path().join(".git"), "working")).unwrap();
    assert_eq!(store.data.annotations.len(), 2);
}

#[test]
fn range_selection_cannot_cross_gap() {
    let (_d, mut app) = setup();
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('V'));
    key(&mut app, KeyCode::Char('G'));
    key(&mut app, KeyCode::Char('a'));
    assert!(app.overlay.is_none());
    assert!(app.current_message().unwrap_or("").contains("collapsed"));
}

#[test]
fn viewed_mark_and_outdated_after_change() {
    let (d, mut app) = setup();
    key(&mut app, KeyCode::Char('v')); // README.md viewed
    assert!(app.is_viewed("README.md"));
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('a'));
    typ(&mut app, "x");
    ctrl(&mut app, 's');
    // Agent edits both files.
    write(d.path(), "README.md", "# changed\n");
    let src = std::fs::read_to_string(d.path().join("src/main.rs")).unwrap();
    write(
        d.path(),
        "src/main.rs",
        &src.replace("compute(15)", "compute2(15)"),
    );
    app.on_fs_change();
    assert!(app.changes_pending);
    key(&mut app, KeyCode::Char('R'));
    assert!(!app.is_viewed("README.md"));
    let id = app.store.data.annotations[0].id;
    assert!(app.outdated.contains(&id));
    assert!(app.changed_since_load.contains("README.md"));
}

#[test]
fn horizontal_scroll_shifts_long_lines() {
    let (d, mut app) = setup();
    let long = format!("{}TAIL_MARKER\n", "x".repeat(150));
    write(d.path(), "README.md", &long);
    key(&mut app, KeyCode::Char('R'));
    key(&mut app, KeyCode::Enter); // README.md is first
    let before = render(&mut app, 100, 10);
    assert!(!before.contains("TAIL_MARKER"));
    for _ in 0..10 {
        key(&mut app, KeyCode::Char('L'));
    }
    assert_eq!(app.hscroll, 80);
    let after = render(&mut app, 100, 10);
    assert!(after.contains("TAIL_MARKER"), "{after}");
    key(&mut app, KeyCode::Char('0'));
    assert_eq!(app.hscroll, 0);
}

#[test]
fn background_highlight_is_applied_by_generation() {
    let (_d, mut app) = setup();
    let (tx, rx) = std::sync::mpsc::channel();
    app.bg_tx = Some(tx);
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    assert!(app.view.as_ref().unwrap().hl.colors.is_empty());
    let msg = rx.recv_timeout(std::time::Duration::from_secs(10)).unwrap();
    let redmark::tui::Msg::Highlighted(gen_id, hl) = msg else {
        panic!("unexpected msg")
    };
    // A stale generation is ignored.
    app.on_highlighted(
        gen_id + 100,
        redmark::tui::highlight::Highlighted::default(),
    );
    assert!(app.view.as_ref().unwrap().hl.colors.is_empty());
    app.on_highlighted(gen_id, hl);
    assert!(!app.view.as_ref().unwrap().hl.colors.is_empty());
}

#[test]
fn cycle_target_switches_store_and_files() {
    let (d, mut app) = setup();
    // Commit everything on a feature branch so Branch Changes has content.
    git(d.path(), &["checkout", "-q", "-b", "feat"]);
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-qm", "agent"]);
    write(d.path(), "extra.txt", "uncommitted\n");
    key(&mut app, KeyCode::Char('m'));
    assert_eq!(app.session.label, "Branch Changes: main...feat");
    assert!(app.session.files.iter().all(|f| f.path != "extra.txt"));
    key(&mut app, KeyCode::Char('m'));
    assert!(app.session.label.ends_with("+ uncommitted"));
    assert!(app.session.files.iter().any(|f| f.path == "extra.txt"));
    key(&mut app, KeyCode::Char('m'));
    assert!(app.session.label.starts_with("Working Changes"));
    assert!(app.store.path().ends_with("working.json"));
}

#[test]
fn theme_picker_previews_applies_and_reverts() {
    let (_d, mut app) = setup();
    assert_eq!(app.theme.name, "terminal");
    // Open picker with Ctrl-T.
    ctrl(&mut app, 't');
    let popup = render(&mut app, 100, 24);
    assert!(popup.contains("theme"), "{popup}");
    assert!(popup.contains("tokyo-night"), "{popup}");
    // Move down → live preview switches to "dark".
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.theme.name, "dark");
    // Esc reverts to "terminal".
    key(&mut app, KeyCode::Esc);
    assert_eq!(app.theme.name, "terminal");
    assert!(app.overlay.is_none());
    // Open again, move to "light", Enter applies.
    ctrl(&mut app, 't');
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('j'));
    assert_eq!(app.theme.name, "light");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.theme.name, "light");
    assert!(app.overlay.is_none());
}

#[test]
fn soft_wrap_reveals_long_lines() {
    let (d, mut app) = setup();
    let long = format!("{}WRAP_TAIL\n", "x".repeat(140));
    write(d.path(), "README.md", &long);
    key(&mut app, KeyCode::Char('R'));
    key(&mut app, KeyCode::Enter);
    let off = render(&mut app, 80, 10);
    assert!(!off.contains("WRAP_TAIL"));
    key(&mut app, KeyCode::Char('W'));
    assert!(app.wrap);
    let on = render(&mut app, 80, 10);
    assert!(on.contains("WRAP_TAIL"), "{on}");
    assert!(on.contains("wrap"), "{on}");
}

#[test]
fn global_note_sorts_first_in_feedback_and_list() {
    let (_d, mut app) = setup();
    key(&mut app, KeyCode::Char('A'));
    typ(&mut app, "file comment");
    ctrl(&mut app, 's');
    key(&mut app, KeyCode::Char('M'));
    typ(&mut app, "overall direction");
    ctrl(&mut app, 's');
    let fb = app.feedback_for(&app.draft_ids());
    let idx_global = fb.find("1. (overall)").expect("global first");
    let idx_file = fb.find("2. README.md").expect("file second");
    assert!(idx_global < idx_file);
    key(&mut app, KeyCode::Char('C'));
    let list = render(&mut app, 100, 15);
    assert!(list.contains("(overall)"), "{list}");
}
