//! Rex (Superlogical) integration via the `rex` CLI.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result, bail};
use serde::Deserialize;

use crate::runner::CommandRunner;

#[derive(Clone)]
pub struct RexCli {
    runner: Arc<dyn CommandRunner>,
    bin: String,
    /// The block redmark itself runs in (`$REX_BLOCK`).
    pub self_block: Option<String>,
    cwd: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct BlockInfo {
    pub block_id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub flavor: String,
    #[serde(default)]
    pub window_id: String,
}

#[derive(Debug, Deserialize)]
struct BlockList {
    blocks: Vec<BlockInfo>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockDetails {
    pub info: Option<BlockInfo>,
    pub process: Option<String>,
    pub cwd: Option<String>,
    pub status_app: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    pub id: String,
    pub label: String,
    pub process: String,
    pub cwd: String,
    pub is_agent: bool,
    pub in_checkout: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    Found(Candidate),
    Choose(Vec<Candidate>),
}

impl RexCli {
    /// Detect whether we're inside Rex with a usable CLI.
    pub fn detect(runner: Arc<dyn CommandRunner>, cwd: &Path) -> Option<Self> {
        if std::env::var("TERM_PROGRAM").ok().as_deref() != Some("rex") {
            return None;
        }
        let bin = find_bin()?;
        Some(Self {
            runner,
            bin,
            self_block: std::env::var("REX_BLOCK").ok().filter(|s| !s.is_empty()),
            cwd: cwd.to_path_buf(),
        })
    }

    pub fn new(
        runner: Arc<dyn CommandRunner>,
        bin: &str,
        self_block: Option<String>,
        cwd: &Path,
    ) -> Self {
        Self {
            runner,
            bin: bin.to_string(),
            self_block,
            cwd: cwd.to_path_buf(),
        }
    }

    fn run(&self, args: &[&str], stdin: Option<&[u8]>) -> Result<Vec<u8>> {
        let out = self.runner.run(&self.bin, args, &self.cwd, stdin)?;
        if !out.success() {
            bail!(
                "rex {} failed: {}",
                args.first().unwrap_or(&""),
                out.stderr_str().trim()
            );
        }
        Ok(out.stdout)
    }

    /// Blocks in the current session (all windows/tabs).
    pub fn list_blocks(&self) -> Result<Vec<BlockInfo>> {
        let out = self.run(&["block", "ls", "--json", "--short=false"], None)?;
        let list: BlockList =
            serde_json::from_slice(&out).context("unexpected `rex block ls` output")?;
        Ok(list.blocks)
    }

    pub fn details(&self, id: &str) -> BlockDetails {
        let mut d = BlockDetails::default();
        if let Ok(out) = self.run(&["block", "call", "-b", id, "process"], None)
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out)
        {
            let fg = &v["foreground"];
            d.process = fg["name"].as_str().map(str::to_string);
            d.cwd = fg["cwd"].as_str().map(str::to_string);
        }
        if let Ok(out) = self.run(&["block", "call", "-b", id, "program_status"], None)
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out)
        {
            d.status_app = v["records"][0]["app"].as_str().map(str::to_string);
        }
        if d.cwd.is_none()
            && let Ok(out) = self.run(&["block", "call", "-b", id, "pwd"], None)
            && let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out)
        {
            d.cwd = v["pwd"].as_str().map(file_url_path);
        }
        d
    }

    /// Paste `text` into `block`; optionally press Enter atomically.
    pub fn send(&self, block: &str, text: &str, submit: bool) -> Result<()> {
        let mut args = vec!["send", "-b", block];
        if submit {
            args.push("--submit");
        }
        self.run(&args, Some(text.as_bytes()))?;
        Ok(())
    }

    /// Resolve the Agent Block: explicit flag, else auto-detect, else let the user choose.
    pub fn resolve_agent_block(
        &self,
        checkout: &Path,
        agents: &[String],
        flag: Option<&str>,
    ) -> Result<Resolution> {
        let blocks = self.list_blocks()?;
        let mut cands: Vec<Candidate> = Vec::new();
        for b in blocks {
            if self
                .self_block
                .as_deref()
                .is_some_and(|s| same_block(s, &b.block_id))
            {
                continue;
            }
            let d = self.details(&b.block_id);
            let process = d.process.clone().unwrap_or_default();
            let cwd = d.cwd.clone().unwrap_or_default();
            let is_agent = agents.iter().any(|a| a == &process)
                || d.status_app
                    .as_ref()
                    .is_some_and(|app| agents.iter().any(|a| a == app));
            let in_checkout = !cwd.is_empty() && path_within(Path::new(&cwd), checkout);
            cands.push(Candidate {
                id: b.block_id.clone(),
                label: b.label.clone(),
                process,
                cwd,
                is_agent,
                in_checkout,
            });
        }
        if let Some(f) = flag {
            return cands
                .iter()
                .find(|c| c.label == f || same_block(f, &c.id))
                .cloned()
                .map(Resolution::Found)
                .ok_or_else(|| anyhow::anyhow!("no Rex block matches `{f}`"));
        }
        Ok(pick(cands))
    }
}

/// Pure decision step, split out for testing.
pub fn pick(mut cands: Vec<Candidate>) -> Resolution {
    let matches: Vec<Candidate> = cands
        .iter()
        .filter(|c| c.is_agent && c.in_checkout)
        .cloned()
        .collect();
    if matches.len() == 1 {
        return Resolution::Found(matches.into_iter().next().unwrap());
    }
    if !matches.is_empty() {
        return Resolution::Choose(matches);
    }
    // Agents first, then blocks in the checkout.
    cands.sort_by_key(|c| (!c.is_agent, !c.in_checkout));
    Resolution::Choose(cands)
}

