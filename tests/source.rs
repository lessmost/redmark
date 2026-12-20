use std::fs;
use std::io::Read;
use std::path::Path;
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use redmark::annotation::{Anchor, Store};
use redmark::git::Git;
use redmark::model::{LineKind, Side};
use redmark::patch::MAX_PATCH_BYTES;
use redmark::runner::{CommandRunner, Output, SystemRunner};
use redmark::session::{Session, outdated};
use redmark::source::{batch, paths, preview, read, search, size};
use redmark::target::{ReviewTarget, Right};
use regex::Regex;

fn repo() -> (tempfile::TempDir, Git) {
    let dir = tempfile::tempdir().unwrap();
    assert!(
        Command::new("git")
            .args(["init", "-q"])
            .current_dir(dir.path())
            .status()
            .unwrap()
            .success()
    );
    let git = Git::open(Arc::new(SystemRunner), dir.path()).unwrap();
    git.run(&["config", "core.autocrlf", "false"]).unwrap();
    (dir, git)
}

fn write(git: &Git, path: &str, bytes: impl AsRef<[u8]>) {
    let full = git.root.join(path);
    fs::create_dir_all(full.parent().unwrap()).unwrap();
    fs::write(full, bytes).unwrap();
}

fn commit(git: &Git) -> Right {
    git.run(&["add", "-A"]).unwrap();
    git.run(&[
        "-c",
        "user.name=test",
        "-c",
        "user.email=test@example.org",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "-qm",
        "fixture",
    ])
    .unwrap();
    Right::Rev(git.run_str(&["rev-parse", "HEAD"]).unwrap())
}

#[test]
fn paths_observe_index_ignores_deletions_and_gitlinks() {
    let (_dir, git) = repo();
    write(&git, ".github/ci", "ci");
    write(&git, "tracked.lock", "tracked");
    write(&git, "gone", "gone");
    let Right::Rev(sha) = commit(&git) else {
        unreachable!()
    };
    git.run(&[
        "update-index",
        "--add",
        "--cacheinfo",
        &format!("160000,{sha},module"),
    ])
    .unwrap();
    fs::create_dir(git.root.join("module")).unwrap();
    write(&git, ".gitignore", "*.lock\n");
    let rev = commit(&git);
    assert!(
        git.run_str(&["ls-tree", "HEAD", "module"])
            .unwrap()
            .starts_with("160000 commit")
    );
    fs::remove_dir(git.root.join("module")).unwrap();
    write(&git, "module", "a file replacing a gitlink");
    fs::remove_file(git.root.join("gone")).unwrap();
    write(&git, "ignored.lock", "ignored");
    write(&git, ".local", "new");
    write(&git, "staged", "staged");
    git.run(&["add", "staged"]).unwrap();
    assert_eq!(
        paths(&git, &Right::Worktree).unwrap(),
        [
            ".github/ci",
            ".gitignore",
            ".local",
            "staged",
            "tracked.lock"
        ]
    );
    assert_eq!(
        paths(&git, &rev).unwrap(),
        [".github/ci", ".gitignore", "gone", "tracked.lock"]
    );
    assert!(paths(&git, &Right::Rev("no-such-rev".into())).is_err());
    assert!(read(&git, &rev, ".github").is_err());
    assert_eq!(size(&git, &rev, ".github"), None);
}

