//! CLI and source-selection tests using real Git refs and worktrees.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};
use std::sync::Arc;

use redmark::annotation::{Anchor, AnnState, Store};
use redmark::git::{EMPTY_TREE, Git};
use redmark::model::Side;
use redmark::runner::SystemRunner;
use redmark::session::Session;
use redmark::target::{ReviewTarget, Right, choose_target};
use serde_json::{Value, json};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .args([
            "-c",
            "user.name=t",
            "-c",
            "user.email=t@t",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap().trim().to_owned()
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let dir = d.path();
    git(dir, &["init", "-q", "-b", "main"]);
    fs::create_dir(dir.join("src")).unwrap();
    fs::write(dir.join("src/lib.rs"), "first\nsecond\n").unwrap();
    fs::write(dir.join("main"), "same name as a branch\n").unwrap();
    fs::write(
        dir.join(".redmark.toml"),
        "[feedback]\ntemplate = 'Review {target} ({count})'\n",
    )
    .unwrap();
    git(dir, &["add", "."]);
    git(dir, &["commit", "-qm", "initial"]);
    d
}

fn open(dir: &Path) -> Git {
    Git::open(Arc::new(SystemRunner), dir).unwrap()
}

fn review(dir: &Path, reference: Option<&str>) -> Session {
    let g = open(dir);
    let target = ReviewTarget::review(&g, reference).unwrap();
    Session::load_code(g, target, false).unwrap()
}

fn store(dir: &Path, identity: &str) -> Store {
    Store::load(Store::file_path(&open(dir).git_dir().unwrap(), identity)).unwrap()
}

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_redmark"))
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("XDG_CONFIG_HOME", dir.join(".git/empty-config"))
        .output()
        .unwrap()
}

fn success(dir: &Path, args: &[&str]) -> String {
    let out = cli(dir, args);
    assert!(
        out.status.success(),
        "redmark {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(out.stdout).unwrap()
}

fn export(dir: &Path, args: &[&str]) -> Value {
    let mut command = vec!["feedback", "--format", "json"];
    command.extend_from_slice(args);
    serde_json::from_str(&success(dir, &command)).unwrap()
}

fn lines(side: Side) -> Anchor {
    Anchor::Line {
        side,
        start: 1,
        end: 2,
        snapshot: vec!["first".into(), "second".into()],
    }
}

#[test]
fn shared_session_allows_one_writer_and_live_exports() {
    let d = repo();
    let dir = d.path();
    let mut s = store(dir, "refs/heads/main");
    s.add("main", Anchor::File, "keep me".into());
    s.save().unwrap();
    for args in [
        vec!["diff", "--working"],
        vec!["diff", "--base", "main"],
        vec!["review", "HEAD"],
    ] {
        let out = cli(dir, &args);
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("already open"));
    }
    assert_eq!(export(dir, &[])["annotations"][0]["comment"], "keep me");
    drop(s);
    assert_eq!(store(dir, "refs/heads/main").data.annotations.len(), 1);
}

#[test]
fn worktree_reload_rejects_external_checkout_but_explicit_refs_stay_readable() {
    let d = repo();
    let dir = d.path();
    git(dir, &["branch", "-m", "topic"]);
    let mut branch = review(dir, None);
    let mut pinned = review(dir, Some("topic"));
    git(dir, &["checkout", "-q", "--detach"]);
    assert!(branch.reload(false).is_err());
    assert_eq!(branch.identity, "refs/heads/topic");
    let mut detached = review(dir, None);
    let sha = detached.identity.clone();
    git(dir, &["commit", "-qm", "advance", "--allow-empty"]);
    assert!(detached.reload(false).is_err());
    assert_eq!(detached.identity, sha);
    pinned.reload(false).unwrap();
    assert_eq!(pinned.resolved.right, Right::Rev(sha));
}

