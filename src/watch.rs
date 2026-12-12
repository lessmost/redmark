//! Filesystem watching for "changes detected" notices.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};

pub const DEBOUNCE: Duration = Duration::from_millis(500);

/// Watches the checkout and its git dir; calls `on_change` at most once per debounce window.
pub fn spawn<F>(root: &Path, git_dir: &Path, on_change: F) -> notify::Result<RecommendedWatcher>
where
    F: Fn() + Send + 'static,
{
    let (tx, rx) = std::sync::mpsc::channel::<PathBuf>();
    let git_dir_owned = git_dir.to_path_buf();
    let mut watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
        if let Ok(ev) = res {
            if matches!(ev.kind, EventKind::Access(_)) {
                return;
            }
            for p in ev.paths {
                if relevant(&p, &git_dir_owned) {
                    let _ = tx.send(p);
                }
            }
        }
    })?;
    watcher.watch(root, RecursiveMode::Recursive)?;
    if !git_dir.starts_with(root) {
        watcher.watch(git_dir, RecursiveMode::Recursive)?;
    }
    std::thread::spawn(move || {
        while rx.recv().is_ok() {
            // Debounce: drain until quiet.
            let mut last = Instant::now();
            loop {
                match rx.recv_timeout(DEBOUNCE) {
                    Ok(_) => last = Instant::now(),
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout)
                        if last.elapsed() >= DEBOUNCE =>
                    {
                        break;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
                    Err(_) => return,
                }
            }
            on_change();
        }
    });
    Ok(watcher)
}

/// Ignore git internals except HEAD / refs / index, and redmark's own store.
pub fn relevant(p: &Path, git_dir: &Path) -> bool {
    if let Ok(rel) = p.strip_prefix(git_dir) {
        let s = rel.to_string_lossy();
        return s == "HEAD" || s == "index" || s.starts_with("refs");
    }
    !p.components().any(|c| {
        c.as_os_str() == ".git" || c.as_os_str() == "target" || c.as_os_str() == "node_modules"
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relevance() {
        let g = Path::new("/r/.git");
        assert!(relevant(Path::new("/r/src/a.rs"), g));
        assert!(relevant(Path::new("/r/.git/HEAD"), g));
        assert!(relevant(Path::new("/r/.git/refs/heads/main"), g));
        assert!(!relevant(Path::new("/r/.git/objects/ab/cd"), g));
        assert!(!relevant(Path::new("/r/.git/redmark/working.json"), g));
        assert!(!relevant(Path::new("/r/target/debug/x"), g));
    }
}
