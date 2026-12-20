//! File Category classification and the File Filter.

use std::collections::{BTreeSet, HashSet};

use anyhow::Result;
use globset::{Glob, GlobSet, GlobSetBuilder};

use crate::config::Config;
use crate::git::Git;

pub struct Categorizer {
    cats: Vec<(String, GlobSet)>,
    generated: HashSet<String>,
}

impl Categorizer {
    pub fn new(cfg: &Config) -> Result<Self> {
        let mut cats = Vec::new();
        for c in &cfg.categories {
            let mut b = GlobSetBuilder::new();
            for p in &c.patterns {
                b.add(Glob::new(p)?);
            }
            cats.push((c.name.clone(), b.build()?));
        }
        Ok(Self {
            cats,
            generated: HashSet::new(),
        })
    }

    /// Mark paths with `linguist-generated` set in `.gitattributes`.
    pub fn load_generated_attrs(
        &mut self,
        git: &Git,
        right: &crate::target::Right,
        paths: &[&str],
    ) {
        self.generated.clear();
        if paths.is_empty() {
            return;
        }
        let mut input = Vec::new();
        for p in paths {
            input.extend_from_slice(p.as_bytes());
            input.push(0);
        }
        let mut args = vec!["check-attr", "-z", "--stdin"];
        let source;
        if let crate::target::Right::Rev(rev) = right {
            source = format!("--source={rev}");
            args.push(&source);
        }
        args.push("linguist-generated");
        let Ok(out) = git.raw_stdin(&args, &input) else {
            return;
        };
        let fields: Vec<&[u8]> = out.stdout.split(|b| *b == 0).collect();
        for chunk in fields.chunks(3) {
            if let [path, _attr, value] = chunk
                && (*value == b"set" || *value == b"true")
            {
                self.generated
                    .insert(String::from_utf8_lossy(path).into_owned());
            }
        }
    }

    pub fn categorize(&self, path: &str) -> Option<&str> {
        for (name, set) in &self.cats {
            if name == "generated" && self.generated.contains(path) {
                return Some(name);
            }
            if set.is_match(path) {
                return Some(name);
            }
        }
        None
    }

    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.cats.iter().map(|(n, _)| n.as_str())
    }
}

/// Which categories are currently hidden. Not persisted between runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub hidden: BTreeSet<String>,
    pub hide_viewed: bool,
}

impl FileFilter {
    pub fn from_config(cfg: &Config) -> Self {
        Self {
            hidden: cfg
                .categories
                .iter()
                .filter(|c| c.hidden)
                .map(|c| c.name.clone())
                .collect(),
            hide_viewed: false,
        }
    }

    pub fn toggle(&mut self, cat: &str) {
        if !self.hidden.remove(cat) {
            self.hidden.insert(cat.to_string());
        }
    }

    pub fn hides(&self, category: Option<&str>, viewed: bool) -> bool {
        (self.hide_viewed && viewed) || category.is_some_and(|c| self.hidden.contains(c))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_categories() {
        let c = Categorizer::new(&Config::default()).unwrap();
        assert_eq!(c.categorize("Cargo.lock"), Some("lock"));
        assert_eq!(c.categorize("web/pnpm-lock.yaml"), Some("lock"));
        assert_eq!(c.categorize("pkg/foo_test.go"), Some("test"));
        assert_eq!(c.categorize("src/a.spec.ts"), Some("test"));
        assert_eq!(c.categorize("tests/it.rs"), Some("test"));
        assert_eq!(c.categorize("src/__snapshots__/x.snap"), Some("snapshot"));
        assert_eq!(c.categorize("api/v1/x.pb.go"), Some("generated"));
        assert_eq!(c.categorize("src/main.rs"), None);
    }

    #[test]
    fn filter_defaults() {
        let f = FileFilter::from_config(&Config::default());
        assert!(f.hides(Some("lock"), false));
        assert!(!f.hides(Some("test"), false));
        assert!(!f.hides(None, true));
    }
}
