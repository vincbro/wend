//! The `wend` binary: the terminal frontend for `wend-core`.

use std::{
    env, fs,
    io::{self, Write},
    panic,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use anyhow::{Context, Result, anyhow};
use crossterm::{event, terminal};
use wend_core::{
    editor::Editor,
    frame::{Area, Frame},
    input::{
        Failure, Input,
        action::{Action, EditorAction},
    },
    places::Places,
};

use crate::{
    files::Files,
    lsp::Lsp,
    router::{Routed, Router},
    screen::TerminalGuard,
    trust::Trust,
};

mod args;
mod config;
mod draw;
mod files;
mod grammar;
mod input;
mod language;
mod lsp;
mod process;
mod real_path;
mod resolve;
mod router;
mod screen;
mod search;
mod shell;
mod theme;
mod trust;

fn main() -> Result<()> {
    let command = args::parse_args()?;
    if let args::Command::Edit(file) = command {
        edit(file)
    } else {
        subcommand(&command)
    }
}

/// Does what a subcommand asks, which prints something and ends.
fn subcommand(command: &args::Command) -> Result<()> {
    match command {
        // Started by `main`, which has the terminal to take over
        args::Command::Edit(_) => Ok(()),
        args::Command::Print(text) => print(&format!("{text}\n")),
        args::Command::DefaultConfig => print(config::DEFAULT),
        args::Command::CheckConfig => print(&format!("{}\n", config::check()?)),
        args::Command::Theme(name) => print(config::theme::built_in(name)?),
        args::Command::ListThemes => print(&format!("{}\n", config::theme::names().join("\n"))),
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
fn edit(file: Option<String>) -> Result<()> {
    // Before the terminal is taken over, so a mistake in the file is shown where it can be read
    let config::Loaded {
        config,
        languages,
        problem: config_problem,
    } = config::load();
    let (theme, theme_problem) = config::theme::load_or_default(&config.theme);
    let problems: Vec<_> = config_problem.into_iter().chain(theme_problem).collect();

    // Restore before the default hook prints, or the message is lost on the
    // alternate screen and the shell is left in raw mode
    let default_hook = panic::take_hook();
    panic::set_hook(Box::new(move |panic_info| {
        screen::restore_terminal();
        default_hook(panic_info);
    }));

    let (output_tx, output_rx) = mpsc::channel();
    let (input_tx, input_rx) = mpsc::channel();
    let root = env::current_dir().context("failed to read the current folder")?;
    let trust = Trust::load(config::trust_file());
    let is_trusted = trust.covers(&root);
    // Everything that isn't drawing is on a thread of its own, behind the router
    let mut router = Router::new(
        Files::new(input_tx.clone()),
        search::Search::new(&config.search, input_tx.clone()),
        shell::Shell::new(input_tx.clone()),
        Lsp::new(languages.clone(), trust, input_tx.clone()),
        languages,
        input_tx.clone(),
    );

    let _guard = TerminalGuard::enter().context("failed to set up the terminal")?;

    let window = terminal::window_size().context("failed to read the terminal size")?;
    let area = Area::new(window.columns, window.rows);
    let mut editor = Editor::new(area, &config).context("failed to start the editor")?;

    send_start(&input_tx, area, &root, is_trusted, &problems, file)?;

    let editor_thread = thread::spawn(move || -> Result<()> {
        // The inputs waiting, kept between batches so it only grows when a burst is bigger
        // than any before
        let mut batch = Vec::new();
        // Blocks for the first input, and takes whatever else has come in while the last
        // batch was applied, so a burst costs one frame
        while let Ok(first) = input_rx.recv() {
            batch.push(first);
            batch.extend(input_rx.try_iter());
            // A failed input is the editor's to say in its status bar, it never ends it
            editor.apply_batch(&mut batch);
            for output in editor.drain_outputs() {
                output_tx.send(output).context("the screen stopped")?;
            }
        }

        Ok(())
    });

    let terminal_tx = input_tx.clone();
    thread::spawn(move || {
        while let Ok(event) = event::read() {
            let Some(input) = input::to_input(&event) else {
                continue;
            };
            // The editor is gone, nobody is left to read input
            if terminal_tx.send(input).is_err() {
                break;
            }
        }
    });

    // One frame's bytes, kept between frames so it only grows when a frame is bigger than
    // any before
    let mut buf = Vec::new();

    // The frame the terminal shows, so the next one only draws what differs from it
    let mut on_screen: Option<Frame> = None;

    for output in output_rx {
        let frame = match router.route(output)? {
            Routed::Frame(frame) => frame,
            Routed::Quit => break,
            Routed::Handed => continue,
        };
        buf.clear();
        draw::render_frame(&frame, on_screen.as_ref(), &theme, &mut buf)
            .context("failed to draw the screen")?;
        let mut out = io::stdout().lock();
        out.write_all(&buf)
            .and_then(|()| out.flush())
            .context("failed to draw the screen")?;

        // The editor gets the frame before this one back, which is no longer on screen
        if let Some(replaced) = on_screen.replace(frame) {
            input_tx
                .send(Input::Drawn(replaced))
                .context("the editor stopped")?;
        }
    }

    // The loop above also ends when the editor thread fails and drops its sender, and then
    // its error is the reason. After a quit the thread is still waiting for input.
    if editor_thread.is_finished() {
        editor_thread
            .join()
            .map_err(|_| anyhow!("the editor thread panicked"))??;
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
    file: Option<String>,
) -> Result<()> {
    // First, since every path that comes after is read against where the editor is
    // Resolved as the files are, or a home behind a link would hold none of them
    let home = env::var_os("HOME")
        .map(PathBuf::from)
        .map(|home| fs::canonicalize(&home).unwrap_or(home));
    input_tx
        .send(Input::Places(Places::new(root, home.as_deref())))
        .context("the editor stopped before it was told where it is")?;
    // The editor draws when an input reaches it, so this makes the first frame, which a start
    // with no file would otherwise wait for a key to get
    input_tx
        .send(Input::Resize(area))
        .context("the editor stopped before it was sized")?;
    if !is_trusted {
        input_tx
            .send(Input::AskTrust)
            .context("the editor stopped before it asked about trust")?;
    }
    // Said in the status bar with the first frame, since the editor starts on the defaults
    if !problems.is_empty() {
        input_tx
            .send(Input::Failed(Failure::Config {
                reason: problems.join("; ").into(),
            }))
            .context("the editor stopped before the config problem was sent")?;
    }
    // No file is a start with an unnamed buffer. A file that can't be read is said in the status
    // bar, as any other failure is, and doesn't end the editor.
    if let Some(file) = file {
        input_tx
            .send(Input::Action(Action::Editor(EditorAction::Open(
                PathBuf::from(file).into_boxed_path(),
            ))))
            .context("the editor stopped before the file was sent")?;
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
