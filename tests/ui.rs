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
    let store = Store::load(Store::file_path(&g.git_dir().unwrap(), &session.identity)).unwrap();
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

fn code_app(root: &Path, reference: Option<&str>, scopes: &[&str]) -> App {
    let git = Git::open(Arc::new(SystemRunner), root).unwrap();
    let target = ReviewTarget::review(&git, reference).unwrap();
    let mut session = Session::load_code(git, target, false).unwrap();
    let line = session
        .set_scope(&scopes.iter().map(|s| s.to_string()).collect::<Vec<_>>())
        .unwrap();
    let store = Store::load(Store::file_path(
        &session.git.git_dir().unwrap(),
        &session.identity,
    ))
    .unwrap();
    let mut app = App::new(session, Config::default(), store, None, None).unwrap();
    app.enter_code(line).unwrap();
    app
}

#[test]
fn unchanged_source_and_patch_share_drafts_not_progress() {
    let (d, mut app) = setup();
    git(d.path(), &["add", "tests/it.rs"]);
    git(d.path(), &["commit", "-qm", "tests"]);
    app.reload();
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    key(&mut app, KeyCode::Char('v'));
    key(&mut app, KeyCode::Char('j')); // added side of the replacement
    key(&mut app, KeyCode::Char('a'));
    typ(&mut app, "Review call");
    ctrl(&mut app, 's');
    key(&mut app, KeyCode::Tab);
    assert!(app.code.active);
    assert_eq!(app.search_location(), Some(("src/main.rs".into(), 16)));
    assert!(!app.is_viewed("src/main.rs"));
    assert!(app.filter.hidden.is_empty());
    assert!(render(&mut app, 110, 24).contains("compute(15)"));
    ctrl(&mut app, 'p');
    typ(&mut app, "it.rs:1");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.search_location(), Some(("tests/it.rs".into(), 1)));
    key(&mut app, KeyCode::Char('V'));
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Char('a'));
    typ(&mut app, "Test this");
    ctrl(&mut app, 's');
    key(&mut app, KeyCode::Char('v'));
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.search_location(), Some(("src/main.rs".into(), 16)));
    assert!(app.is_viewed("src/main.rs"));
    assert!(app.filter.hidden.contains("lock"));
    let text = app.feedback_for(&app.draft_ids());
    assert!(
        text.contains("tests/it.rs:1-2") && text.contains("src/main.rs:16"),
        "{text}"
    );
    app.reload();
    assert!(app.outdated.is_empty());
    app.goto_annotation("tests/it.rs", 2);
    assert!(app.code.active && app.is_viewed("tests/it.rs"));
    assert_eq!(app.annotation_at_cursor(), Some(2));
    write(d.path(), "tests/it.rs", "new content\n");
    app.reload();
    assert!(app.outdated.contains(&2));
    assert!(!app.is_viewed("tests/it.rs"));
}

#[test]
fn clean_branch_scope_and_tree_work_without_a_patch() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), Some("main"), &["src/"]);
    let wide = render(&mut app, 110, 20);
    assert!(
        wide.contains("main.rs") && wide.contains("fn main()"),
        "{wide}"
    );
    assert!(!wide.contains("Cargo.lock"));
    assert_eq!(app.screen, Screen::FileList);
    key(&mut app, KeyCode::Char('h'));
    key(&mut app, KeyCode::Char('h'));
    assert_eq!(app.list_rows().len(), 1);
    key(&mut app, KeyCode::Char('l'));
    key(&mut app, KeyCode::Char('j'));
    key(&mut app, KeyCode::Enter);
    assert!(render(&mut app, 55, 20).contains("fn main()"));
    key(&mut app, KeyCode::Tab);
    assert!(!app.code.active);
    assert!(render(&mut app, 110, 20).contains("Tab to browse code"));
    key(&mut app, KeyCode::Tab);
    assert!(app.code.active);
    app.store.add("src/main.rs", Anchor::File, "first".into());
    app.store.add("tests/it.rs", Anchor::File, "second".into());
    key(&mut app, KeyCode::Char('C'));
    assert!(render(&mut app, 110, 20).contains("outside scope"));
    key(&mut app, KeyCode::Char('o'));
    assert_eq!(app.ordered_annotations().len(), 1);
    assert_eq!(app.draft_ids().len(), 2);
    assert!(app.feedback_for(&app.draft_ids()).contains("second"));
}

