//! Lazy, read-only access to the right side of a review.

use std::collections::HashMap;
use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result, ensure};
use regex::Regex;

use crate::annotation::{Anchor, Annotation};
use crate::git::{Git, split_z};
use crate::model::{DiffLine, FileDiff, LineKind};
use crate::patch::MAX_PATCH_BYTES;
use crate::target::Right;

// Paths come from Git, but also from saved anchors which may outlive a checkout.
fn valid_path(path: &str) -> bool {
    !path.contains('\0')
        && !(cfg!(windows) && path.contains(['\\', ':']))
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.eq_ignore_ascii_case(".git"))
}

fn worktree_metadata(root: &Path, path: &str) -> Result<fs::Metadata> {
    let mut full = root.to_owned();
    let mut parts = path.split('/');
    let name = parts.next_back().context("missing filename")?;
    for part in parts {
        full.push(part);
        ensure!(
            full.symlink_metadata()?.is_dir(),
            "invalid source directory"
        );
    }
    full.push(name);
    let meta = full.symlink_metadata()?;
    ensure!(meta.is_file() || meta.is_symlink(), "not a source file");
    Ok(meta)
}

/// Enumerate present index entries and non-ignored untracked files, or revision blobs.
pub fn paths(git: &Git, right: &Right) -> Result<Vec<String>> {
    let mut names = Vec::new();
    match right {
        Right::Worktree => {
            // -t marks untracked entries with `? `, so even names that look like
            // index records (including the tab) are unambiguous.
            let entries = git.run(&[
                "ls-files",
                "-zt",
                "--stage",
                "--cached",
                "--others",
                "--exclude-standard",
            ])?;
            for entry in split_z(&entries) {
                let path = if let Some(path) = entry.strip_prefix("? ") {
                    path
                } else if let Some((header, path)) = entry.split_once('\t') {
                    if header.split_whitespace().nth(1) == Some("160000") {
                        continue;
                    }
                    path
                } else {
                    continue;
                };
                if valid_path(path) && worktree_metadata(&git.root, path).is_ok() {
                    names.push(path.to_owned());
                }
            }
        }
        Right::Rev(rev) => {
            let entries = git.run(&["ls-tree", "-rz", "--end-of-options", rev])?;
            for entry in split_z(&entries) {
                if let Some((header, path)) = entry.split_once('\t')
                    && header.split_whitespace().nth(1) == Some("blob")
                    && valid_path(path)
                {
                    names.push(path.to_owned());
                }
            }
        }
    }
    names.sort_unstable();
    names.dedup(); // multiple index stages for an unresolved merge
    Ok(names)
}

// Check every component again at open time. A checkout can replace a directory
// with a symlink between listing, inspecting metadata, and opening its files.
#[cfg(unix)]
fn open_worktree(root: &Path, path: &str, symlink: bool) -> Result<WorktreeFile> {
    use rustix::fs::{Mode, OFlags, open, openat, readlinkat};

    let flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut dir = open(root, flags | OFlags::DIRECTORY, Mode::empty())?;
    let mut parts = path.split('/');
    let name = parts.next_back().context("missing filename")?;
    for part in parts {
        dir = openat(&dir, part, flags | OFlags::DIRECTORY, Mode::empty())?;
    }
    if symlink {
        Ok(WorktreeFile::Link(
            readlinkat(&dir, name, Vec::new())?.into_bytes(),
        ))
    } else {
        let fd = openat(&dir, name, flags | OFlags::NONBLOCK, Mode::empty())?;
        Ok(WorktreeFile::File(fd.into()))
    }
}

#[cfg(not(unix))]
fn open_worktree(root: &Path, path: &str, symlink: bool) -> Result<WorktreeFile> {
    let full = root.join(path);
    if symlink {
        Ok(WorktreeFile::Link(
            fs::read_link(full)?.as_os_str().as_encoded_bytes().to_vec(),
        ))
    } else {
        Ok(WorktreeFile::File(fs::File::open(full)?))
    }
}

enum WorktreeFile {
    Link(Vec<u8>),
    File(fs::File),
}

