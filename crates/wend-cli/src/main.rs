//! The `wend` binary: the terminal frontend for `wend-core`.

use std::{
    env, fs,
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
};

use anyhow::{Context, Result, anyhow};
use wend_core::{
    editor::Editor,
    frame::Area,
    input::{
        Failure, Input, Message,
        action::{Action, EditorAction},
    },
    places::Places,
};
use wend_term::{event, screen};

use crate::{
    files::Files,
    lsp::Lsp,
    router::{Routed, Router},
    trust::Trust,
};

mod agent;
mod args;
mod config;
mod editor_loop;
mod files;
mod git;
mod grammar;
mod harness_worker;
mod input;
mod language;
mod lsp;
mod mcp;
mod preview;
mod process;
mod real_path;
mod resolve;
mod router;
mod search;
mod shell;
mod store;
mod theme;
mod trust;
mod ui;
mod watch;

fn main() -> Result<()> {
    let command = args::parse_args()?;
    match command {
        args::Command::Edit(file) => edit(file),
        args::Command::Ui(scene) => ui::run(scene.as_deref()),
        other => subcommand(&other),
    }
}

/// Does what a subcommand asks, which prints something and ends.
fn subcommand(command: &args::Command) -> Result<()> {
    match command {
        // Started by `main`, which has the terminal to take over
        args::Command::Edit(_) | args::Command::Ui(_) => Ok(()),
        args::Command::Print(text) => print(&format!("{text}\n")),
        args::Command::DefaultConfig => print(config::DEFAULT),
        args::Command::CheckConfig => print(&format!("{}\n", config::check()?)),
        args::Command::Theme(name) => print(config::theme::built_in(name)?),
        args::Command::ListThemes => print(&format!("{}\n", config::theme::names().join("\n"))),
        args::Command::Agent(request) => agent::run(request),
        args::Command::Mcp { root } => mcp::run(root.as_deref()),
        args::Command::Grammar(task) => {
            let said = grammar::run(task)?;
            if said.is_empty() {
                Ok(())
            } else {
                print(&format!("{said}\n"))
            }
        }
    }
}