/// Block ids may be full (`block:uuid`) or short suffixes.
pub fn same_block(a: &str, b: &str) -> bool {
    let strip = |s: &str| s.trim_start_matches("block:").to_string();
    let (a, b) = (strip(a), strip(b));
    a == b || (a.len() >= 6 && b.ends_with(&a)) || (b.len() >= 6 && a.ends_with(&b))
}

fn path_within(p: &Path, root: &Path) -> bool {
    let canon = |x: &Path| x.canonicalize().unwrap_or_else(|_| x.to_path_buf());
    canon(p).starts_with(canon(root))
}

fn file_url_path(url: &str) -> String {
    // file://host/path → /path
    url.strip_prefix("file://")
        .and_then(|rest| rest.find('/').map(|i| rest[i..].to_string()))
        .unwrap_or_else(|| url.to_string())
}

fn find_bin() -> Option<String> {
    if let Some(dir) = std::env::var_os("REX_BIN_DIR") {
        let p = PathBuf::from(dir).join("rex");
        if p.is_file() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join("rex"))
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::Output;
    use std::sync::Mutex;

    fn cand(id: &str, agent: bool, inside: bool) -> Candidate {
        Candidate {
            id: id.into(),
            label: id.into(),
            process: if agent { "claude".into() } else { "zsh".into() },
            cwd: "/r".into(),
            is_agent: agent,
            in_checkout: inside,
        }
    }

    #[test]
    fn pick_single_match() {
        let r = pick(vec![
            cand("a", false, true),
            cand("b", true, true),
            cand("c", true, false),
        ]);
        assert_eq!(r, Resolution::Found(cand("b", true, true)));
    }

    #[test]
    fn pick_multiple_or_none() {
        assert!(
            matches!(pick(vec![cand("a", true, true), cand("b", true, true)]), Resolution::Choose(v) if v.len() == 2)
        );
        match pick(vec![cand("a", false, false), cand("b", true, false)]) {
            Resolution::Choose(v) => assert_eq!(v[0].id, "b"),
            _ => panic!(),
        }
    }

    #[test]
    fn short_ids_match() {
        assert!(same_block("block:01a2-7a7fa9", "7a7fa9"));
        assert!(!same_block("block:01a2-7a7fa9", "865b91"));
    }

    #[test]
    fn file_url() {
        assert_eq!(file_url_path("file://host.local/Users/x/p"), "/Users/x/p");
    }

    /// Fake rex: answers `block ls` and `block call` from canned JSON.
    struct FakeRex {
        sent: Mutex<Vec<(Vec<String>, String)>>,
        root: String,
    }
    impl CommandRunner for FakeRex {
        fn run(
            &self,
            _p: &str,
            args: &[&str],
            _cwd: &Path,
            stdin: Option<&[u8]>,
        ) -> Result<Output> {
            let ok = |s: String| {
                Ok(Output {
                    status: 0,
                    stdout: s.into_bytes(),
                    stderr: vec![],
                })
            };
            match args {
                ["block", "ls", ..] => ok(r#"{"blocks":[{"block_id":"block:self-aaaaaa","label":"me"},{"block_id":"block:x-bbbbbb","label":"agent"},{"block_id":"block:y-cccccc","label":"shell"}]}"#.into()),
                ["block", "call", "-b", id, "process"] => {
                    let (name, cwd) = if id.ends_with("bbbbbb") { ("claude", self.root.as_str()) } else { ("zsh", "/tmp") };
                    ok(format!(r#"{{"foreground":{{"name":"{name}","cwd":"{cwd}"}}}}"#))
                }
                ["block", "call", ..] => ok("{}".into()),
                ["send", ..] => {
                    self.sent.lock().unwrap().push((
                        args.iter().map(|s| s.to_string()).collect(),
                        String::from_utf8_lossy(stdin.unwrap_or_default()).into_owned(),
                    ));
                    ok(String::new())
                }
                _ => Ok(Output { status: 1, ..Default::default() }),
            }
        }
    }

    #[test]
    fn resolves_and_sends_via_fake_cli() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().to_string_lossy().into_owned();
        let fake = Arc::new(FakeRex {
            sent: Mutex::new(vec![]),
            root: root.clone(),
        });
        let rex = RexCli::new(
            fake.clone(),
            "rex",
            Some("block:self-aaaaaa".into()),
            dir.path(),
        );
        let agents = vec!["claude".to_string()];
        let r = rex.resolve_agent_block(dir.path(), &agents, None).unwrap();
        let Resolution::Found(c) = r else {
            panic!("expected found: {r:?}")
        };
        assert_eq!(c.label, "agent");
        rex.send(&c.id, "hello", false).unwrap();
        rex.send(&c.id, "go", true).unwrap();
        let sent = fake.sent.lock().unwrap();
        assert_eq!(sent[0].0, vec!["send", "-b", "block:x-bbbbbb"]);
        assert_eq!(sent[0].1, "hello");
        assert!(sent[1].0.contains(&"--submit".to_string()));
        // Explicit flag by label.
        let r = rex
            .resolve_agent_block(dir.path(), &agents, Some("shell"))
            .unwrap();
        assert!(matches!(r, Resolution::Found(c) if c.label == "shell"));
    }
}