fn worktree_file(git: &Git, path: &str, limit: u64) -> Result<Option<WorktreeFile>> {
    ensure!(valid_path(path), "invalid source path: {path:?}");
    let meta = worktree_metadata(&git.root, path)?;
    if meta.len() > limit {
        return Ok(None);
    }
    let source = open_worktree(&git.root, path, meta.is_symlink())?;
    if let WorktreeFile::File(file) = &source {
        ensure!(file.metadata()?.is_file(), "not a regular file");
    }
    Ok(Some(source))
}

// None means a file exceeded the caller's limit, including growth during a read.
fn worktree_bytes(git: &Git, path: &str, limit: usize) -> Result<Option<Vec<u8>>> {
    let Some(source) = worktree_file(git, path, limit as u64)? else {
        return Ok(None);
    };
    let bytes = match source {
        WorktreeFile::Link(bytes) => bytes,
        WorktreeFile::File(file) => {
            let mut bytes = Vec::new();
            file.take((limit as u64).saturating_add(1))
                .read_to_end(&mut bytes)?;
            bytes
        }
    };
    Ok((bytes.len() <= limit).then_some(bytes))
}

/// Read exact bytes, including the link text for symlinks and all binary data.
pub fn read(git: &Git, right: &Right, path: &str) -> Result<Vec<u8>> {
    ensure!(valid_path(path), "invalid source path: {path:?}");
    match right {
        Right::Worktree => worktree_bytes(git, path, usize::MAX)?.context("source too large"),
        Right::Rev(rev) => git.run(&[
            "cat-file",
            "blob",
            "--end-of-options",
            &format!("{rev}:{path}"),
        ]),
    }
}

struct Blob {
    oid: String,
    size: usize,
}

impl Blob {
    // Git separates each raw body from the next header by a single newline.
    // A concurrent prune can remove an object after the metadata lookup.
    fn take<'a>(&self, output: &mut &'a [u8]) -> Result<Option<&'a [u8]>> {
        let end = output
            .iter()
            .position(|&b| b == b'\n')
            .context("missing git blob header")?;
        let header = std::str::from_utf8(&output[..end])?;
        *output = &output[end + 1..];
        if header.ends_with(" missing") {
            return Ok(None);
        }
        ensure!(
            header == format!("{} blob {}", self.oid, self.size),
            "unexpected git blob header"
        );
        ensure!(output.get(self.size) == Some(&b'\n'), "truncated git blob");
        let body = &output[..self.size];
        *output = &output[self.size + 1..];
        Ok(Some(body))
    }
}

fn cat_file(git: &Git, args: &[&str], input: &[u8]) -> Result<Vec<u8>> {
    let out = git.raw_stdin(args, input)?;
    ensure!(
        out.success(),
        "git cat-file failed: {}",
        out.stderr_str().trim()
    );
    Ok(out.stdout)
}

// Resolve sizes first so a batch of large objects cannot fill the runner's output
// buffer. Request bodies by immutable ID to keep sizes and contents consistent.
fn blobs(git: &Git, rev: &str, paths: &[String]) -> Result<Vec<Option<Blob>>> {
    let mut args = vec!["cat-file", "--batch-check"];
    let mut delimiter = '\n';
    if paths
        .iter()
        .any(|path| path.contains('\n') || path.ends_with('\r'))
    {
        // Only require Git's newer NUL-terminated mode for embedded newlines.
        args.push("-Z");
        delimiter = '\0';
    }
    ensure!(
        !rev.is_empty() && !rev.contains(['\n', '\0']),
        "invalid revision"
    );
    let mut input = String::new();
    for path in paths {
        if valid_path(path) {
            input.push_str(rev);
            input.push(':');
            input.push_str(path);
            input.push(delimiter);
        }
    }
    let output = cat_file(git, &args, input.as_bytes())?;
    let mut records = std::str::from_utf8(&output)?.split_terminator(delimiter);
    paths
        .iter()
        .map(|path| {
            if !valid_path(path) {
                return Ok(None);
            }
            let record = records.next().context("missing git cat-file record")?;
            if record.ends_with(" missing") {
                return Ok(None);
            }
            let mut fields = record.split(' ');
            let oid = fields.next().context("missing object ID")?;
            if fields.next() != Some("blob") {
                return Ok(None);
            }
            let size = fields.next().context("missing object size")?.parse()?;
            Ok(Some(Blob {
                oid: oid.to_owned(),
                size,
            }))
        })
        .collect()
}

