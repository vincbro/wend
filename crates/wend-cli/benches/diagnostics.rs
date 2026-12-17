//! How long a key press waits when a language server has just said what is wrong with a whole
//! project: `just bench-diagnostics`.
//!
//! The thread of the editor takes everything that is waiting as one batch, so the worst a burst
//! can do to a key is to arrive just ahead of it. That is what is timed: a list for each of N
//! files and then a key, through `Editor::apply_batch`, until the frame is written to
//! `/dev/null`. The store already holds a list for every file, as when `cargo check` reports
//! again after a save. N = 0 is the key alone.
//!
//! It runs with nothing open over the text, and with the window of `:lsp` open, which shows
//! counts over all the files.

use std::{
    fs::{File, OpenOptions},
    hint,
    path::Path,
    time::{Duration, Instant},
};

use criterion::{BenchmarkId, Criterion};
use wend_core::{
    FilePath,
    config::Config,
    diagnostics::{Diagnostic, Position, Severity, Unit},
    editor::Editor,
    frame::Area,
    input::{
        Input,
        action::{Action, EditorAction},
        key::{Key, KeyCode},
    },
    output::Output,
    places::Places,
    server::{ServerKey, ServerState},
};
use wend_term::screen::Screen;

/// How many files the burst is about.
const FILES: [usize; 4] = [0, 100, 1000, 4000];

/// How many things are wrong with each file.
const PER_FILE: u32 = 5;

const ROOT: &str = "/project";

/// What a server says of `files` files, one list each.
fn burst(files: usize) -> Vec<Input> {
    let list = |file: usize| Input::Diagnostics {
        path: path(&format!("src/file_{file}.rs")),
        server: "rust-analyzer".into(),
        version: None,
        unit: Unit::Utf8,
        items: (0..PER_FILE).map(diagnostic).collect(),
    };
    (0..files).map(list).collect()
}

fn diagnostic(line: u32) -> Diagnostic {
    Diagnostic {
        start: Position { line, column: 4 },
        end: Position { line, column: 12 },
        severity: Severity::Warning,
        message: "unused variable: `value`".into(),
        source: Some("rustc".into()),
        code: Some("unused_variables".into()),
    }
}

fn path(name: &str) -> FilePath {
    FilePath::new(&Path::new(ROOT).join(name)).expect("a name joined to the root is absolute")
}

/// An editor and the frontend's half of the loop around it.
struct Session {
    editor: Editor,
    screen: Screen,
    sink: File,
    outputs: Vec<Output>,
    /// Whether the next key goes down, so the cursor moves on every one.
    is_down: bool,
}

impl Session {
    /// An editor with a file open, a running server and a list for each of `files` files.
    fn new(files: usize, window: Option<EditorAction>) -> Self {
        let editor = Editor::new(Area::new(120, 40), &Config::default())
            .expect("the wasm engine starts on every platform");
        let mut session = Self {
            editor,
            screen: Screen::new(),
            sink: OpenOptions::new()
                .write(true)
                .open("/dev/null")
                .expect("/dev/null exists on the platforms the benches run on"),
            outputs: Vec::new(),
            is_down: true,
        };
        let key = ServerKey {
            name: "rust-analyzer".into(),
            root: Path::new(ROOT).into(),
        };
        let file = path("notes.txt");
        let mut inputs = vec![
            Input::Start {
                places: Places::new(Path::new(ROOT), None),
                is_trusted: true,
            },
            Input::File {
                name: file.as_path().into(),
                path: file,
                bytes: "a line of text\n".repeat(100).into_bytes().into(),
                line: None,
            },
            Input::Server {
                key,
                state: ServerState::Ready,
            },
        ];
        inputs.extend(burst(files));
        session.apply(&mut inputs);
        if let Some(window) = window {
            session.apply(&mut vec![Input::Action(Action::Editor(window))]);
        }
        session
    }

    /// Applies `inputs` as one batch and writes out the frames that come of it.
    fn apply(&mut self, inputs: &mut Vec<Input>) {
        self.editor.apply_batch(inputs);
        loop {
            self.outputs.extend(self.editor.drain_outputs());
            let Some(output) = self.outputs.pop() else {
                return;
            };
            let Output::Frame(frame) = output else {
                continue;
            };
            let replaced = self
                .screen
                .present(frame, &mut self.sink)
                .expect("writing to /dev/null works");
            if let Some(replaced) = replaced {
                self.editor.apply(Input::Drawn(replaced));
            }
        }
    }

    fn key(&mut self) -> Input {
        let c = if self.is_down { 'j' } else { 'k' };
        self.is_down = !self.is_down;
        Input::Key(Key::new(KeyCode::Char(c)))
    }

    /// The time from a burst about `files` files with a key behind it to the written frame.
    fn time(&mut self, files: usize) -> Duration {
        let mut inputs = burst(files);
        inputs.push(self.key());
        let start = Instant::now();
        self.apply(hint::black_box(&mut inputs));
        start.elapsed()
    }
}

fn key_behind_a_burst(criterion: &mut Criterion) {
    let windows = [
        ("no_window", None),
        ("lsp_window", Some(EditorAction::OpenServers)),
    ];
    for (name, window) in windows {
        let mut group = criterion.benchmark_group(format!("diagnostics/{name}"));
        group.sample_size(10);
        for files in FILES {
            let mut session = Session::new(files, window.clone());
            group.bench_function(BenchmarkId::from_parameter(files), |bencher| {
                bencher.iter_custom(|runs| (0..runs).map(|_| session.time(files)).sum());
            });
        }
        group.finish();
    }
}

fn main() {
    let mut criterion = Criterion::default().configure_from_args();
    key_behind_a_burst(&mut criterion);
    criterion.final_summary();
}