#[test]
fn feedback_is_scoped_stateful_and_read_only() {
    let d = repo();
    let dir = d.path();
    let mut s = store(dir, "refs/heads/main");
    s.add("src/lib.rs", lines(Side::New), "read both".into());
    s.add("", Anchor::Global, "global".into());
    let sent = s.add("src/lib.rs", Anchor::File, "sent note".into());
    s.mark_sent(&[sent]);
    let done = s.add("main", Anchor::File, "resolved note".into());
    s.get_mut(done).unwrap().state = AnnState::Resolved;
    s.save().unwrap();
    let before = fs::read(s.path()).unwrap();

    let text = success(dir, &["feedback"]);
    assert!(text.starts_with("Review main · working tree"));
    assert!(text.contains("(2)\n\n1. (overall)"));
    assert!(text.contains("2. src/lib.rs:1-2\n   ```rust\n   first\n   second"));
    assert!(!text.contains("sent note") && !text.contains("resolved note"));
    let text = success(dir, &["feedback", "main", "--all"]);
    for label in ["[Draft]", "[Sent]", "[Resolved]", "main (whole file)"] {
        assert!(text.contains(label), "{text}");
    }
    let data = export(dir, &["main", "--all", "--", "src/"]);
    assert_eq!(data["session"], "refs/heads/main");
    assert_eq!(data["annotations"].as_array().unwrap().len(), 2);
    assert_eq!(data["annotations"][0]["state"], "sent");
    let line = &data["annotations"][1];
    assert_eq!(line["kind"], "line");
    assert_eq!(line["side"], "new");
    assert_eq!(line["path"], "src/lib.rs");
    assert_eq!(line["start"], 1);
    assert_eq!(line["end"], 2);
    assert_eq!(line["snapshot"], json!(["first", "second"]));
    assert_eq!(line["state"], "draft");
    assert_eq!(line["comment"], "read both");
    assert_eq!(line["outdated"], false);
    let both = export(dir, &["--all", "--", "src/", "main"]);
    assert_eq!(both["annotations"].as_array().unwrap().len(), 3);
    assert_eq!(both["annotations"][0]["state"], "resolved");
    assert_eq!(export(dir, &["--", "main"])["annotations"], json!([]));
    assert_eq!(fs::read(s.path()).unwrap(), before);
}

#[test]
fn review_and_head_share_identity_but_not_contents() {
    let d = repo();
    let dir = d.path();
    let sha = git(dir, &["rev-parse", "HEAD"]);
    let mut clean = review(dir, None);
    assert_eq!(clean.resolved.right, Right::Worktree);
    assert!(clean.files.is_empty());
    assert_eq!(clean.set_scope(&["src/lib.rs:2".into()]).unwrap(), Some(2));
    let g = open(dir);
    let diff = choose_target(&g, None, None, false)
        .unwrap()
        .resolve(&g)
        .unwrap();
    assert_eq!(diff.right, Right::Rev(sha.clone()));
    let mut s = store(dir, "refs/heads/main");
    s.add("src/lib.rs", lines(Side::New), "draft".into());
    s.save().unwrap();
    fs::write(dir.join("src/lib.rs"), "changed\nsecond\n").unwrap();
    let working = review(dir, None);
    assert_eq!(working.target, ReviewTarget::Working);
    assert_eq!(working.resolved.left, sha);
    let wt = export(dir, &[]);
    let head = export(dir, &["HEAD"]);
    assert_eq!(head["session"], wt["session"]);
    assert_eq!(head["source"], sha);
    assert_eq!(wt["source"], "working tree");
    assert_eq!(head["annotations"][0]["outdated"], false);
    assert_eq!(wt["annotations"][0]["outdated"], true);
    git(dir, &["commit", "-qam", "edit"]);
    assert_eq!(export(dir, &[])["annotations"][0]["comment"], "draft");
    let target = choose_target(&g, None, Some(&sha), true).unwrap();
    let rebased = Session::load(g, target, false).unwrap();
    assert_eq!(rebased.identity, working.identity);
    assert_eq!(rebased.resolved.left, sha);
    assert_eq!(rebased.resolved.right, Right::Worktree);
}