fn blob(git: &Git, rev: &str, path: &str) -> Result<Blob> {
    blobs(git, rev, &[path.to_owned()])?
        .pop()
        .flatten()
        .with_context(|| format!("missing source file: {rev}:{path}"))
}

fn text(bytes: &[u8]) -> Option<std::borrow::Cow<'_, str>> {
    (!bytes.contains(&0)).then(|| String::from_utf8_lossy(bytes))
}

/// Git does not include untracked files in its raw diff.
pub(crate) fn untracked_mode(git: &Git, path: &str) -> Option<u32> {
    if !valid_path(path) {
        return None;
    }
    let meta = worktree_metadata(&git.root, path).ok()?;
    if meta.is_symlink() {
        return Some(0o120000);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o100 != 0 {
            return Some(0o100755);
        }
    }
    Some(0o100644)
}

/// Query the file size without loading its body, including for binary previews.
pub fn size(git: &Git, right: &Right, path: &str) -> Option<u64> {
    if !valid_path(path) {
        return None;
    }
    match right {
        Right::Worktree => Some(worktree_metadata(&git.root, path).ok()?.len()),
        Right::Rev(rev) => Some(blob(git, rev, path).ok()?.size as u64),
    }
}

/// Validate whole-file anchors using only metadata, including for oversized blobs.
pub(crate) fn existing<'a>(
    git: &Git,
    right: &Right,
    paths: &'a [String],
) -> Result<std::collections::HashSet<&'a str>> {
    let mut found = std::collections::HashSet::new();
    for chunk in paths.chunks(512) {
        match right {
            Right::Worktree => {
                for path in chunk {
                    if size(git, right, path).is_some() {
                        found.insert(path.as_str());
                    }
                }
            }
            Right::Rev(rev) => {
                for (path, blob) in chunk.iter().zip(blobs(git, rev, chunk)?) {
                    if blob.is_some() {
                        found.insert(path.as_str());
                    }
                }
            }
        }
    }
    Ok(found)
}

/// Check all ranges on each path in one pass. Only oversized blobs need a
/// separate pipe; keep the other bodies in the usual size-bounded Git batches.
pub(crate) fn matching_lines(
    git: &Git,
    right: &Right,
    by_path: &HashMap<String, Vec<&Annotation>>,
) -> Vec<u64> {
    let mut matched = Vec::new();
    let mut check = |path: &str, reader: &mut dyn BufRead| {
        if let Ok(ids) = check_lines(reader, &by_path[path]) {
            matched.extend(ids);
        }
    };
    let Right::Rev(rev) = right else {
        for path in by_path.keys() {
            let Ok(Some(source)) = worktree_file(git, path, u64::MAX) else {
                continue;
            };
            match source {
                WorktreeFile::Link(bytes) => check(path, &mut bytes.as_slice()),
                WorktreeFile::File(file) => check(path, &mut BufReader::new(file)),
            }
        }
        return matched;
    };

    let paths: Vec<_> = by_path.keys().cloned().collect();
    for chunk in paths.chunks(512) {
        let Ok(mut info) = blobs(git, rev, chunk) else {
            continue;
        };
        for (path, entry) in chunk.iter().zip(&mut info) {
            if let Some(blob) = entry
                && blob.size > MAX_PATCH_BYTES
            {
                let args = ["cat-file", "blob", &blob.oid];
                if let Ok(reader) = git.runner().stream("git", &args, &git.root) {
                    check(path, &mut BufReader::new(reader));
                }
                *entry = None;
            }
        }
        let _ = visit_blobs(git, chunk, &info, &AtomicBool::new(false), |path, bytes| {
            if let Some(mut bytes) = bytes {
                check(path, &mut bytes);
            }
            true
        });
    }
    matched
}

struct RangeCheck<'a> {
    id: u64,
    start: u32,
    end: u32,
    remaining: &'a [String],
}