/// Runs the editor on `file`, or on an unnamed buffer, until it quits.
fn edit(file: Option<Box<Path>>) -> Result<()> {
    // Before the terminal is taken over, so a mistake in the file is shown where it can be read
    let config::Loaded {
        config,
        languages,
        problem: config_problem,
    } = config::load();
    let (theme, theme_problem) = config::theme::load_or_default(&config.theme);
    let problems: Vec<_> = config_problem.into_iter().chain(theme_problem).collect();

    let (output_tx, output_rx) = mpsc::channel();
    let (input_tx, input_rx) = mpsc::channel();
    let panicked = Arc::new(AtomicBool::new(false));
    let hook_panicked = Arc::clone(&panicked);
    let panic_tx = input_tx.clone();
    // Restore before the default hook prints, or the message is lost on the alternate screen
    // and the shell is left in raw mode. Setting `panicked` and sending ForceQuit stops the
    // draw loop so a background thread panic cannot keep drawing onto the restored terminal.
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        if !hook_panicked.swap(true, Ordering::SeqCst) {
            screen::restore_terminal();
        }
        default_hook(panic_info);
        drop(panic_tx.send(Input::Action(Action::Editor(EditorAction::ForceQuit))));
    }));
    let root = env::current_dir().context("failed to read the current folder")?;
    let trust = Trust::load(config::trust_file());
    let is_trusted = trust.covers(&root);
    // Everything that isn't drawing is on a thread of its own, behind the router
    let lsp = Lsp::new(languages.clone(), trust, input_tx.clone());
    let mut router = Router::new(
        Files::new(input_tx.clone(), lsp.saver()),
        search::Search::new(&config.search, input_tx.clone()),
        shell::Shell::new(input_tx.clone()),
        harness_worker::HarnessWorker::new(
            config.harness.clone(),
            config.runners.clone(),
            root.clone(),
            input_tx.clone(),
        ),
        lsp,
        languages,
        watch::Watch::new(input_tx.clone()),
        input_tx.clone(),
    );

    let _guard = screen::TerminalGuard::enter().context("failed to set up the terminal")?;

    let area = screen::size().context("failed to read the terminal size")?;
    let editor = Editor::new(area, &config).context("failed to start the editor")?;

    input_tx
        .send(Input::Theme(Box::new(theme)))
        .context("failed to send the theme")?;
    send_start(&input_tx, area, &root, is_trusted, &problems, file)?;

    let editor_thread = thread::spawn(move || editor_loop::run(editor, &input_rx, &output_tx));

    let terminal_tx = input_tx.clone();
    thread::spawn(move || {
        while let Ok(event) = event::read() {
            // The editor is gone, nobody is left to read input
            if terminal_tx.send(input::to_input(event)).is_err() {
                return;
            }
        }
        // Closed stdin or a detached terminal can never deliver another key, so stop cleanly
        drop(terminal_tx.send(Input::Action(Action::Editor(EditorAction::ForceQuit))));
    });

    // What the terminal shows, so the next frame only writes what differs from it
    let mut terminal = screen::Screen::new();
    let mut quit = false;

    for output in output_rx {
        if panicked.load(Ordering::SeqCst) {
            break;
        }
        let frame = match router.route(output)? {
            Routed::Frame(frame) => frame,
            Routed::Quit => {
                quit = true;
                break;
            }
            Routed::Handed => continue,
        };
        if panicked.load(Ordering::SeqCst) {
            break;
        }
        let replaced = terminal
            .present(frame, &mut io::stdout().lock())
            .context("failed to draw the screen")?;

        // The editor gets the frame before this one back, which is no longer on screen
        if let Some(replaced) = replaced
            && input_tx.send(Input::Drawn(replaced)).is_err()
        {
            break;
        }
    }

    // Drop the router before joining/returning so background processes stop cleanly
    drop(router);

    // If the loop ended without a normal quit, join unconditionally so an editor thread error
    // or panic is never lost to a race with `is_finished()`
    if !quit {
        editor_thread
            .join()
            .map_err(|_| anyhow!("the editor thread panicked"))??;
    }
    if panicked.load(Ordering::SeqCst) {
        return Err(anyhow!("a background thread panicked"));
    }

    Ok(())
}

/// Sends what the editor is started with, in the order it has to get it.
fn send_start(
    input_tx: &mpsc::Sender<Input>,
    area: Area,
    root: &Path,
    is_trusted: bool,
    problems: &[String],
    file: Option<Box<Path>>,
) -> Result<()> {
    // Resolved as the files are, or a home behind a link would hold none of them
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| fs::canonicalize(&home).unwrap_or(home));
    // First, since every path that comes after is read against where the editor is
    input_tx
        .send(Input::Start {
            places: Places::new(root, home.as_deref()),
            is_trusted,
        })
        .context("the editor stopped before it was started")?;
    // The editor draws when an input reaches it, so this makes the first frame, which a start
    // with no file would otherwise wait for a key to get
    input_tx
        .send(Input::Resize(area))
        .context("the editor stopped before it was sized")?;
    // Told with the first frame, since the editor starts on the defaults
    if !problems.is_empty() {
        input_tx
            .send(Input::Message(Message::Failed(Failure::Config {
                reason: problems.join("; ").into(),
            })))
            .context("the editor stopped before the config problem was sent")?;
    }
    // No file opens straight into Surface::Harness; opening a file switches to Surface::Scratch.
    if let Some(file) = file {
        input_tx
            .send(Input::Action(Action::Editor(EditorAction::Open(file))))
            .context("the editor stopped before the file was sent")?;
    } else {
        input_tx
            .send(Input::Action(Action::Editor(EditorAction::OpenHarness)))
            .context("the editor stopped before the harness was opened")?;
    }

    Ok(())
}

/// Writes `text` to stdout, for a flag that prints a file to copy.
fn print(text: &str) -> Result<()> {
    io::stdout()
        .lock()
        .write_all(text.as_bytes())
        .context("failed to write to stdout")
}