#[test]
fn preview_and_search_use_the_selected_snapshot_and_full_source_lines() {
    let (_dir, git) = repo();
    write(&git, "src/code", "first\r\n\r\n  hit hit  \r\nlast hit");
    write(&git, "outside", "hit");
    let rev = commit(&git);
    write(&git, "src/code", "new hit\n");
    let snapshot = preview(&git, &rev, "src/code").unwrap();
    let lines: Vec<_> = snapshot
        .lines
        .iter()
        .map(|l| {
            assert_eq!((l.kind, l.old_no), (LineKind::Context, None));
            (l.new_no.unwrap(), l.text.as_str())
        })
        .collect();
    assert_eq!(
        lines,
        [(1, "first"), (2, ""), (3, "  hit hit  "), (4, "last hit")]
    );
    assert_eq!(
        read(&git, &Right::Worktree, "src/code").unwrap(),
        b"new hit\n"
    );
    assert_eq!(
        read(&git, &rev, "src/code").unwrap(),
        b"first\r\n\r\n  hit hit  \r\nlast hit"
    );
    let regex = Regex::new(r"\bh.t\b").unwrap();
    for (right, expected) in [
        (&rev, vec![(3, "  hit hit  "), (4, "last hit")]),
        (&Right::Worktree, vec![(1, "new hit")]),
    ] {
        let mut hits = vec![];
        search(
            &git,
            right,
            &["missing".into(), "src/code".into()],
            &regex,
            &AtomicBool::new(false),
            |path, n, text| {
                assert_eq!(path, "src/code");
                hits.push((n, text.to_owned()));
            },
        )
        .unwrap();
        assert!(
            hits.iter()
                .map(|(n, line)| (*n, line.as_str()))
                .eq(expected)
        );
    }
}

#[cfg(unix)]
#[test]
fn links_are_data_and_ancestor_symlinks_cannot_escape_the_worktree() {
    use std::os::unix::fs::symlink;
    let (_dir, git) = repo();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("file"), "private").unwrap();
    write(&git, "dir/file", "original");
    symlink("../missing", git.root.join("broken")).unwrap();
    let rev = commit(&git);
    fs::remove_dir_all(git.root.join("dir")).unwrap();
    symlink(outside.path(), git.root.join("dir")).unwrap();
    assert_eq!(paths(&git, &Right::Worktree).unwrap(), ["broken", "dir"]);
    for right in [&Right::Worktree, &rev] {
        assert_eq!(read(&git, right, "broken").unwrap(), b"../missing");
        assert_eq!(size(&git, right, "broken"), Some(10));
        assert_eq!(
            preview(&git, right, "broken").unwrap().lines[0].text,
            "../missing"
        );
    }
    assert_eq!(read(&git, &rev, "dir/file").unwrap(), b"original");
    let invalid = [
        "dir/file",
        "../file",
        ".git/config",
        "a/../file",
        outside.path().join("file").to_str().unwrap(),
    ]
    .map(String::from);
    for path in &invalid {
        assert!(read(&git, &Right::Worktree, path).is_err());
        assert!(preview(&git, &Right::Worktree, path).is_err());
        assert_eq!(size(&git, &Right::Worktree, path), None);
    }
    batch(&git, &Right::Worktree, &invalid, |_, body| {
        assert!(body.is_none());
        true
    })
    .unwrap();
}

#[test]
fn batch_keeps_binary_empty_missing_duplicate_and_unusual_paths_aligned() {
    let (_dir, git) = repo();
    let unusual = "-path \t:with\nnewline ";
    write(&git, unusual, b"abc\n\0\xffxyz");
    write(&git, "dir/empty", "");
    let rev = commit(&git);
    let requests = [
        unusual,
        "dir",
        "missing\nname",
        "dir/empty",
        "../bad",
        unusual,
    ]
    .map(String::from);
    for right in [&Right::Worktree, &rev] {
        assert_eq!(paths(&git, right).unwrap(), [unusual, "dir/empty"]);
        let mut results = Vec::new();
        batch(&git, right, &requests, |path, body| {
            assert_eq!(path, requests[results.len()]);
            results.push(body.map(<[u8]>::to_vec));
            true
        })
        .unwrap();
        let binary = Some(b"abc\n\0\xffxyz".to_vec());
        assert_eq!(
            results,
            [binary.clone(), None, None, Some(vec![]), None, binary]
        );
        assert!(preview(&git, right, "dir/empty").unwrap().lines.is_empty());
    }
}

