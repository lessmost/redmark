use std::path::PathBuf;
use std::sync::Arc;

use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand, ValueEnum};

use redmark::annotation::{Anchor, AnnState, Store};
use redmark::config::Config;
use redmark::git::Git;
use redmark::rex::RexCli;
use redmark::runner::{CommandRunner, SystemRunner};
use redmark::session::{Session, in_scope, outdated};
use redmark::target::{ReviewTarget, TargetKind, choose_target, find_worktree};
use redmark::{feedback, tui, watch};

/// Review code and changes, annotate them, and send feedback to a coding agent.
#[derive(Debug, Parser)]
#[command(name = "redmark", version)]
struct Cli {
    /// Repository directory (default: current directory).
    #[arg(long, short = 'C', global = true)]
    dir: Option<PathBuf>,
    /// Review another worktree, by path or branch name.
    #[arg(long, global = true)]
    worktree: Option<String>,
    /// Rex block (id or label) hosting the agent; skips auto-detection.
    #[arg(long, global = true)]
    agent_block: Option<String>,
    /// Color theme (default: terminal).
    #[arg(long, global = true)]
    theme: Option<String>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Review working changes if dirty, otherwise branch changes (default).
    Diff(Diff),
    /// Browse source in the working tree or at a Git revision.
    Review(Source),
    /// Export session drafts to stdout without opening the TUI.
    Feedback {
        #[command(flatten)]
        source: Source,
        /// Include Sent and Resolved annotations and label each state.
        #[arg(long)]
        all: bool,
        #[arg(long, value_enum, default_value = "markdown")]
        format: Format,
    },
}

#[derive(Debug, Args, Default)]
struct Diff {
    /// Compare HEAD with the working tree, including untracked files.
    #[arg(long, conflicts_with = "base")]
    working: bool,
    /// Compare HEAD with its merge base with this ref.
    #[arg(long, value_name = "REF")]
    base: Option<String>,
    /// Include uncommitted changes in the branch comparison.
    #[arg(long, short = 'u', requires = "base")]
    include_uncommitted: bool,
}

#[derive(Debug, Args)]
struct Source {
    /// Branch, remote-tracking ref, tag, or commit (default: working tree).
    #[arg(value_name = "REF")]
    reference: Option<String>,
    /// Restrict to these files or directories. Use file:line to jump to a line.
    #[arg(last = true, value_name = "PATH")]
    paths: Vec<String>,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Format {
    Markdown,
    Json,
}

fn main() -> Result<()> {
    let cli = Cli::parse();
    let runner: Arc<dyn CommandRunner> = Arc::new(SystemRunner);
    let start = match cli.dir {
        Some(d) => d,
        None => std::env::current_dir()?,
    };
    let mut git = Git::open(runner.clone(), &start)?;
    if let Some(spec) = &cli.worktree {
        let dir = find_worktree(&git, spec)?;
        git = Git::open(runner.clone(), &dir)?;
    }
    let git_dir = git.git_dir()?;
    let root = git.root.clone();
    let command = cli
        .command
        .unwrap_or_else(|| Command::Diff(Diff::default()));
    let (session, line) = match &command {
        Command::Review(source) | Command::Feedback { source, .. } => {
            let target = ReviewTarget::review(&git, source.reference.as_deref())?;
            let mut session =
                Session::load_code(git, target, false).context("failed to load source")?;
            let line = session.set_scope(&source.paths)?;
            // Exports can include deleted-line comments, but every browser
            // scope must also exist on the selected source (the right side).
            if matches!(command, Command::Review(_)) && !session.scopes.is_empty() {
                let scopes = session.scopes.clone();
                let paths = session.paths()?;
                for scope in &scopes {
                    ensure!(
                        scope.is_empty()
                            || paths
                                .iter()
                                .any(|p| in_scope(p, std::slice::from_ref(scope))),
                        "path not found in source: {scope}"
                    );
                }
            }
            (session, line)
        }
        Command::Diff(diff) => {
            let target = choose_target(
                &git,
                diff.working.then_some(TargetKind::Working),
                diff.base.as_deref(),
                diff.include_uncommitted,
            )?;
            let session = Session::load(git, target, false).context("failed to load changes")?;
            // Only an implicit base may fall back to a source-only review.
            ensure!(
                diff.base.is_none() || !session.resolved.unavailable,
                "{}",
                session.label
            );
            (session, None)
        }
    };
    let mut cfg = Config::load(&root)?;
    if let Some(theme) = cli.theme {
        cfg.theme = theme;
    }
    let path = Store::file_path(&git_dir, &session.identity);
    if let Command::Feedback { all, format, .. } = command {
        let mut store = Store::snapshot(path)?;
        // Follow the same Git renames as the TUI, but never write an export back.
        session.align_store(&mut store)?;
        let mut anns = feedback::ordered(&session, &store);
        anns.retain(|a| {
            (all || a.state == AnnState::Draft)
                && (session.scopes.is_empty()
                    || (a.anchor != Anchor::Global && in_scope(&a.path, &session.scopes)))
        });
        match format {
            Format::Json => println!(
                "{}",
                feedback::render_json(&session, &anns, &outdated(&session, &store))?
            ),
            Format::Markdown if anns.is_empty() => {
                eprintln!("no matching annotations");
            }
            Format::Markdown => print!(
                "{}",
                feedback::render_review(&session, &anns, cfg.feedback_template.as_deref(), all)
            ),
        }
        return Ok(());
    }

    let store = Store::load(path)?;
    let rex = RexCli::detect(runner, &root);
    let mut app = tui::app::App::new(session, cfg, store, rex, cli.agent_block)?;
    let (tx, rx) = std::sync::mpsc::channel();
    app.bg_tx = Some(tx.clone());
    if matches!(command, Command::Review(_)) {
        app.enter_code(line)?;
    }
    let _watcher = watch::spawn(&root, &git_dir, move || {
        let _ = tx.send(tui::Msg::FsChanged);
    })
    .ok();
    tui::run(app, rx)
}