// Return the number of bytes safe to decode and whether the line is complete.
// On a full chunk, defer the final character (at most four bytes) so neither
// UTF-8 sequences nor CRLF pairs are split across lossy conversions.
fn read_piece(mut reader: &mut dyn BufRead, buf: &mut Vec<u8>) -> io::Result<(usize, bool)> {
    const PIECE: usize = 8192;
    let n = (&mut reader).take(PIECE as u64).read_until(b'\n', buf)?;
    if n < PIECE || buf.ends_with(b"\n") {
        return Ok((buf.len(), true));
    }
    let tail = buf.len() - 4;
    let split = buf[tail..]
        .iter()
        .rposition(|b| !matches!(b, 0x80..=0xbf))
        .map_or(buf.len(), |i| tail + i);
    Ok((split, false))
}

fn check_lines(reader: &mut dyn BufRead, annotations: &[&Annotation]) -> io::Result<Vec<u64>> {
    let mut pending = Vec::new();
    for a in annotations {
        if let Anchor::Line {
            start,
            end,
            snapshot,
            ..
        } = &a.anchor
            && *start > 0
            && end >= start
        {
            pending.push(RangeCheck {
                id: a.id,
                start: *start,
                end: *end,
                remaining: snapshot,
            });
        }
    }
    pending.sort_unstable_by_key(|a| std::cmp::Reverse(a.start));
    let mut active = Vec::new();
    let mut matched = Vec::new();
    let mut buf = Vec::new();
    let mut offset = 0;
    let mut line = 1;
    while !pending.is_empty() || !active.is_empty() {
        while pending.last().is_some_and(|a| a.start == line) {
            active.push(pending.pop().unwrap());
        }
        if active.is_empty() {
            // A mismatch can leave the rest of the current line to skip.
            buf.clear();
            offset = 0;
            if reader.skip_until(b'\n')? == 0 {
                break;
            }
            line += 1;
            continue;
        }

        let (split, complete) = read_piece(reader, &mut buf)?;
        if buf.is_empty() && offset == 0 {
            break;
        }
        let bytes = &buf[..split];
        let bytes = match bytes.strip_suffix(b"\n") {
            Some(line) => line.strip_suffix(b"\r").unwrap_or(line),
            None => bytes,
        };
        let piece = String::from_utf8_lossy(bytes);
        active.retain_mut(|a| {
            let Some(expected) = a.remaining.first().and_then(|s| s.get(offset..)) else {
                return false;
            };
            if !complete {
                return expected.starts_with(piece.as_ref());
            }
            if expected != piece {
                return false;
            }
            a.remaining = &a.remaining[1..];
            if line == a.end && a.remaining.is_empty() {
                matched.push(a.id);
            }
            line < a.end
        });
        if complete {
            line = line.saturating_add(1);
            offset = 0;
        } else {
            offset += piece.len();
        }
        buf.drain(..split);
    }
    // Match lines().skip(start - 1).take(count).eq(snapshot) even when EOF
    // ends a range early and the saved snapshot is correspondingly short.
    for a in active.into_iter().chain(pending) {
        if a.remaining.is_empty() {
            matched.push(a.id);
        }
    }
    Ok(matched)
}

/// Project a source file into the existing renderer's right-side coordinates.
pub fn preview(git: &Git, right: &Right, path: &str) -> Result<FileDiff> {
    preview_cancellable(git, right, path, &AtomicBool::new(false))
}

pub(crate) fn preview_cancellable(
    git: &Git,
    right: &Right,
    path: &str,
    cancelled: &AtomicBool,
) -> Result<FileDiff> {
    let check = || -> Result<()> {
        ensure!(!cancelled.load(Ordering::Relaxed), "preview cancelled");
        Ok(())
    };
    check()?;
    let bytes = match right {
        Right::Worktree => worktree_bytes(git, path, MAX_PATCH_BYTES)?,
        Right::Rev(rev) => {
            let blob = blob(git, rev, path)?;
            check()?;
            if blob.size > MAX_PATCH_BYTES {
                None
            } else {
                Some(git.run(&["cat-file", "blob", &blob.oid])?)
            }
        }
    };
    let Some(bytes) = bytes else {
        return Ok(FileDiff {
            too_large: true,
            ..Default::default()
        });
    };
    check()?;
    let mut diff = FileDiff {
        source_bytes: Some(bytes.len()),
        fingerprint: Some(crate::annotation::content_hash(&bytes)),
        ..Default::default()
    };
    let Some(source) = text(&bytes) else {
        diff.binary = true;
        return Ok(diff);
    };
    for (i, line) in source.lines().enumerate() {
        if i % 1024 == 0 {
            check()?;
        }
        diff.lines.push(DiffLine {
            kind: LineKind::Context,
            old_no: None,
            new_no: Some(i as u32 + 1),
            text: line.to_owned(),
        });
    }
    Ok(diff)
}