#[test]
fn revision_jump_and_reload_never_use_the_worktree() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), Some("HEAD"), &["src/main.rs:16"]);
    assert_eq!(app.screen, Screen::FileDiff);
    assert_eq!(app.selection_anchor().unwrap().2, 16);
    assert!(render(&mut app, 110, 25).contains("v15 = 15;"));
    write(d.path(), "src/main.rs", "other version\n");
    app.reload();
    assert!(render(&mut app, 110, 25).contains("v15 = 15;"));
    key(&mut app, KeyCode::Char(':'));
    typ(&mut app, "8");
    key(&mut app, KeyCode::Enter);
    assert_eq!(app.selection_anchor().unwrap().2, 8);
    ctrl(&mut app, 'o');
    assert_eq!(app.selection_anchor().unwrap().2, 16);
}

#[test]
fn slow_preview_cancels_before_body_read_and_only_runs_latest_selection() {
    use redmark::runner::{CommandRunner, Output};
    use std::sync::{Mutex, mpsc};
    use std::time::{Duration, Instant};
    struct SlowGit {
        started: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
        bodies: Mutex<usize>,
    }
    impl CommandRunner for SlowGit {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            input: Option<&[u8]>,
        ) -> anyhow::Result<Output> {
            if args.contains(&"--batch-check") {
                self.started.send(())?;
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))?;
            } else if args.contains(&"blob") {
                *self.bodies.lock().unwrap() += 1;
            }
            SystemRunner.run(program, args, cwd, input)
        }
    }
    let (d, _) = setup();
    let mut app = code_app(d.path(), Some("main"), &[]);
    let (started, calls) = mpsc::channel();
    let (release, gate) = mpsc::channel();
    let slow = Arc::new(SlowGit {
        started,
        release: Mutex::new(gate),
        bodies: Mutex::new(0),
    });
    app.session.git = Git::open(slow.clone(), d.path()).unwrap();
    app.bg_tx = Some(mpsc::channel().0);
    typ(&mut app, "TG"); // flat list, tests/it.rs
    std::thread::sleep(Duration::from_millis(90));
    app.poll_preview();
    calls.recv_timeout(Duration::from_secs(2)).unwrap();
    typ(&mut app, "k"); // src/main.rs while the previous metadata lookup is blocked
    std::thread::sleep(Duration::from_millis(90));
    app.poll_preview();
    assert!(calls.recv_timeout(Duration::from_millis(100)).is_err());
    release.send(()).unwrap();
    release.send(()).unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while app.view.is_none() && Instant::now() < deadline {
        app.poll_preview();
        std::thread::sleep(Duration::from_millis(5));
    }
    let idx = app.view.as_ref().unwrap().file_idx;
    assert_eq!(app.files()[idx].path, "src/main.rs");
    assert_eq!(*slow.bodies.lock().unwrap(), 1);
}

#[test]
fn pending_previews_do_not_override_explicit_navigation() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &[]);
    app.bg_tx = Some(std::sync::mpsc::channel().0);
    key(&mut app, KeyCode::Char('G'));
    std::thread::sleep(std::time::Duration::from_millis(90));
    app.poll_preview(); // start a background load
    app.search_jump("src/main.rs", 16);
    app.poll_preview();
    assert_eq!(app.search_location(), Some(("src/main.rs".into(), 16)));
    app.bg_tx = None;
    app.search_jump("Cargo.lock", 1);
    app.search_jump("README.md", 1);
    app.search_jump("Cargo.lock", 1);
    assert!(render(&mut app, 100, 12).contains("lock v2"));
    write(d.path(), "Cargo.lock", "# new lock\n");
    app.reload();
    assert!(render(&mut app, 100, 12).contains("new lock"));
}

#[test]
fn only_browser_submit_sends_and_failure_preserves_drafts() {
    use redmark::rex::{Candidate, RexCli};
    use redmark::runner::{CommandRunner, Output};
    use std::sync::Mutex;
    #[derive(Default)]
    struct Delivery(Mutex<Vec<String>>);
    impl CommandRunner for Delivery {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            _: &Path,
            input: Option<&[u8]>,
        ) -> anyhow::Result<Output> {
            assert_eq!(program, "fake-rex");
            assert_eq!(args, ["send", "-b", "test", "--submit"]);
            let mut calls = self.0.lock().unwrap();
            calls.push(String::from_utf8(input.unwrap().to_vec()).unwrap());
            Ok(Output {
                status: i32::from(calls.len() == 1),
                ..Default::default()
            })
        }
    }
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &["src/main.rs:16"]);
    let delivery = Arc::new(Delivery::default());
    app.rex = Some(RexCli::new(delivery.clone(), "fake-rex", None, d.path()));
    app.agent_block = Some(Candidate {
        id: "test".into(),
        label: "test".into(),
        process: String::new(),
        cwd: String::new(),
        is_agent: true,
        in_checkout: true,
    });
    app.store
        .add("README.md", Anchor::File, "existing note".into());
    ctrl(&mut app, 'p');
    key(&mut app, KeyCode::Esc);
    key(&mut app, KeyCode::Char('a'));
    typ(&mut app, "source note");
    ctrl(&mut app, 's');
    assert!(delivery.0.lock().unwrap().is_empty());
    let block = app.agent_block.clone();
    ctrl(&mut app, 's');
    assert_eq!(app.draft_ids().len(), 2);
    assert!(app.agent_block.is_none()); // a failed destination must be reselected
    app.agent_block = block;
    ctrl(&mut app, 's');
    assert!(app.draft_ids().is_empty());
    let calls = delivery.0.lock().unwrap();
    assert_eq!(calls.len(), 2);
    assert!(calls[1].contains("existing note") && calls[1].contains("source note"));
}

