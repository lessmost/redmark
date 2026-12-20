//! Review Feedback: ordered annotations for delivery and read-only exports.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use serde::Serialize;

use crate::annotation::{Anchor, AnnState, Annotation, Store};
use crate::model::Side;
use crate::session::Session;
use crate::target::Right;

pub const DEFAULT_TEMPLATE: &str = "Please address the following review comments on the current changes\n({target}, {count} comments):";
const MAX_SNAPSHOT: usize = 15;

/// Globals first, then diff order, then other paths alphabetically. Browsing
/// filters and path scopes never change session-wide delivery order.
pub fn ordered<'a>(session: &Session, store: &'a Store) -> Vec<&'a Annotation> {
    let order: HashMap<_, _> = session
        .files
        .iter()
        .enumerate()
        .map(|(i, f)| (f.path.as_str(), i + 1))
        .collect();
    let mut anns: Vec<_> = store.data.annotations.iter().collect();
    anns.sort_by_key(|a| {
        let file = if a.anchor == Anchor::Global {
            0
        } else {
            order.get(a.path.as_str()).copied().unwrap_or(usize::MAX)
        };
        (file, a.path.as_str(), a.sort_key(), a.id)
    });
    anns
}

pub fn render_json(
    session: &Session,
    anns: &[&Annotation],
    outdated: &HashSet<u64>,
) -> serde_json::Result<String> {
    #[derive(Serialize)]
    struct Entry<'a> {
        id: u64,
        path: Option<&'a str>,
        #[serde(flatten)]
        anchor: &'a Anchor,
        comment: &'a str,
        state: AnnState,
        outdated: bool,
    }
    #[derive(Serialize)]
    struct Export<'a> {
        session: &'a str,
        source: &'a str,
        annotations: Vec<Entry<'a>>,
    }
    let annotations = anns
        .iter()
        .map(|a| Entry {
            id: a.id,
            path: (a.anchor != Anchor::Global).then_some(a.path.as_str()),
            anchor: &a.anchor,
            comment: &a.body,
            state: a.state,
            outdated: outdated.contains(&a.id),
        })
        .collect();
    serde_json::to_string_pretty(&Export {
        session: &session.identity,
        source: match &session.resolved.right {
            Right::Worktree => "working tree",
            Right::Rev(sha) => sha,
        },
        annotations,
    })
}

/// When a review includes untouched files the comparison alone can be misleading
/// (for example, `main...main`). Name the branch and the source being read.
pub fn render_review(
    session: &Session,
    anns: &[&Annotation],
    template: Option<&str>,
    show_states: bool,
) -> String {
    if session.files.is_empty()
        || anns
            .iter()
            .any(|a| a.anchor != Anchor::Global && session.find(&a.path).is_none())
    {
        let name = session
            .identity
            .strip_prefix("refs/heads/")
            .unwrap_or(&session.identity);
        let source = match &session.resolved.right {
            Right::Worktree => format!("{name} · working tree"),
            Right::Rev(sha) if name == sha => sha.clone(),
            Right::Rev(sha) => format!("{name} @ {sha}"),
        };
        return render_markdown(
            &source,
            anns,
            template.or(Some(
                "Please address these review comments on {target} ({count}):",
            )),
            show_states,
        );
    }
    render_markdown(&session.label, anns, template, show_states)
}

pub fn render(target_label: &str, anns: &[&Annotation], template: Option<&str>) -> String {
    render_markdown(target_label, anns, template, false)
}

pub fn render_markdown(
    target_label: &str,
    anns: &[&Annotation],
    template: Option<&str>,
    show_states: bool,
) -> String {
    let mut out = template
        .unwrap_or(DEFAULT_TEMPLATE)
        .replace("{target}", target_label)
        .replace("{count}", &anns.len().to_string());
    out.push_str("\n\n");
    for (i, a) in anns.iter().enumerate() {
        let n = i + 1;
        let pad = " ".repeat(n.to_string().len() + 2);
        let _ = write!(out, "{n}. {}", location(a));
        if show_states {
            let _ = write!(out, " [{:?}]", a.state);
        }
        out.push('\n');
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