/// Visit exact contents in request order. Missing files produce `None`. Returning
/// false cancels the rest of the batch. A single large file is read on its own.
pub fn batch(
    git: &Git,
    right: &Right,
    paths: &[String],
    callback: impl FnMut(&str, Option<&[u8]>) -> bool,
) -> Result<()> {
    visit(git, right, paths, usize::MAX, callback)
}

pub(crate) fn visit(
    git: &Git,
    right: &Right,
    paths: &[String],
    limit: usize,
    callback: impl FnMut(&str, Option<&[u8]>) -> bool,
) -> Result<()> {
    visit_cancellable(git, right, paths, limit, &AtomicBool::new(false), callback)
}

fn visit_cancellable(
    git: &Git,
    right: &Right,
    paths: &[String],
    limit: usize,
    cancelled: &AtomicBool,
    mut callback: impl FnMut(&str, Option<&[u8]>) -> bool,
) -> Result<()> {
    let Right::Rev(rev) = right else {
        for path in paths {
            if cancelled.load(Ordering::Relaxed) {
                break;
            }
            let bytes = worktree_bytes(git, path, limit).ok().flatten();
            if !callback(path, bytes.as_deref()) {
                break;
            }
        }
        return Ok(());
    };

    for chunk in paths.chunks(512) {
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        let mut info = blobs(git, rev, chunk)?;
        if cancelled.load(Ordering::Relaxed) {
            break;
        }
        for entry in &mut info {
            if entry.as_ref().is_some_and(|blob| blob.size > limit) {
                *entry = None;
            }
        }
        if !visit_blobs(git, chunk, &info, cancelled, &mut callback)? {
            break;
        }
    }
    Ok(())
}

fn visit_blobs(
    git: &Git,
    paths: &[String],
    info: &[Option<Blob>],
    cancelled: &AtomicBool,
    mut callback: impl FnMut(&str, Option<&[u8]>) -> bool,
) -> Result<bool> {
    let mut start = 0;
    while start < paths.len() {
        let mut input = String::new();
        let mut size = 0usize;
        let mut end = start;
        for blob in &info[start..] {
            if let Some(blob) = blob {
                if !input.is_empty() && size.saturating_add(blob.size) > MAX_PATCH_BYTES {
                    break;
                }
                input.push_str(&blob.oid);
                input.push('\n');
                size += blob.size;
            }
            end += 1;
        }
        if cancelled.load(Ordering::Relaxed) {
            return Ok(false);
        }
        let output = if input.is_empty() {
            Vec::new()
        } else {
            cat_file(git, &["cat-file", "--batch"], input.as_bytes())?
        };
        let mut rest = output.as_slice();
        for i in start..end {
            let bytes = match &info[i] {
                Some(blob) => blob.take(&mut rest)?,
                None => None,
            };
            if cancelled.load(Ordering::Relaxed) || !callback(&paths[i], bytes) {
                return Ok(false);
            }
        }
        start = end;
    }
    Ok(true)
}

/// Report each matching line once, with the same line numbers and text as preview.
pub fn search(
    git: &Git,
    right: &Right,
    paths: &[String],
    regex: &Regex,
    cancelled: &AtomicBool,
    mut callback: impl FnMut(&str, u32, &str),
) -> Result<()> {
    let active = || !cancelled.load(Ordering::Relaxed);
    visit_cancellable(
        git,
        right,
        paths,
        MAX_PATCH_BYTES,
        cancelled,
        |path, bytes| {
            if let Some(source) = bytes.and_then(text) {
                for (i, line) in source.lines().enumerate() {
                    if !active() {
                        return false;
                    }
                    if regex.is_match(line) {
                        callback(path, i as u32 + 1, line);
                    }
                }
            }
            active()
        },
    )
}