#[test]
fn branches_refresh_but_historical_sessions_are_pinned() {
    let d = repo();
    let dir = d.path();
    let root = git(dir, &["rev-parse", "HEAD"]);
    git(dir, &["tag", "-a", "v1", "-m", "one"]);
    git(dir, &["update-ref", "refs/remotes/origin/main", &root]);
    let mut tag = review(dir, Some("v1"));
    assert_eq!(tag.identity, root);
    assert_eq!(tag.resolved.left, EMPTY_TREE);
    let mut historical = store(dir, &root);
    historical.add("", Anchor::Global, "tag and commit".into());
    historical.save().unwrap();
    assert_eq!(export(dir, &["v1"]), export(dir, &[&root]));
    assert_eq!(export(dir, &["main"])["annotations"], json!([]));
    assert_eq!(
        export(dir, &["origin/main"])["session"],
        "refs/remotes/origin/main"
    );
    git(dir, &["checkout", "-qb", "feat/login"]);
    let mut branch = review(dir, Some("feat/login"));
    fs::write(dir.join("changed"), "work\n").unwrap();
    git(dir, &["add", "changed"]);
    git(dir, &["commit", "-qm", "work"]);
    let tip = git(dir, &["rev-parse", "HEAD"]);
    git(dir, &["tag", "-f", "v1"]);
    assert_eq!(branch.resolved.right, Right::Rev(root.clone()));
    branch.reload(false).unwrap();
    tag.reload(false).unwrap();
    assert_eq!(branch.resolved.right, Right::Rev(tip.clone()));
    assert_eq!(branch.resolved.left, root);
    assert_eq!(tag.resolved.right, Right::Rev(root.clone()));
    assert_eq!(review(dir, Some(&tip)).resolved.left, root);
    fs::write(dir.join("changed"), "dirty\n").unwrap();
    assert_eq!(export(dir, &["main"])["source"], root);
    let missing = cli(dir, &["feedback", "main", "--", "changed"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("changed"));
    assert_eq!(git(dir, &["branch", "--show-current"]), "feat/login");
    assert_eq!(fs::read_to_string(dir.join("changed")).unwrap(), "dirty\n");
}

#[test]
fn detached_unborn_and_missing_base_have_usable_sources() {
    let d = repo();
    let dir = d.path();
    git(dir, &["branch", "-m", "topic"]);
    let sha = git(dir, &["rev-parse", "HEAD"]);
    for reference in [None, Some("topic")] {
        let mut s = review(dir, reference);
        assert!(s.files.is_empty() && s.resolved.unavailable);
        assert!(s.label.contains("diff unavailable"));
        assert!(s.paths().unwrap().iter().any(|p| p == "src/lib.rs"));
    }
    git(dir, &["checkout", "-q", "--detach"]);
    assert_eq!(export(dir, &["HEAD"])["session"], sha);
    assert_eq!(export(dir, &[])["session"], sha);
    git(dir, &["checkout", "--orphan", "new"]);
    let new = review(dir, None);
    assert_eq!(new.identity, "refs/heads/new");
    assert_eq!(new.resolved.left, EMPTY_TREE);
    assert!(ReviewTarget::review(&new.git, Some("HEAD")).is_err());
    git(dir, &["commit", "-qm", "unrelated history"]);
    git(dir, &["branch", "main", &sha]);
    let unrelated = review(dir, Some("new"));
    assert!(unrelated.resolved.unavailable && unrelated.files.is_empty());
    assert!(unrelated.label.contains("no merge base with main"));
}

#[test]
fn worktree_selection_precedes_ref_scope_and_storage() {
    let d = repo();
    let dir = d.path();
    let other = dir.join("linked");
    git(
        dir,
        &[
            "worktree",
            "add",
            "-q",
            "-b",
            "topic",
            other.to_str().unwrap(),
        ],
    );
    fs::write(other.join("only-here"), "linked\n").unwrap();
    let mut linked = store(&other, "refs/heads/topic");
    linked.add("only-here", Anchor::File, "linked draft".into());
    linked.save().unwrap();
    let legacy = open(dir).git_dir().unwrap().join("redmark/working.json");
    fs::create_dir_all(legacy.parent().unwrap()).unwrap();
    fs::write(&legacy, "legacy data").unwrap();
    let data = export(dir, &["--worktree", "topic", "--", "only-here"]);
    assert_eq!(data["annotations"][0]["comment"], "linked draft");
    assert_eq!(
        export(dir, &["--worktree", other.to_str().unwrap(), "HEAD"])["session"],
        "refs/heads/topic"
    );
    assert_eq!(export(dir, &["topic"])["annotations"], json!([]));
    assert_eq!(export(dir, &[])["annotations"], json!([]));
    assert_eq!(fs::read_to_string(legacy).unwrap(), "legacy data");
}

#[test]
fn export_follows_renames_and_checks_the_old_side_without_saving() {
    let d = repo();
    let dir = d.path();
    let mut s = store(dir, "refs/heads/main");
    s.add("src/lib.rs", lines(Side::Old), "old lines".into());
    s.save().unwrap();
    git(dir, &["mv", "src/lib.rs", "moved.rs"]);
    let data = export(dir, &["--", "moved.rs"]);
    let a = &data["annotations"][0];
    assert_eq!(a["path"], "moved.rs");
    assert_eq!(a["side"], "old");
    assert_eq!(a["outdated"], false);
    assert_eq!(Store::snapshot(s.path().to_owned()).unwrap().data, s.data);

    git(dir, &["rm", "-f", "moved.rs"]);
    let deleted = export(dir, &["--", "src/lib.rs"]);
    assert_eq!(deleted["annotations"][0]["outdated"], false);
    let missing = cli(dir, &["review", "--", "main", "src/"]);
    assert!(!missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("path not found in source: src"));
}

fn review_app(dir: &Path, reference: Option<&str>) -> redmark::tui::app::App {
    let session = review(dir, reference);
    let store = store(dir, &session.identity);
    let mut app =
        redmark::tui::app::App::new(session, Default::default(), store, None, None).unwrap();
    app.enter_code(None).unwrap();
    app
}

#[test]
fn committed_rename_between_processes_is_visible_to_export_and_review() {
    let d = repo();
    let dir = d.path();
    let mut app = review_app(dir, Some("main"));
    app.store
        .add("src/lib.rs", lines(Side::New), "original".into());
    app.store.save().unwrap();
    let path = app.store.path().to_owned();
    drop(app);
    let before = fs::read(&path).unwrap();
    git(dir, &["mv", "src/lib.rs", "moved.rs"]);
    git(dir, &["commit", "-qm", "rename"]);
    let data = export(dir, &["main", "--", "moved.rs"]);
    assert_eq!(data["annotations"][0]["path"], "moved.rs");
    assert_eq!(data["annotations"][0]["outdated"], false);
    assert_eq!(fs::read(&path).unwrap(), before);
    let app = review_app(dir, Some("main"));
    assert_eq!(app.store.get(1).unwrap().path, "moved.rs");
    assert!(app.outdated.is_empty());
    drop(app);
    assert_eq!(
        Store::snapshot(path).unwrap().get(1).unwrap().path,
        "moved.rs"
    );
}

#[test]
fn reused_old_path_does_not_replay_a_rename_on_reload_export_or_commit() {
    let d = repo();
    let dir = d.path();
    let mut app = review_app(dir, None);
    app.store
        .add("src/lib.rs", lines(Side::New), "original".into());
    app.store.save().unwrap();
    git(dir, &["mv", "src/lib.rs", "moved.rs"]);
    fs::write(dir.join("src/lib.rs"), "replacement\n").unwrap();
    app.reload();
    assert_eq!(app.store.get(1).unwrap().path, "moved.rs");
    app.search_jump("src/lib.rs", 1);
    app.store
        .add("src/lib.rs", Anchor::File, "replacement".into());
    app.store.save().unwrap();
    app.reload();
    assert_eq!(app.store.get(2).unwrap().path, "src/lib.rs");
    assert_eq!(app.search_location().unwrap().0, "src/lib.rs");
    drop(app);
    for commit in [false, true] {
        if commit {
            git(dir, &["commit", "-qm", "commit the staged rename"]);
        }
        let data = export(dir, &["--", "src/lib.rs"]);
        assert_eq!(data["annotations"][0]["comment"], "replacement");
        let app = review_app(dir, None);
        assert_eq!(app.store.get(1).unwrap().path, "moved.rs");
        assert_eq!(app.store.get(2).unwrap().path, "src/lib.rs");
    }
}

#[cfg(unix)]
#[test]
fn colon_directory_wins_over_a_line_suffix() {
    let d = repo();
    let dir = d.path();
    fs::write(dir.join("foo"), "other\n").unwrap();
    fs::create_dir(dir.join("foo:12")).unwrap();
    fs::write(dir.join("foo:12/child"), "inside\n").unwrap();
    let mut s = store(dir, "refs/heads/main");
    s.add("foo", Anchor::File, "other".into());
    s.add("foo:12/child", Anchor::File, "inside".into());
    s.save().unwrap();
    for arg in ["foo:12", "foo:12/"] {
        let mut session = review(dir, None);
        assert_eq!(session.set_scope(&[arg.into()]).unwrap(), None);
        assert_eq!(session.scopes, ["foo:12"]);
        let data = export(dir, &["--", arg]);
        assert_eq!(data["annotations"][0]["comment"], "inside");
    }
    assert!(!cli(dir, &["feedback", "--", "foo:11/"]).status.success());
}

#[test]
fn invalid_options_refs_and_scopes_never_widen_the_export() {
    let d = repo();
    let dir = d.path();
    for args in [
        &["diff", "--base", "main", "--working"][..],
        &["diff", "-u"],
        &["diff", "--base", "missing"],
        &["review", "missing"],
        &["review", "main", "--", "missing"],
        &["feedback", "--format", "xml"],
        &["feedback", "missing"],
        &["feedback", "--", "src/", "missing"],
        &["feedback", "--", "../"],
    ] {
        let out = cli(dir, args);
        assert!(!out.status.success() && !out.stderr.is_empty(), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
    }
}