#[test]
fn highlight_limit_uses_raw_bytes_for_crlf_and_unterminated_lines() {
    use redmark::tui::highlight::{MAX_HIGHLIGHT_BYTES, eligible};
    let (_dir, git) = repo();
    let mut body = vec![b'x'; MAX_HIGHLIGHT_BYTES];
    write(&git, "exact", &body);
    body[..4].copy_from_slice(b"\r\n\r\n");
    body.push(b'!');
    write(&git, "over", &body);
    let rev = commit(&git);
    for right in [&Right::Worktree, &rev] {
        assert!(eligible(&preview(&git, right, "exact").unwrap()));
        assert!(!eligible(&preview(&git, right, "over").unwrap()));
    }
}

#[test]
fn size_limits_apply_to_preview_and_search_but_preserve_exact_validation_data() {
    let (_dir, git) = repo();
    write(&git, "binary", b"hit\0\xff");
    let mut body = vec![b'x'; MAX_PATCH_BYTES];
    body[..4].copy_from_slice(b"hit\n");
    write(&git, "limit", &body);
    body.push(b'!');
    write(&git, "large", &body);
    let rev = commit(&git);
    let files = ["large".into(), "binary".into(), "limit".into()];
    let regex = Regex::new("hit").unwrap();
    for right in [&Right::Worktree, &rev] {
        let binary = preview(&git, right, "binary").unwrap();
        assert!(binary.binary && binary.lines.is_empty());
        assert_eq!(size(&git, right, "binary"), Some(5));
        let large = preview(&git, right, "large").unwrap();
        assert!(large.too_large && large.lines.is_empty());
        assert_eq!(size(&git, right, "large"), Some(body.len() as u64));
        assert_eq!(preview(&git, right, "limit").unwrap().lines.len(), 2);
        let mut hits = Vec::new();
        search(
            &git,
            right,
            &files,
            &regex,
            &AtomicBool::new(false),
            |p, n, line| hits.push((p.to_owned(), n, line.to_owned())),
        )
        .unwrap();
        assert_eq!(hits, [("limit".to_string(), 1, "hit".to_string())]);
        let mut sizes = Vec::new();
        batch(&git, right, &files, |_, bytes| {
            sizes.push(bytes.unwrap().len());
            true
        })
        .unwrap();
        assert_eq!(sizes, [body.len(), 5, MAX_PATCH_BYTES]);
    }
}

#[derive(Default)]
struct CountGit {
    commands: AtomicUsize,
    streamed: Arc<AtomicUsize>,
}

impl CommandRunner for CountGit {
    fn run(
        &self,
        program: &str,
        args: &[&str],
        cwd: &Path,
        input: Option<&[u8]>,
    ) -> anyhow::Result<Output> {
        self.commands.fetch_add(1, Ordering::Relaxed);
        SystemRunner.run(program, args, cwd, input)
    }

    fn stream(&self, program: &str, args: &[&str], cwd: &Path) -> anyhow::Result<Box<dyn Read>> {
        struct Metered(Box<dyn Read>, Arc<AtomicUsize>);
        impl Read for Metered {
            fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
                let n = self.0.read(buf)?;
                self.1.fetch_add(n, Ordering::Relaxed);
                Ok(n)
            }
        }
        self.commands.fetch_add(1, Ordering::Relaxed);
        Ok(Box::new(Metered(
            SystemRunner.stream(program, args, cwd)?,
            self.streamed.clone(),
        )))
    }
}

fn lines(side: Side, start: u32, snapshot: &[&str]) -> Anchor {
    Anchor::Line {
        side,
        start,
        end: start + snapshot.len() as u32 - 1,
        snapshot: snapshot.iter().map(|s| s.to_string()).collect(),
    }
}

