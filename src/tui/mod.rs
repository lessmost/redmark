//! Terminal UI.

pub mod app;
mod code;
pub mod highlight;
pub mod rows;
pub mod search;
pub mod termprobe;
pub mod theme;
pub mod view;
mod worker;

use std::io::Write;
use std::sync::mpsc;
use std::time::Duration;

use anyhow::Result;
use ratatui::DefaultTerminal;
use ratatui::crossterm::event::{self, Event, KeyEventKind};

use app::{Action, App};

pub enum Msg {
    FsChanged,
    /// Background syntax highlighting finished for a generation.
    Highlighted(u64, highlight::Highlighted),
}

pub fn run(mut app: App, rx: mpsc::Receiver<Msg>) -> Result<()> {
    let mut terminal = ratatui::init();
    if let Some(p) = termprobe::probe() {
        app.set_terminal_theme(theme::Theme::from_terminal_palette(p));
    }
    let res = event_loop(&mut terminal, &mut app, &rx);
    ratatui::restore();
    res
}

fn event_loop(
    terminal: &mut DefaultTerminal,
    app: &mut App,
    rx: &mpsc::Receiver<Msg>,
) -> Result<()> {
    loop {
        search::poll(app);
        app.poll_preview();
        terminal.draw(|f| view::draw(f, app))?;
        if event::poll(Duration::from_millis(60))? {
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => {
                    if let Some(action) = app.on_key(k) {
                        match action {
                            Action::ExternalEdit(text) => {
                                let edited = external_edit(terminal, &text);
                                app.finish_external_edit(edited);
                            }
                        }
                    }
                }
                Event::Paste(s) => {
                    // Forward bracketed paste into the editor, if open.
                    if let Some(app::Overlay::Editor { area, .. }) = app.overlay.as_mut() {
                        area.insert_str(s);
                    }
                }
                _ => {}
            }
        }
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::FsChanged => app.on_fs_change(),
                Msg::Highlighted(gen_id, hl) => app.on_highlighted(gen_id, hl),
            }
        }
        if app.quit {
            return Ok(());
        }
    }
}

/// Suspend the TUI, edit `text` in `$EDITOR`, resume.
fn external_edit(terminal: &mut DefaultTerminal, text: &str) -> Option<String> {
    let editor = std::env::var("VISUAL")
        .or_else(|_| std::env::var("EDITOR"))
        .unwrap_or_else(|_| "vi".into());
    let path = std::env::temp_dir().join(format!("redmark-{}.md", std::process::id()));
    std::fs::File::create(&path)
        .and_then(|mut f| f.write_all(text.as_bytes()))
        .ok()?;
    ratatui::restore();
    let mut parts = editor.split_whitespace();
    let prog = parts.next().unwrap_or("vi");
    let status = std::process::Command::new(prog)
        .args(parts)
        .arg(&path)
        .status();
    *terminal = ratatui::init();
    let _ = terminal.clear();
    let out = status
        .ok()
        .filter(|s| s.success())
        .and_then(|_| std::fs::read_to_string(&path).ok());
    let _ = std::fs::remove_file(&path);
    out
}
