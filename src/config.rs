//! Layered configuration: built-in → user → project.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use serde::Deserialize;

#[derive(Debug, Clone, PartialEq)]
pub struct CategoryConfig {
    pub name: String,
    pub patterns: Vec<String>,
    pub hidden: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    /// Ordered by match priority (custom first, then built-ins).
    pub categories: Vec<CategoryConfig>,
    pub agents: Vec<String>,
    pub rex_submit: bool,
    pub auto_reload: bool,
    pub feedback_template: Option<String>,
    pub osc52: bool,
    pub system_clipboard: bool,
    pub theme: String,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    categories: BTreeMap<String, RawCategory>,
    agents: Option<Vec<String>>,
    auto_reload: Option<bool>,
    theme: Option<String>,
    rex: Option<RawRex>,
    feedback: Option<RawFeedback>,
    clipboard: Option<RawClipboard>,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum RawCategory {
    Patterns(Vec<String>),
    Full {
        patterns: Option<Vec<String>>,
        #[serde(default)]
        mode: Mode,
        hidden: Option<bool>,
    },
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Mode {
    #[default]
    Append,
    Replace,
}

#[derive(Debug, Deserialize)]
struct RawRex {
    submit: Option<bool>,
}
#[derive(Debug, Deserialize)]
struct RawFeedback {
    template: Option<String>,
}
#[derive(Debug, Deserialize)]
struct RawClipboard {
    osc52: Option<bool>,
    system: Option<bool>,
}

fn s(v: &[&str]) -> Vec<String> {
    v.iter().map(|x| x.to_string()).collect()
}

impl Default for Config {
    fn default() -> Self {
        let cat = |name: &str, pats: &[&str], hidden: bool| CategoryConfig {
            name: name.into(),
            patterns: s(pats),
            hidden,
        };
        Self {
            categories: vec![
                cat(
                    "lock",
                    &[
                        "**/Cargo.lock",
                        "**/package-lock.json",
                        "**/npm-shrinkwrap.json",
                        "**/pnpm-lock.yaml",
                        "**/yarn.lock",
                        "**/bun.lock",
                        "**/bun.lockb",
                        "**/go.sum",
                        "**/poetry.lock",
                        "**/uv.lock",
                        "**/Pipfile.lock",
                        "**/Gemfile.lock",
                        "**/composer.lock",
                        "**/flake.lock",
                        "**/Package.resolved",
                        "**/pubspec.lock",
                        "**/mix.lock",
                    ],
                    true,
                ),
                cat("snapshot", &["*.snap", "**/__snapshots__/**"], true),
                cat(
                    "generated",
                    &[
                        "*.pb.go",
                        "*_pb2.py",
                        "*.pb.ts",
                        "*.min.js",
                        "*.min.css",
                        "**/dist/**",
                        "*.generated.*",
                        "*.g.dart",
                    ],
                    true,
                ),
                cat(
                    "test",
                    &[
                        "**/tests/**",
                        "**/test/**",
                        "**/__tests__/**",
                        "**/spec/**",
                        "*_test.go",
                        "*_test.rs",
                        "*_test.py",
                        "**/test_*.py",
                        "*.test.*",
                        "*.spec.*",
                        "*Test.java",
                        "*Test.kt",
                        "*Tests.swift",
                        "*_spec.rb",
                    ],
                    false,
                ),
            ],
            agents: s(&[
                "claude",
                "codex",
                "gemini",
                "agy",
                "antigravity",
                "opencode",
                "aider",
                "amp",
                "cursor-agent",
                "goose",
                "crush",
                "qwen",
            ]),
            rex_submit: false,
            auto_reload: false,
            feedback_template: None,
            osc52: true,
            system_clipboard: true,
            theme: "terminal".into(),
        }
    }
}

impl Config {
    pub fn user_path() -> Option<PathBuf> {
        if let Some(x) = std::env::var_os("XDG_CONFIG_HOME") {
            return Some(PathBuf::from(x).join("redmark/config.toml"));
        }
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config/redmark/config.toml"))
    }

    pub fn load(repo_root: &Path) -> Result<Self> {
        let mut cfg = Config::default();
        if let Some(p) = Self::user_path() {
            cfg.merge_file(&p)?;
        }
        cfg.merge_file(&repo_root.join(".redmark.toml"))?;
        Ok(cfg)
    }

    fn merge_file(&mut self, path: &Path) -> Result<()> {
        match std::fs::read_to_string(path) {
            Ok(text) => self
                .merge_str(&text)
                .with_context(|| format!("invalid config {}", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e.into()),
        }
    }

    pub fn merge_str(&mut self, text: &str) -> Result<()> {
        let raw: RawConfig = toml::from_str(text)?;
        for (name, rc) in raw.categories {
            let (patterns, mode, hidden) = match rc {
                RawCategory::Patterns(p) => (Some(p), Mode::Append, None),
                RawCategory::Full {
                    patterns,
                    mode,
                    hidden,
                } => (patterns, mode, hidden),
            };
            if let Some(existing) = self.categories.iter_mut().find(|c| c.name == name) {
                if let Some(p) = patterns {
                    if mode == Mode::Replace {
                        existing.patterns = p;
                    } else {
                        existing.patterns.extend(p);
                    }
                }
                if let Some(h) = hidden {
                    existing.hidden = h;
                }
            } else {
                // Custom categories take priority over built-ins.
                let pos = self
                    .categories
                    .iter()
                    .position(|c| BUILTIN.contains(&c.name.as_str()))
                    .unwrap_or(0);
                self.categories.insert(
                    pos,
                    CategoryConfig {
                        name,
                        patterns: patterns.unwrap_or_default(),
                        hidden: hidden.unwrap_or(false),
                    },
                );
            }
        }
        if let Some(a) = raw.agents {
            self.agents = a;
        }
        if let Some(v) = raw.auto_reload {
            self.auto_reload = v;
        }
        if let Some(t) = raw.theme {
            self.theme = t;
        }
        if let Some(v) = raw.rex.and_then(|r| r.submit) {
            self.rex_submit = v;
        }
        if let Some(t) = raw.feedback.and_then(|f| f.template) {
            self.feedback_template = Some(t);
        }
        if let Some(c) = raw.clipboard {
            if let Some(v) = c.osc52 {
                self.osc52 = v;
            }
            if let Some(v) = c.system {
                self.system_clipboard = v;
            }
        }
        Ok(())
    }
}

pub const BUILTIN: &[&str] = &["lock", "snapshot", "generated", "test"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merge_append_replace_custom() {
        let mut c = Config::default();
        c.merge_str(
            r#"
            auto_reload = true
            [categories]
            docs = ["docs/**", "*.md"]
            test = { hidden = true, patterns = ["e2e/**"] }
            lock = { mode = "replace", patterns = ["only.lock"] }
            [rex]
            submit = true
            "#,
        )
        .unwrap();
        assert!(c.auto_reload && c.rex_submit);
        assert_eq!(c.categories[0].name, "docs");
        let test = c.categories.iter().find(|x| x.name == "test").unwrap();
        assert!(
            test.hidden && test.patterns.contains(&"e2e/**".to_string()) && test.patterns.len() > 1
        );
        let lock = c.categories.iter().find(|x| x.name == "lock").unwrap();
        assert_eq!(lock.patterns, vec!["only.lock".to_string()]);
    }

    #[test]
    fn unknown_key_is_error() {
        assert!(Config::default().merge_str("bogus = 1").is_err());
    }
}
