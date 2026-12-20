//! Full-context patch loading and parsing.
//!
//! Each file is diffed once with a huge `-U` so the whole file lands in one
//! hunk; the Hunks view is derived locally via [`crate::model::collapse`].

use anyhow::Result;

use crate::git::Git;
use crate::model::{DiffLine, FileChange, FileDiff, LineKind};
use crate::target::Resolved;

pub const MAX_PATCH_BYTES: usize = 5 * 1024 * 1024;
const FULL_CONTEXT: &str = "-U1000000";

pub fn load_file_diff(
    git: &Git,
    target: &Resolved,
    file: &FileChange,
    ignore_ws: bool,
) -> Result<FileDiff> {
    let out = if file.untracked {
        let mut args = vec![
            "diff",
            "--no-index",
            "--no-color",
            "--no-ext-diff",
            FULL_CONTEXT,
        ];
        if ignore_ws {
            args.push("-w");
        }
        args.extend(["--", "/dev/null", file.path.as_str()]);
        // --no-index exits 1 when files differ.
        let o = git.raw(&args)?;
        if o.status > 1 {
            anyhow::bail!("git diff --no-index failed: {}", o.stderr_str());
        }
        o.stdout
    } else {
        let revs = target.diff_args();
        let mut args: Vec<&str> = vec![
            "--literal-pathspecs",
            "diff",
            "--no-color",
            "--no-ext-diff",
            "-M",
            FULL_CONTEXT,
        ];
        if ignore_ws {
            args.push("-w");
        }
        args.extend(revs.iter().map(String::as_str));
        args.push("--");
        if let Some(old) = &file.old_path {
            args.push(old);
        }
        args.push(&file.path);
        git.run(&args)?
    };
    if out.len() > MAX_PATCH_BYTES {
        return Ok(FileDiff {
            too_large: true,
            ..Default::default()
        });
    }
    Ok(parse_patch(&out))
}

pub fn parse_patch(buf: &[u8]) -> FileDiff {
    let mut diff = FileDiff::default();
    let mut in_hunk = false;
    let (mut old_no, mut new_no) = (0u32, 0u32);
    let text = String::from_utf8_lossy(buf);
    let mut lines = text.split('\n').peekable();
    while let Some(raw) = lines.next() {
        if lines.peek().is_none() && raw.is_empty() {
            break; // trailing newline
        }
        if !in_hunk || raw.starts_with("@@") || raw.starts_with("diff --git") {
            if raw.starts_with("Binary files ") || raw.starts_with("GIT binary patch") {
                diff.binary = true;
            }
            if let Some((o, n)) = parse_hunk_header(raw) {
                old_no = o;
                new_no = n;
                in_hunk = true;
            } else if raw.starts_with("diff --git") {
                in_hunk = false;
            }
            continue;
        }
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let (kind, body) = match line.as_bytes().first() {
            Some(b' ') => (LineKind::Context, &line[1..]),
            Some(b'+') => (LineKind::Add, &line[1..]),
            Some(b'-') => (LineKind::Del, &line[1..]),
            Some(b'\\') => continue, // "\ No newline at end of file"
            None => (LineKind::Context, ""),
            _ => continue,
        };
        let (o, n) = match kind {
            LineKind::Context => {
                let r = (Some(old_no), Some(new_no));
                old_no += 1;
                new_no += 1;
                r
            }
            LineKind::Add => {
                new_no += 1;
                (None, Some(new_no - 1))
            }
            LineKind::Del => {
                old_no += 1;
                (Some(old_no - 1), None)
            }
        };
        diff.lines.push(DiffLine {
            kind,
            old_no: o,
            new_no: n,
            text: body.to_string(),
        });
    }
    diff
}

/// `@@ -a[,b] +c[,d] @@` → (a', c') where a'/c' are the first line numbers.
fn parse_hunk_header(line: &str) -> Option<(u32, u32)> {
    let rest = line.strip_prefix("@@ -")?;
    let (old, rest) = rest.split_once(" +")?;
    let (new, _) = rest.split_once(" @@")?;
    let start = |s: &str| -> Option<u32> {
        let mut it = s.split(',');
        let a: u32 = it.next()?.parse().ok()?;
        let count: u32 = it.next().map(|c| c.parse().unwrap_or(1)).unwrap_or(1);
        Some(if count == 0 { a + 1 } else { a })
    };
    Some((start(old)?, start(new)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    const PATCH: &str = "diff --git a/f.rs b/f.rs\nindex 1..2 100644\n--- a/f.rs\n+++ b/f.rs\n@@ -1,4 +1,4 @@\n fn a() {\n-    old();\n+    new();\n+    more();\n }\n-gone\n\\ No newline at end of file\n";

    #[test]
    fn parses_numbers_and_kinds() {
        let d = parse_patch(PATCH.as_bytes());
        let k: Vec<_> = d
            .lines
            .iter()
            .map(|l| (l.kind, l.old_no, l.new_no))
            .collect();
        assert_eq!(
            k,
            vec![
                (LineKind::Context, Some(1), Some(1)),
                (LineKind::Del, Some(2), None),
                (LineKind::Add, None, Some(2)),
                (LineKind::Add, None, Some(3)),
                (LineKind::Context, Some(3), Some(4)),
                (LineKind::Del, Some(4), None),
            ]
        );
        assert_eq!(d.lines[1].text, "    old();");
    }

    #[test]
    fn new_file_header() {
        let p = "@@ -0,0 +1,2 @@\n+a\n+b\n";
        let d = parse_patch(p.as_bytes());
        assert_eq!(d.lines[0].new_no, Some(1));
        assert_eq!(d.lines[1].new_no, Some(2));
        assert!(!d.has_side(crate::model::Side::Old));
    }

    #[test]
    fn binary_detected() {
        let p = "diff --git a/x.png b/x.png\nBinary files a/x.png and b/x.png differ\n";
        assert!(parse_patch(p.as_bytes()).binary);
    }

    #[test]
    fn crlf_and_empty_lines() {
        let p = "@@ -1,2 +1,2 @@\n a\r\n-\r\n+x\r\n";
        let d = parse_patch(p.as_bytes());
        assert_eq!(d.lines[0].text, "a");
        assert_eq!(d.lines[1].text, "");
        assert_eq!(d.lines[2].text, "x");
    }
}