#[test]
fn line_anchors_stream_only_the_needed_prefix_and_batch_small_blobs() {
    let (_dir, git) = repo();
    let mut body = vec![b'x'; MAX_PATCH_BYTES + 1];
    body[..6].copy_from_slice(b"first\n");
    write(&git, "large", body);
    let mut store = Store::load(git.root.join(".git/lines.json")).unwrap();
    store.add("large", lines(Side::New, 1, &["first"]), String::new());
    let changed = store.add("large", lines(Side::New, 2, &["x"]), String::new());
    for i in 0..20 {
        let path = format!("small-{i}");
        write(&git, &path, "first\n");
        store.add(&path, lines(Side::New, 1, &["first"]), String::new());
    }
    commit(&git);
    let calls = Arc::new(CountGit::default());
    let git = Git::open(calls.clone(), &git.root).unwrap();
    let target = ReviewTarget::review(&git, Some("HEAD")).unwrap();
    let session = Session::load_code(git.clone(), target, false).unwrap();
    calls.commands.store(0, Ordering::Relaxed);
    assert_eq!(outdated(&session, &store), [changed].into());
    // One metadata query, one small batch, and one stream for both large-file ranges.
    assert_eq!(calls.commands.load(Ordering::Relaxed), 3);
    assert!((1..=65536).contains(&calls.streamed.load(Ordering::Relaxed)));

    let session = Session::load_code(git.clone(), ReviewTarget::Working, false).unwrap();
    #[cfg(unix)]
    fs::OpenOptions::new()
        .write(true)
        .open(git.root.join("large"))
        .unwrap()
        .set_len(1 << 32)
        .unwrap();
    assert_eq!(outdated(&session, &store), [changed].into());
}

#[test]
fn overlapping_ranges_preserve_lossy_lines_across_stream_boundaries() {
    let (_dir, git) = repo();
    let crlf = "x".repeat(8191);
    let utf8 = format!("{}界", "y".repeat(8191));
    let mut body = format!("first\n{crlf}\r\n{utf8}\n").into_bytes();
    body.resize(body.len() + MAX_PATCH_BYTES + 1, b'z');
    body.extend_from_slice(b"\nignored\n\xff\0\r\n\nlast\r");
    write(&git, "large", body);
    commit(&git);
    let mut store = Store::load(git.root.join(".git/lines.json")).unwrap();
    for (start, snapshot) in [
        (1, vec!["first", &crlf, &utf8]),
        (2, vec![&crlf, &utf8]),
        (6, vec!["\u{fffd}\0", "", "last\r"]),
        (8, vec!["last\r"]),
    ] {
        store.add("large", lines(Side::New, start, &snapshot), String::new());
    }
    let mut stale = std::collections::HashSet::new();
    for (start, snapshot) in [
        (0, vec!["first"]),
        (2, vec![&crlf, "wrong"]),
        (4, vec!["z"]),
        (8, vec!["last"]),
        (8, vec!["last\r", ""]),
    ] {
        stale.insert(store.add("large", lines(Side::New, start, &snapshot), String::new()));
    }
    stale.insert(store.add("missing", lines(Side::New, 1, &["first"]), String::new()));
    for reference in [None, Some("HEAD")] {
        let target = ReviewTarget::review(&git, reference).unwrap();
        let session = Session::load_code(git.clone(), target, false).unwrap();
        assert_eq!(outdated(&session, &store), stale);
    }
    write(&git, "large", "changed\n");
    let session = Session::load_code(git.clone(), ReviewTarget::Working, false).unwrap();
    let mut store = Store::load(git.root.join(".git/old.json")).unwrap();
    store.add("large", lines(Side::Old, 8, &["last\r"]), String::new());
    let changed = store.add("large", lines(Side::New, 8, &["last\r"]), String::new());
    assert_eq!(outdated(&session, &store), [changed].into());
}

#[test]
fn file_anchors_only_request_batched_metadata() {
    let (_dir, git) = repo();
    write(&git, "large", vec![0; MAX_PATCH_BYTES + 1]);
    write(&git, "small", "ok");
    commit(&git);
    let calls = Arc::new(CountGit::default());
    let git = Git::open(calls.clone(), &git.root).unwrap();
    let mut store = Store::load(git.root.join(".git/test.json")).unwrap();
    for path in ["large", "small", "gone"] {
        store.add(path, Anchor::File, path.into());
    }
    for reference in [Some("HEAD"), None] {
        let target = ReviewTarget::review(&git, reference).unwrap();
        let session = Session::load_code(git.clone(), target, false).unwrap();
        calls.commands.store(0, Ordering::Relaxed);
        assert_eq!(outdated(&session, &store), [3].into());
        assert_eq!(
            calls.commands.load(Ordering::Relaxed),
            usize::from(reference.is_some())
        );
    }
}

