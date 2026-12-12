//! Integration tests against real temporary git repositories.

use std::path::Path;
use std::process::Command;
use std::sync::Arc;

use redmark::git::Git;
use redmark::model::{LineKind, Side, Status};
use redmark::runner::SystemRunner;
use redmark::session::Session;
use redmark::target::{ReviewTarget, TargetKind, choose_target, find_worktree};

fn git(dir: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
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
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).into_owned()
}

fn write(dir: &Path, path: &str, text: &str) {
    let p = dir.join(path);
    std::fs::create_dir_all(p.parent().unwrap()).unwrap();
    std::fs::write(p, text).unwrap();
}

fn repo() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    write(d.path(), "src/lib.rs", "fn a() {}\nfn b() {}\nfn c() {}\n");
    write(d.path(), "old_name.txt", "one\ntwo\nthree\nfour\nfive\n");
    write(d.path(), "gone.txt", "bye\n");
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-q", "-m", "init"]);
    d
}

fn open(dir: &Path) -> Git {
    Git::open(Arc::new(SystemRunner), dir).unwrap()
}

#[test]
fn working_changes_include_untracked_and_full_context() {
    let d = repo();
    write(d.path(), "src/lib.rs", "fn a() {}\nfn b2() {}\nfn c() {}\n");
    write(d.path(), "new.txt", "hello\nworld\n");
    std::fs::remove_file(d.path().join("gone.txt")).unwrap();
    let g = open(d.path());
    let t = choose_target(&g, None, None, false).unwrap();
    assert_eq!(t, ReviewTarget::Working);
    let s = Session::load(g, t, false).unwrap();
    let paths: Vec<_> = s
        .files
        .iter()
        .map(|f| (f.path.as_str(), f.status))
        .collect();
    assert_eq!(
        paths,
        vec![
            ("gone.txt", Status::Deleted),
            ("new.txt", Status::Added),
            ("src/lib.rs", Status::Modified)
        ]
    );
    let new = &s.files[1];
    assert!(new.untracked);
    assert_eq!(new.added, 2);

    let d_lib = s.file_diff(2, false).unwrap();
    // Full context: every line of the file is present.
    assert_eq!(
        d_lib.side_text(Side::New),
        vec!["fn a() {}", "fn b2() {}", "fn c() {}"]
    );
    assert_eq!(
        d_lib.side_text(Side::Old),
        vec!["fn a() {}", "fn b() {}", "fn c() {}"]
    );
    let d_new = s.file_diff(1, false).unwrap();
    assert!(d_new.lines.iter().all(|l| l.kind == LineKind::Add));
    assert_eq!(d_new.lines.len(), 2);
}

#[test]
fn branch_changes_against_main_with_rename() {
    let d = repo();
    git(d.path(), &["checkout", "-q", "-b", "feat"]);
    git(d.path(), &["mv", "old_name.txt", "new_name.txt"]);
    write(d.path(), "new_name.txt", "one\ntwo\nTHREE\nfour\nfive\n");
    git(d.path(), &["commit", "-qam", "agent work"]);
    let g = open(d.path());
    assert_eq!(g.default_base().as_deref(), Some("main"));
    let t = choose_target(&g, None, None, false).unwrap();
    assert_eq!(
        t,
        ReviewTarget::Branch {
            base: "main".into(),
            include_uncommitted: false
        }
    );
    let s = Session::load(g, t, false).unwrap();
    assert_eq!(s.label, "Branch Changes: main...feat");
    assert_eq!(s.files.len(), 1);
    let f = &s.files[0];
    assert_eq!(f.status, Status::Renamed);
    assert_eq!(f.old_path.as_deref(), Some("old_name.txt"));
    let diff = s.file_diff(0, false).unwrap();
    assert_eq!(diff.side_text(Side::New).len(), 5);
    assert_eq!(diff.lines.iter().filter(|l| l.is_change()).count(), 2);
}

#[test]
fn branch_with_uncommitted_changes() {
    let d = repo();
    git(d.path(), &["checkout", "-q", "-b", "feat"]);
    write(d.path(), "a.txt", "committed\n");
    git(d.path(), &["add", "."]);
    git(d.path(), &["commit", "-qm", "c"]);
    write(d.path(), "b.txt", "uncommitted\n");
    let g = open(d.path());
    let committed_only = Session::load(
        g.clone(),
        ReviewTarget::Branch {
            base: "main".into(),
            include_uncommitted: false,
        },
        false,
    )
    .unwrap();
    assert_eq!(committed_only.files.len(), 1);
    let both = Session::load(
        g.clone(),
        ReviewTarget::Branch {
            base: "main".into(),
            include_uncommitted: true,
        },
        false,
    )
    .unwrap();
    let p: Vec<_> = both.files.iter().map(|f| f.path.as_str()).collect();
    assert_eq!(p, vec!["a.txt", "b.txt"]);
    // Dirty tree → Working by default, explicit kind wins.
    assert_eq!(
        choose_target(&g, None, None, false).unwrap(),
        ReviewTarget::Working
    );
    assert!(matches!(
        choose_target(&g, Some(TargetKind::Branch), None, true).unwrap(),
        ReviewTarget::Branch { .. }
    ));
}

#[test]
fn worktree_review_uses_its_own_git_dir() {
    let d = repo();
    let wt = d.path().join("wt-feat");
    git(
        d.path(),
        &["worktree", "add", "-q", "-b", "feat", wt.to_str().unwrap()],
    );
    write(&wt, "src/lib.rs", "changed\n");
    git(&wt, &["commit", "-qam", "wt work"]);
    let main = open(d.path());
    let found = find_worktree(&main, "feat").unwrap();
    let g = open(&found);
    assert_ne!(g.git_dir().unwrap(), main.git_dir().unwrap());
    let t = choose_target(&g, None, None, false).unwrap();
    assert_eq!(
        t,
        ReviewTarget::Branch {
            base: "main".into(),
            include_uncommitted: false
        }
    );
    let s = Session::load(g, t, false).unwrap();
    assert_eq!(s.files.len(), 1);
    assert_eq!(s.files[0].path, "src/lib.rs");
}

#[test]
fn empty_repo_and_binary_and_whitespace() {
    let d = tempfile::tempdir().unwrap();
    git(d.path(), &["init", "-q"]);
    write(d.path(), "a.txt", "x\n");
    std::fs::write(d.path().join("img.bin"), [0u8, 1, 2, 3, 0, 5]).unwrap();
    let g = open(d.path());
    let t = choose_target(&g, None, None, false).unwrap();
    assert_eq!(t, ReviewTarget::Working);
    let s = Session::load(g, t, false).unwrap();
    assert_eq!(s.files.len(), 2);
    let bin = s.files.iter().position(|f| f.path == "img.bin").unwrap();
    assert!(s.files[bin].binary);
    assert!(s.file_diff(bin, false).unwrap().binary);

    // Whitespace-only change disappears with -w.
    let d = repo();
    write(d.path(), "src/lib.rs", "fn a() {}\nfn  b() {}\nfn c() {}\n");
    let g = open(d.path());
    let s = Session::load(g.clone(), ReviewTarget::Working, false).unwrap();
    assert_eq!(s.files.len(), 1);
    let ws = Session::load(g, ReviewTarget::Working, true).unwrap();
    let changes = if ws.files.is_empty() {
        0
    } else {
        ws.file_diff(0, true)
            .unwrap()
            .lines
            .iter()
            .filter(|l| l.is_change())
            .count()
    };
    assert_eq!(changes, 0);
}
