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