#[test]
fn deleted_file_round_trip_returns_to_the_original_old_line() {
    let (d, mut app) = setup();
    git(d.path(), &["rm", "-qf", "src/main.rs"]);
    app.reload();
    app.open_file(app.session.find("src/main.rs").unwrap());
    app.move_cursor(7);
    let before = app.selection_anchor().unwrap();
    assert_eq!(before.1, Side::Old);
    key(&mut app, KeyCode::Tab);
    assert!(app.code.active);
    assert!(!app.files().iter().any(|f| f.path == "src/main.rs"));
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.selection_anchor().unwrap(), before);
}

#[test]
fn rejected_checkout_blocks_lazy_reads_and_preserves_unsaved_text() {
    let (d, mut app) = setup();
    app.search_jump("src/main.rs", 1);
    let original = app.search_location();
    git(d.path(), &["checkout", "-qb", "another"]);
    typ(&mut app, "R]a");
    assert!(app.current_message().unwrap().contains("Checkout changed"));
    assert_eq!(app.search_location(), original);
    assert!(app.overlay.is_none());
    git(d.path(), &["checkout", "-q", "main"]);
    typ(&mut app, "Rakeep draft");
    git(d.path(), &["checkout", "-q", "another"]);
    ctrl(&mut app, 's');
    assert!(app.overlay.is_some());
    assert!(app.store.data.annotations.is_empty());
    git(d.path(), &["checkout", "-q", "main"]);
    ctrl(&mut app, 's');
    assert_eq!(app.store.get(1).unwrap().body, "keep draft");
}

#[test]
fn auto_reload_defers_while_typing_in_pickers() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &["src/main.rs"]);
    app.cfg.auto_reload = true;
    for shortcut in ['p', 'f'] {
        ctrl(&mut app, shortcut);
        typ(&mut app, "src");
        app.on_fs_change();
        assert!(app.changes_pending);
        typ(&mut app, "qP");
        assert!(!app.quit && app.overlay.is_none());
        assert!(render(&mut app, 110, 24).contains("srcqP"));
        key(&mut app, KeyCode::Esc);
        assert!(!app.changes_pending);
    }
}

#[test]
fn placeholders_ignore_patch_navigation() {
    let (d, _) = setup();
    write(d.path(), "binary", "\0data");
    write(d.path(), "large", "");
    std::fs::File::options()
        .write(true)
        .open(d.path().join("large"))
        .unwrap()
        .set_len(6 * 1024 * 1024)
        .unwrap();
    for path in ["binary", "large"] {
        let mut app = code_app(d.path(), None, &[path]);
        typ(&mut app, "{}");
        assert!(app.view.as_ref().unwrap().rows.is_empty());
    }
}

#[test]
fn scope_limits_next_and_previous_but_not_the_annotation_list() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), Some("main"), &["src/main.rs:4"]);
    app.store.add("Cargo.lock", Anchor::File, "before".into());
    let inside = app.store.add("src/main.rs", Anchor::File, "inside".into());
    app.store.add("tests/it.rs", Anchor::File, "after".into());
    for c in ['n', 'N'] {
        app.search_jump("src/main.rs", 4);
        key(&mut app, KeyCode::Char(c));
        assert_eq!(app.annotation_at_cursor(), Some(inside));
    }
    typ(&mut app, "C");
    assert_eq!(app.ordered_annotations().len(), 3);
    assert_eq!(app.draft_ids().len(), 3);
}