#[test]
fn cancelled_search_stops_after_slow_batch_check_or_first_body_batch() {
    use std::sync::{Mutex, mpsc};
    use std::time::Duration;

    struct SlowGit {
        block: &'static str,
        started: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
        bodies: AtomicUsize,
    }
    impl CommandRunner for SlowGit {
        fn run(
            &self,
            program: &str,
            args: &[&str],
            cwd: &Path,
            input: Option<&[u8]>,
        ) -> anyhow::Result<Output> {
            if args.contains(&"--batch") {
                self.bodies.fetch_add(1, Ordering::Relaxed);
            }
            if args.contains(&self.block) {
                self.started.send(())?;
                self.release
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))?;
            }
            SystemRunner.run(program, args, cwd, input)
        }
    }

    let (_dir, git) = repo();
    // The two bodies cannot fit in one batch, but share one metadata query.
    write(&git, "src", vec![b'x'; MAX_PATCH_BYTES / 2 + 1]);
    let rev = commit(&git);
    let paths = ["src".into(), "src".into()];
    let regex = Regex::new("x").unwrap();
    for (block, expected) in [("--batch-check", 0), ("--batch", 1)] {
        let (started, ready) = mpsc::channel();
        let (release, gate) = mpsc::channel();
        let slow = Arc::new(SlowGit {
            block,
            started,
            release: Mutex::new(gate),
            bodies: AtomicUsize::new(0),
        });
        let git = Git::open(slow.clone(), &git.root).unwrap();
        let cancelled = AtomicBool::new(false);
        std::thread::scope(|scope| {
            let searcher = scope.spawn(|| {
                search(&git, &rev, &paths, &regex, &cancelled, |_, _, _| {
                    panic!("cancelled search delivered a hit")
                })
            });
            ready.recv_timeout(Duration::from_secs(5)).unwrap();
            cancelled.store(true, Ordering::Relaxed);
            release.send(()).unwrap();
            searcher.join().unwrap().unwrap();
        });
        assert_eq!(slow.bodies.load(Ordering::Relaxed), expected);
    }
}

#[test]
fn git_reads_are_batched_and_cancellation_stops_later_requests_and_lines() {
    let (_dir, git) = repo();
    write(&git, "src", "match\nmatch\n");
    let rev = commit(&git);
    let calls = Arc::new(CountGit::default());
    let git = Git::open(calls.clone(), &git.root).unwrap();
    let requests = vec!["src".to_string(); 1500];
    calls.commands.store(0, Ordering::Relaxed);
    let mut count = 0;
    batch(&git, &rev, &requests, |_, bytes| {
        count += 1;
        assert_eq!(bytes.unwrap(), b"match\nmatch\n");
        true
    })
    .unwrap();
    assert_eq!(count, requests.len());
    let all_calls = calls.commands.swap(0, Ordering::Relaxed);
    assert!(all_calls < 20);
    let mut visited = 0;
    batch(&git, &rev, &requests, |_, _| {
        visited += 1;
        false
    })
    .unwrap();
    assert_eq!(visited, 1);
    assert!(calls.commands.swap(0, Ordering::Relaxed) < all_calls);
    let re = Regex::new("match").unwrap();
    let cancelled = AtomicBool::new(true);
    search(&git, &rev, &requests, &re, &cancelled, |_, _, _| panic!()).unwrap();
    assert_eq!(calls.commands.load(Ordering::Relaxed), 0);
    for right in [&Right::Worktree, &rev] {
        cancelled.store(false, Ordering::Relaxed);
        let mut lines = Vec::new();
        search(&git, right, &requests, &re, &cancelled, |_, n, _| {
            lines.push(n);
            cancelled.store(true, Ordering::Relaxed);
        })
        .unwrap();
        assert_eq!(lines, [1]);
    }
}
