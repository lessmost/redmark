use std::process::Command;
use std::sync::Arc;

use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
use ratatui::style::Color;

use redmark::annotation::Store;
use redmark::config::Config;
use redmark::git::Git;
use redmark::patch::MAX_PATCH_BYTES;
use redmark::runner::SystemRunner;
use redmark::session::Session;
use redmark::target::ReviewTarget;
use redmark::tui::app::App;
use redmark::tui::view;

fn setup(contents: &str) -> (tempfile::TempDir, App) {
    let dir = tempfile::tempdir().unwrap();
    let status = Command::new("git")
        .args(["init", "-q"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::write(dir.path().join("sample"), contents).unwrap();
    let git = Git::open(Arc::new(SystemRunner), dir.path()).unwrap();
    let session = Session::load_code(git, ReviewTarget::Working, false).unwrap();
    let store = Store::load(Store::file_path(
        &session.git.git_dir().unwrap(),
        &session.identity,
    ))
    .unwrap();
    let mut app = App::new(session, Config::default(), store, None, None).unwrap();
    app.enter_code(Some(1)).unwrap();
    app.theme.cursor_bg = Some(Color::Magenta);
    (dir, app)
}

fn key(app: &mut App, code: KeyCode) {
    app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
}

fn annotate(app: &mut App, shortcut: char, text: &str) {
    key(app, KeyCode::Char(shortcut));
    for c in text.chars() {
        key(app, KeyCode::Char(c));
    }
    app.on_key(KeyEvent::new(KeyCode::Char('s'), KeyModifiers::CONTROL));
}

fn render(app: &mut App, height: u16) -> Terminal<TestBackend> {
    let mut terminal = Terminal::new(TestBackend::new(76, height)).unwrap();
    terminal.draw(|f| view::draw(f, app)).unwrap();
    terminal
}

#[test]
fn binary_notice_and_file_annotation_are_visible_in_both_views() {
    let (_dir, mut app) = setup("\0data");
    let empty = render(&mut app, 8);
    assert!(
        empty
            .backend()
            .to_string()
            .contains("Binary file · sample · 5 bytes")
    );
    key(&mut app, KeyCode::Char('a'));
    assert!(app.overlay.is_none());
    assert!(app.selection_anchor().is_err());
    annotate(&mut app, 'A', "Check encoding");
    for notice in [
        "Binary file · sample · 5 bytes",
        "Binary file changed (sample)",
    ] {
        let terminal = render(&mut app, 8);
        let text = terminal.backend().to_string();
        assert!(
            text.contains(notice) && text.contains("Check encoding"),
            "{text}"
        );
        assert_eq!(app.annotation_at_cursor(), Some(1));
        assert_eq!(terminal.backend().buffer()[(0, 2)].bg, Color::Magenta);
        assert!(app.selection_anchor().is_err());
        key(&mut app, KeyCode::Tab);
    }
}

#[test]
fn growing_past_the_limit_keeps_line_annotations_and_scrolls_below_the_notice() {
    let (dir, mut app) = setup("first\n");
    annotate(&mut app, 'a', "Original line");
    std::fs::write(dir.path().join("sample"), "x".repeat(MAX_PATCH_BYTES + 1)).unwrap();
    app.reload();
    annotate(&mut app, 'A', "File note");
    app.goto_annotation("sample", 1);
    let terminal = render(&mut app, 9);
    let text = terminal.backend().to_string();
    assert!(
        text.contains("File too large to display · sample"),
        "{text}"
    );
    assert!(
        text.contains("Original line") && text.contains("File note"),
        "{text}"
    );
    assert_eq!(app.annotation_at_cursor(), Some(1));
    assert!(app.selection_anchor().is_err());

    key(&mut app, KeyCode::Char('G'));
    let terminal = render(&mut app, 4);
    let text = terminal.backend().to_string();
    assert!(
        text.contains("File too large") && text.contains("Original line"),
        "{text}"
    );
    assert_eq!(terminal.backend().buffer()[(0, 2)].bg, Color::Magenta);

    let tiny = render(&mut app, 3);
    assert!(tiny.backend().to_string().contains("Original line"));
    assert_eq!(tiny.backend().buffer()[(0, 1)].bg, Color::Magenta);

    key(&mut app, KeyCode::Tab);
    assert!(!app.code.active);
    let text = render(&mut app, 9).backend().to_string();
    assert!(
        text.contains("File too large") && text.contains("Original line"),
        "{text}"
    );
    assert!(app.selection_anchor().is_err());
}