#[test]
fn returning_from_hidden_quick_open_resyncs_preview_and_file_actions() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &["src", "tests"]);
    typ(&mut app, "t");
    for back in [KeyCode::Esc, KeyCode::Char('q')] {
        ctrl(&mut app, 'p');
        typ(&mut app, "it.rs");
        key(&mut app, KeyCode::Enter);
        assert_eq!(app.search_location().unwrap().0, "tests/it.rs");
        key(&mut app, back);
        assert_eq!(app.screen, Screen::FileList);
        assert_eq!(
            app.selected_file(),
            Some(app.view.as_ref().unwrap().file_idx)
        );
        assert!(render(&mut app, 100, 20).contains("fn main()"));
    }
    typ(&mut app, "Avisible");
    ctrl(&mut app, 's');
    assert_eq!(app.store.get(1).unwrap().path, "src/main.rs");
}

#[test]
fn reload_preserves_tree_selection_before_preview_is_ready() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &[]);
    app.bg_tx = Some(std::sync::mpsc::channel().0);
    typ(&mut app, "G");
    assert!(app.view.is_none());
    let expected = app.search_location();
    write(d.path(), "000.txt", "insert before selection\n");
    app.reload();
    assert_eq!(app.search_location(), expected);
    assert_eq!(
        app.selected_file(),
        Some(app.view.as_ref().unwrap().file_idx)
    );
    assert_eq!(app.screen, Screen::FileList);
}

#[test]
fn returning_from_unchanged_source_restores_old_side_and_annotation() {
    let (d, mut app) = setup();
    git(d.path(), &["add", "tests/it.rs"]);
    git(d.path(), &["commit", "-qm", "tests"]);
    app.reload();
    app.open_file(app.session.find("src/main.rs").unwrap());
    let original = app.selection_anchor().unwrap();
    assert_eq!(original.1, Side::Old);
    app.search_jump("tests/it.rs", 1);
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.selection_anchor().unwrap(), original);
    typ(&mut app, "aold note");
    ctrl(&mut app, 's');
    assert_eq!(app.annotation_at_cursor(), Some(1));
    app.search_jump("tests/it.rs", 2);
    key(&mut app, KeyCode::Tab);
    let v = app.view.as_ref().unwrap();
    assert!(matches!(
        v.rows[v.cursor],
        redmark::tui::rows::Row::Body { ann: 1, .. }
    ));
}

#[test]
fn text_search_refreshes_displayed_and_cached_worktree_files() {
    use std::time::{Duration, Instant};
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &[]);
    for (i, path) in ["README.md", "src/main.rs"].iter().enumerate() {
        app.search_jump(path, 1);
        if i == 1 {
            app.search_jump("README.md", 1);
        }
        let term = format!("unique{i}");
        write(d.path(), path, &format!("new\n{term}\n"));
        ctrl(&mut app, 'f');
        typ(&mut app, &term);
        key(&mut app, KeyCode::Enter);
        let deadline = Instant::now() + Duration::from_secs(3);
        while !app
            .current_message()
            .is_some_and(|s| s.starts_with("Match "))
        {
            assert!(Instant::now() < deadline, "search timed out");
            redmark::tui::search::poll(&mut app);
            std::thread::yield_now();
        }
        assert_eq!(app.search_location(), Some((path.to_string(), 2)));
        assert_eq!(app.view.as_ref().unwrap().diff.lines[1].text, term);
        key(&mut app, KeyCode::Esc);
    }
}

#[test]
fn tree_filters_and_hide_viewed_update_preview() {
    let (d, _) = setup();
    let mut app = code_app(d.path(), None, &["src", "tests"]);
    typ(&mut app, "G");
    assert_eq!(app.search_location().unwrap().0, "tests/it.rs");
    typ(&mut app, "t");
    assert_eq!(
        app.selected_file(),
        Some(app.view.as_ref().unwrap().file_idx)
    );
    assert_eq!(app.search_location().unwrap().0, "src/main.rs");
    typ(&mut app, "Afiltered");
    ctrl(&mut app, 's');
    assert_eq!(app.store.get(1).unwrap().path, "src/main.rs");
    app.filter.hide_viewed = true;
    typ(&mut app, "v");
    assert!(app.selected_file().is_none() && app.view.is_none());
}

