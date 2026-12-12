use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result};
use clap::{Parser, ValueEnum};

use redmark::annotation::{AnnState, Store};
use redmark::config::Config;
use redmark::git::Git;
use redmark::rex::RexCli;
use redmark::runner::{CommandRunner, SystemRunner};
use redmark::session::Session;
use redmark::target::{TargetKind, choose_target, find_worktree};
use redmark::{feedback, tui, watch};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum TargetArg {
    Working,
    Branch,
}

/// Review AI-agent code changes, annotate them, and send feedback back to the agent.
#[derive(Debug, Parser)]
#[command(name = "redmark", version)]
struct Cli {
    /// What to review (default: working changes if the tree is dirty, else branch changes).
    #[arg(long, value_enum)]
    target: Option<TargetArg>,
    /// Base ref for branch changes (default: the repo's default branch). Implies --target branch.
    #[arg(long)]
    base: Option<String>,
    /// For branch changes, also include uncommitted working-tree changes.
    #[arg(long, short = 'u')]
    include_uncommitted: bool,
    /// Review another worktree, by path or branch name.
    #[arg(long)]
    worktree: Option<String>,
    /// Rex block (id or label) hosting the agent; skips auto-detection.
    #[arg(long)]
    agent_block: Option<String>,
    /// Print Draft annotations as Review Feedback to stdout and exit (no TUI).
    #[arg(long)]
    print_feedback: bool,
    /// Color theme (default: terminal; e.g. dark, light, tokyo-night, gruvbox-dark, solarized-dark, solarized-light).
    #[arg(long)]
    theme: Option<String>,
    /// Repository directory (default: current directory).
    #[arg(long, short = 'C')]
    dir: Option<PathBuf>,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let runner: Arc<dyn CommandRunner> = Arc::new(SystemRunner);
    let start = match &cli.dir {
        Some(d) => d.clone(),
        None => std::env::current_dir()?,
    };
    let mut git = Git::open(runner.clone(), &start)?;
    if let Some(spec) = &cli.worktree {
        let dir = find_worktree(&git, spec)?;
        git = Git::open(runner.clone(), &dir)?;
    }
    let kind = cli.target.map(|t| match t {
        TargetArg::Working => TargetKind::Working,
        TargetArg::Branch => TargetKind::Branch,
    });
    let target = choose_target(&git, kind, cli.base.as_deref(), cli.include_uncommitted)?;
    let mut cfg = Config::load(&git.root)?;
    if let Some(t) = &cli.theme {
        cfg.theme = t.clone();
    }
    let store = Store::load(Store::file_path(&git.git_dir()?, &target.key()))?;

    if cli.print_feedback {
        let session = Session::load(git, target, false)?;
        let order: std::collections::HashMap<&str, usize> = session
            .files
            .iter()
            .enumerate()
            .map(|(i, f)| (f.path.as_str(), i))
            .collect();
        let mut anns: Vec<_> = store
            .data
            .annotations
            .iter()
            .filter(|a| a.state == AnnState::Draft)
            .collect();
        anns.sort_by_key(|a| {
            let file_ord = if a.anchor == redmark::annotation::Anchor::Global {
                0
            } else {
                order
                    .get(a.path.as_str())
                    .map(|i| i + 1)
                    .unwrap_or(usize::MAX)
            };
            (file_ord, a.path.clone(), a.sort_key(), a.id)
        });
        if anns.is_empty() {
            eprintln!("no Draft annotations");
            return Ok(());
        }
        print!(
            "{}",
            feedback::render(&session.label, &anns, cfg.feedback_template.as_deref())
        );
        return Ok(());
    }

    let git_dir = git.git_dir()?;
    let root = git.root.clone();
    let session = Session::load(git, target, false).context("failed to load changes")?;
    let rex = RexCli::detect(runner, &root);
    let mut app = tui::app::App::new(session, cfg, store, rex, cli.agent_block)?;

    let (tx, rx) = std::sync::mpsc::channel();
    app.bg_tx = Some(tx.clone());
    let _watcher = watch::spawn(&root, &git_dir, move || {
        let _ = tx.send(tui::Msg::FsChanged);
    })
    .ok();
    tui::run(app, rx)
}
