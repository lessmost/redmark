//! Review Feedback: the agent-readable Markdown export of annotations.

use std::fmt::Write;

use crate::annotation::{Anchor, Annotation};
use crate::model::Side;

pub const DEFAULT_TEMPLATE: &str = "Please address the following review comments on the current changes\n({target}, {count} comments):";
const MAX_SNAPSHOT: usize = 15;

pub fn render(target_label: &str, anns: &[&Annotation], template: Option<&str>) -> String {
    let mut out = template
        .unwrap_or(DEFAULT_TEMPLATE)
        .replace("{target}", target_label)
        .replace("{count}", &anns.len().to_string());
    out.push_str("\n\n");
    for (i, a) in anns.iter().enumerate() {
        let n = i + 1;
        let pad = " ".repeat(n.to_string().len() + 2);
        let _ = writeln!(out, "{n}. {}", location(a));
        if let Anchor::Line { snapshot, .. } = &a.anchor {
            let _ = writeln!(out, "{pad}```{}", lang_for(&a.path));
            for line in truncate(snapshot) {
                if line.is_empty() {
                    out.push('\n');
                } else {
                    let _ = writeln!(out, "{pad}{line}");
                }
            }
            let _ = writeln!(out, "{pad}```");
        }
        for line in a.body.trim_end().lines() {
            if line.is_empty() {
                out.push('\n');
            } else {
                let _ = writeln!(out, "{pad}{line}");
            }
        }
        out.push('\n');
    }
    out.truncate(out.trim_end().len());
    out.push('\n');
    out
}

pub fn location(a: &Annotation) -> String {
    match &a.anchor {
        Anchor::Global => "(overall)".into(),
        Anchor::File => format!("{} (whole file)", a.path),
        Anchor::Line {
            side: Side::New,
            start,
            end,
            ..
        } if start == end => format!("{}:{start}", a.path),
        Anchor::Line {
            side: Side::New,
            start,
            end,
            ..
        } => format!("{}:{start}-{end}", a.path),
        Anchor::Line {
            side: Side::Old,
            start,
            end,
            ..
        } if start == end => {
            format!("{}:-{start} (deleted line)", a.path)
        }
        Anchor::Line {
            side: Side::Old,
            start,
            end,
            ..
        } => format!("{}:-{start}-{end} (deleted lines)", a.path),
    }
}

fn truncate(lines: &[String]) -> Vec<&str> {
    if lines.len() <= MAX_SNAPSHOT {
        return lines.iter().map(String::as_str).collect();
    }
    let half = MAX_SNAPSHOT / 2;
    let mut v: Vec<&str> = lines[..half].iter().map(String::as_str).collect();
    v.push("…");
    v.extend(lines[lines.len() - half..].iter().map(String::as_str));
    v
}

pub fn lang_for(path: &str) -> &'static str {
    let ext = path.rsplit_once('.').map(|(_, e)| e).unwrap_or("");
    match ext {
        "rs" => "rust",
        "go" => "go",
        "py" => "python",
        "ts" | "mts" | "cts" => "ts",
        "tsx" => "tsx",
        "js" | "mjs" | "cjs" => "js",
        "jsx" => "jsx",
        "rb" => "ruby",
        "java" => "java",
        "kt" | "kts" => "kotlin",
        "swift" => "swift",
        "c" | "h" => "c",
        "cc" | "cpp" | "cxx" | "hpp" | "hh" => "cpp",
        "cs" => "csharp",
        "sh" | "bash" | "zsh" => "bash",
        "json" => "json",
        "toml" => "toml",
        "yaml" | "yml" => "yaml",
        "md" => "markdown",
        "html" => "html",
        "css" => "css",
        "sql" => "sql",
        "lua" => "lua",
        "zig" => "zig",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::AnnState;

    fn ann(id: u64, path: &str, anchor: Anchor, body: &str) -> Annotation {
        Annotation {
            id,
            path: path.into(),
            anchor,
            body: body.into(),
            state: AnnState::Draft,
            created_at: 0,
            sent_at: None,
        }
    }

    #[test]
    fn renders_numbered_markdown() {
        let a = ann(
            1,
            "src/auth/login.rs",
            Anchor::Line {
                side: Side::New,
                start: 42,
                end: 42,
                snapshot: vec!["let token = req.header(\"Authorization\").unwrap();".into()],
            },
            "Don't unwrap here — return 401.",
        );
        let b = ann(
            2,
            "src/auth/session.rs",
            Anchor::File,
            "This file shouldn't change; revert it.",
        );
        let c = ann(
            3,
            "src/db/user.rs",
            Anchor::Line {
                side: Side::Old,
                start: 88,
                end: 88,
                snapshot: vec!["tx.commit()?;".into()],
            },
            "Why was the commit removed?",
        );
        insta::assert_snapshot!(render(
            "Branch Changes: main...feat/login",
            &[&a, &b, &c],
            None
        ));
    }

    #[test]
    fn truncates_long_snapshots() {
        let snap: Vec<String> = (1..=30).map(|i| format!("line{i}")).collect();
        let a = ann(
            1,
            "a.py",
            Anchor::Line {
                side: Side::New,
                start: 1,
                end: 30,
                snapshot: snap,
            },
            "x",
        );
        let out = render("T", &[&a], Some("Fix ({count}):"));
        assert!(out.starts_with("Fix (1):"));
        assert!(out.contains("line7\n   …\n   line24"));
        assert!(!out.contains("line8\n"));
    }
}