#[test]
fn deleted_file_preserves_both_locations_from_list_and_patch() {
    let (d, mut app) = setup();
    git(d.path(), &["rm", "-qf", "src/main.rs"]);
    app.reload();
    app.search_jump("tests/it.rs", 2);
    key(&mut app, KeyCode::Tab);
    let deletion = app.session.find("src/main.rs").unwrap();
    app.open_file(deletion);
    app.move_cursor(5);
    let before = app.selection_anchor().unwrap();
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.search_location(), Some(("tests/it.rs".into(), 2)));
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.selection_anchor().unwrap(), before);
    key(&mut app, KeyCode::Esc);
    typ(&mut app, "gj");
    assert_eq!(app.selected_file(), Some(deletion));
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.search_location(), Some(("tests/it.rs".into(), 2)));
    key(&mut app, KeyCode::Tab);
    assert_eq!(app.screen, Screen::FileList);
    assert_eq!(app.selected_file(), Some(deletion));
}

#[test]
fn committed_rename_follows_reviewed_source_and_cursor() {
    for reference in [Some("main"), None] {
        let (d, _) = setup();
        git(d.path(), &["add", "."]);
        git(d.path(), &["commit", "-qm", "baseline"]);
        let mut app = code_app(d.path(), reference, &[]);
        app.search_jump("src/main.rs", 7);
        typ(&mut app, "anote");
        ctrl(&mut app, 's');
        typ(&mut app, "v");
        git(d.path(), &["mv", "src/main.rs", "src/moved.rs"]);
        git(d.path(), &["commit", "-qm", "renamed"]);
        app.reload();
        assert!(app.session.files.is_empty());
        assert_eq!(app.store.get(1).unwrap().path, "src/moved.rs");
        assert!(app.outdated.is_empty());
        assert!(app.is_viewed("src/moved.rs"));
        assert_eq!(app.search_location(), Some(("src/moved.rs".into(), 7)));
    }
}

#[test]
fn viewed_records_the_version_on_screen_in_each_view() {
    for code in [true, false] {
        let (d, mut app) = setup();
        if code {
            app.search_jump("src/main.rs", 1);
        } else {
            app.open_file(app.session.find("src/main.rs").unwrap());
        }
        write(d.path(), "src/main.rs", "unseen\n");
        typ(&mut app, "vR");
        assert!(!app.is_viewed("src/main.rs"));
    }
}

#[cfg(unix)]
#[test]
fn mode_only_change_invalidates_diff_progress_only() {
    use std::os::unix::fs::PermissionsExt;
    let (d, mut app) = setup();
    git(d.path(), &["config", "core.fileMode", "true"]);
    app.open_file(app.session.find("src/main.rs").unwrap());
    typ(&mut app, "v");
    key(&mut app, KeyCode::Tab);
    typ(&mut app, "v");
    std::fs::set_permissions(
        d.path().join("src/main.rs"),
        std::fs::Permissions::from_mode(0o755),
    )
    .unwrap();
    app.reload();
    assert!(app.is_viewed("src/main.rs"));
    key(&mut app, KeyCode::Tab);
    assert!(!app.is_viewed("src/main.rs"));
}

#[test]
fn empty_source_rejects_ranges_and_survives_reload() {
    let (d, _) = setup();
    write(d.path(), "empty.txt", "");
    let mut app = code_app(d.path(), None, &["empty.txt"]);
    typ(&mut app, "{}");
    key(&mut app, KeyCode::Char('a'));
    assert!(app.overlay.is_none());
    app.reload();
    assert!(render(&mut app, 100, 10).contains("Empty file"));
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

    // Persisted to the current branch session.
    let store =
        Store::snapshot(Store::file_path(&d.path().join(".git"), "refs/heads/main")).unwrap();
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
fn cycle_target_changes_comparison_but_keeps_branch_drafts() {
    let (d, mut app) = setup();
    // Commit everything on a feature branch so Branch Changes has content.
    git(d.path(), &["checkout", "-q", "-b", "feat"]);
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-qm", "agent"]);
    write(d.path(), "extra.txt", "uncommitted\n");
    key(&mut app, KeyCode::Char('m'));
    assert_eq!(app.session.label, "Branch Changes: main...feat");
    let branch_store = Store::file_path(&app.session.git.git_dir().unwrap(), "refs/heads/feat");
    assert_eq!(app.store.path(), branch_store);
    key(&mut app, KeyCode::Char('M'));
    typ(&mut app, "keep me");
    ctrl(&mut app, 's');
    assert!(app.session.files.iter().all(|f| f.path != "extra.txt"));
    key(&mut app, KeyCode::Char('m'));
    assert!(app.session.label.ends_with("+ uncommitted"));
    assert!(app.session.files.iter().any(|f| f.path == "extra.txt"));
    key(&mut app, KeyCode::Char('m'));
    assert!(app.session.label.starts_with("Working Changes"));
    assert_eq!(app.store.path(), branch_store);
    assert_eq!(app.store.data.annotations[0].body, "keep me");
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
