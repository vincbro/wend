//! Drives an editor the way a frontend does, with random inputs, and checks its invariants
//! after each one (S-INVARIANTS).

use std::{cell::RefCell, collections::HashMap, num::NonZeroUsize, path::Path, time::Duration};

use crop::Rope;
use proptest::{collection, prelude::*};

use super::{
    Editor, FRAME_COUNT,
    workspace::testing::{into_loader, texts},
};
use crate::{
    FilePath,
    config::{Config, LanguageSettings},
    diagnostics::{Diagnostic, Position, Ranges, Severity, Unit},
    frame::{Area, Frame},
    input::{
        Failure, GrammarFiles, HoverAnswer, Input, Message, ShellEvent,
        action::{Action, EditorAction, ScratchAction, SearchKind},
        key::{Key, KeyCode},
    },
    output::Output,
    places::Places,
    server::{ServerKey, ServerState},
    syntax::{LanguageTag, Loader},
    text::fuzz as text_fuzz,
    text_box,
};

/// The tags a grammar is answered for: languages that exist, and one that doesn't.
const GRAMMAR_TAGS: [&str; 3] = ["rust", "markdown", "klingon"];

/// One thing a frontend can do to the editor, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Saved {
        path: usize,
        from: Option<usize>,
        text: String,
    },
    Renamed {
        from: usize,
        to: usize,
    },
    Server {
        root: usize,
        state: usize,
    },
    ServerLog {
        root: usize,
        text: String,
    },
    Diagnostics {
        path: usize,
        version: Option<u64>,
        found: Vec<(u32, u32, u32, u32)>,
    },
    Key(Key),
    Action(Action),
    /// Answers a hover request, one that was made or not.
    Hover {
        id: u64,
        answer: usize,
    },
    Resize(Area),
    File {
        path: usize,
        bytes: Vec<u8>,
    },
    Missing {
        path: usize,
    },
    /// Hands back the frame the frontend holds at this position, if it holds one.
    Drawn(usize),
    /// Sends bytes that aren't a grammar. Loading the real one takes about 450 ms, so the
    /// tests of the buffer and of `load_language` cover that.
    BadLanguage {
        max_width: Option<u16>,
        tab_width: Option<usize>,
    },
    /// Says how long the editor has run, in seconds.
    Tick(u64),
    /// Starts the editor, again or not. In a folder that isn't trusted the keys then go to the
    /// list.
    Start {
        is_trusted: bool,
    },
    /// The answer to a request for the grammar of text inside a file, which the frontend gives
    /// for a language that was asked for or not: none, or bytes that aren't a grammar.
    Grammar {
        tag: usize,
        bytes: Option<Vec<u8>>,
    },
    /// Reports that the frontend failed at something it was asked, whether it was asked or not.
    Failed {
        kind: usize,
        path: usize,
        reason: String,
    },
    /// The lines a search found, for the newest search or an old one.
    SearchResults {
        id: u64,
        text: String,
    },
    /// What a command printed, or how it ended, for the newest command or an old one.
    ShellOutput {
        id: u64,
        text: String,
    },
    ShellExit {
        id: u64,
        status: Option<i32>,
    },
    Config {
        tab_width: usize,
        margin: usize,
        min_digits: usize,
        padding: u16,
    },
}

/// Paths to cycle through, so a file is opened again, and a language is asked for twice.
const PATHS: [&str; 4] = ["a.rs", "b.txt", "c.rs", "d.md"];

fn call() -> impl Strategy<Value = Call> {
    // The characters the default keys bind, and a few they don't
    let chars = "abcdefghijklmnopqrstuvwxyz GHJKL漢é🦀";
    let code = prop_oneof![
        8 => prop::sample::select(chars.chars().collect::<Vec<_>>()).prop_map(KeyCode::Char),
        1 => Just(KeyCode::Enter),
        2 => Just(KeyCode::Esc),
        1 => Just(KeyCode::Backspace),
        1 => Just(KeyCode::Tab),
    ];
    let key = (code, any::<bool>(), any::<bool>()).prop_map(|(code, alt, control)| {
        let mut key = Key::new(code);
        key.modifiers.alt = alt;
        key.modifiers.control = control;
        key
    });
    let action = prop_oneof![
        4 => text_box::fuzz::text_box_action().prop_map(Action::TextBox),
        1 => Just(Action::Editor(EditorAction::OpenTestOverlay)),
        1 => Just(Action::Editor(EditorAction::OpenCommandLine)),
        1 => Just(Action::Editor(EditorAction::OpenSearch(SearchKind::Files))),
        1 => Just(Action::Editor(EditorAction::Shell("ls".into()))),
        1 => Just(Action::Scratch(ScratchAction::Save(None))),
    ];
    let area = text_fuzz::area();
    let bytes = prop_oneof![
        4 => text_fuzz::text().prop_map(String::into_bytes),
        1 => collection::vec(any::<u8>(), 0..16),
    ];
    let wide_area = (260..=320u16, 1..=4u16).prop_map(|(cols, rows)| Area::new(cols, rows));
    let resize_area = prop_oneof![4 => area, 1 => wide_area];
    let extreme_tab =
        prop_oneof![3 => 1..=8usize, 1 => prop::sample::select(vec![255, 256, 300, usize::MAX])];
    let extreme_margin = prop_oneof![3 => 0..=5usize, 1 => Just(usize::MAX)];
    let extreme_digits =
        prop_oneof![3 => 0..=6usize, 1 => prop::sample::select(vec![70_000, usize::MAX])];
    let extreme_padding = prop_oneof![3 => 0..=3u16, 1 => Just(u16::MAX)];
    let max_width = prop::option::of(prop_oneof![1..=120u16, Just(0), Just(u16::MAX)]);
    prop_oneof![
        12 => key.prop_map(Call::Key),
        4 => action.prop_map(Call::Action),
        2 => resize_area.prop_map(Call::Resize),
        2 => (0..PATHS.len(), bytes).prop_map(|(path, bytes)| Call::File { path, bytes }),
        1 => (0..PATHS.len()).prop_map(|path| Call::Missing { path }),
        1 => (0..PATHS.len(), prop::option::of(0..PATHS.len()), text_fuzz::text())
            .prop_map(|(path, from, text)| Call::Saved { path, from, text }),
        1 => (0..PATHS.len(), 0..PATHS.len())
            .prop_map(|(from, to)| Call::Renamed { from, to }),
        2 => (
            0..PATHS.len(),
            prop::option::of(0..4u64),
            collection::vec((0..4u32, 0..8u32, 0..4u32, 0..8u32), 0..3),
        )
            .prop_map(|(path, version, found)| Call::Diagnostics { path, version, found }),
        1 => (0..2usize, 0..5usize).prop_map(|(root, state)| Call::Server { root, state }),
        1 => (0..2usize, text_fuzz::text())
            .prop_map(|(root, text)| Call::ServerLog { root, text }),
        1 => Just(Call::Action(Action::Editor(EditorAction::OpenServers))),
        1 => Just(Call::Action(Action::Editor(EditorAction::OpenFileDiagnostics))),
        1 => Just(Call::Action(Action::Editor(EditorAction::OpenLineDiagnostics))),
        2 => Just(Call::Action(Action::Editor(EditorAction::ShowHover))),
        1 => Just(Call::Action(Action::Editor(EditorAction::OpenHover))),
        2 => (0..4u64, 0..4usize).prop_map(|(id, answer)| Call::Hover { id, answer }),
        1 => Just(Call::Action(Action::Scratch(ScratchAction::NextDiagnostic))),
        1 => Just(Call::Action(Action::Scratch(ScratchAction::PreviousDiagnostic))),
        4 => (0..FRAME_COUNT).prop_map(Call::Drawn),
        1 => (max_width, prop::option::of(extreme_tab.clone()))
            .prop_map(|(max_width, tab_width)| Call::BadLanguage { max_width, tab_width }),
        2 => (0..60u64).prop_map(Call::Tick),
        1 => (
            0..GRAMMAR_TAGS.len(),
            prop::option::of(collection::vec(any::<u8>(), 0..16))
        )
            .prop_map(|(tag, bytes)| Call::Grammar { tag, bytes }),
        1 => any::<bool>().prop_map(|is_trusted| Call::Start { is_trusted }),
        2 => (0..5usize, 0..PATHS.len(), text_fuzz::text())
            .prop_map(|(kind, path, reason)| Call::Failed { kind, path, reason }),
        2 => (1..=4u64, text_fuzz::text())
            .prop_map(|(id, text)| Call::SearchResults { id, text }),
        2 => (1..=4u64, text_fuzz::text())
            .prop_map(|(id, text)| Call::ShellOutput { id, text }),
        1 => (1..=4u64, prop::option::of(0..3i32))
            .prop_map(|(id, status)| Call::ShellExit { id, status }),
        1 => (extreme_tab, extreme_margin, extreme_digits, extreme_padding).prop_map(
            |(tab_width, margin, min_digits, padding)| Call::Config { tab_width, margin, min_digits, padding }
        ),
    ]
}

fn bad_language(max_width: Option<u16>, tab_width: Option<usize>) -> Input {
    Input::Language {
        tag: LanguageTag::new("rust"),
        grammar: Some(GrammarFiles {
            wasm: Box::from(&b"not a grammar"[..]),
            highlights: Box::default(),
            injections: Box::default(),
            overlays: Box::default(),
        }),
        settings: LanguageSettings {
            max_width,
            tab_width: tab_width.and_then(NonZeroUsize::new),
        },
    }
}

fn fuzz_path(index: usize) -> FilePath {
    FilePath::new(&Path::new("/").join(PATHS[index])).unwrap()
}

/// A list of warnings from a server for the file at `path`, each from a line and a column to
/// another.
fn diagnostics(path: usize, version: Option<u64>, found: &[(u32, u32, u32, u32)]) -> Input {
    let items = found
        .iter()
        .map(|&(line, column, end_line, end_column)| Diagnostic {
            start: Position { line, column },
            end: Position {
                line: end_line,
                column: end_column,
            },
            severity: Severity::Warning,
            message: "m".into(),
            source: None,
            code: None,
        })
        .collect();
    Input::Diagnostics {
        path: fuzz_path(path),
        server: "ra".into(),
        version,
        unit: Unit::Utf16,
        items,
    }
}

fn hover(id: u64, answer: usize) -> Input {
    let answer = match answer {
        0 => HoverAnswer::Docs {
            text: "docs\n```rust\nfn it()\n```".into(),
            is_markdown: true,
        },
        3 => HoverAnswer::Docs {
            text: "docs\nof it".into(),
            is_markdown: false,
        },
        1 => HoverAnswer::Nothing,
        _ => HoverAnswer::Unavailable("not now".into()),
    };
    Input::Hover { id, answer }
}

/// The line `text` in the log of the server rooted at one of two folders.
fn server_log(root: usize, text: &str) -> Input {
    Input::ServerLog {
        key: ServerKey {
            name: "ra".into(),
            root: Path::new(["/", "/p"][root]).into(),
        },
        text: text.into(),
    }
}

/// The state number `state` of the server rooted at one of two folders.
fn server(root: usize, state: usize) -> Input {
    let states = [
        ServerState::Starting,
        ServerState::Ready,
        ServerState::Busy {
            task: "indexing".into(),
            percent: Some(50),
        },
        ServerState::Untrusted,
        ServerState::Failed {
            reason: "gone".into(),
        },
    ];
    Input::Server {
        key: ServerKey {
            name: "ra".into(),
            root: Path::new(["/", "/p"][root]).into(),
        },
        state: states[state].clone(),
    }
}

/// What the frontend was last told of a document, which is all a language server would know.
struct Told {
    version: u64,
    rope: Rope,
}

/// The editor, and the frames the frontend is drawing.
struct Frontend {
    editor: Editor,
    area: Area,
    held: Vec<Frame>,
    /// The documents the editor said it holds, by path.
    told: HashMap<FilePath, Told>,
}

impl Frontend {
    /// Does what `calls` say as one batch, or one input when there is one.
    fn run_all(&mut self, calls: Vec<Call>) {
        let single = calls.len() == 1;
        let mut inputs: Vec<Input> = calls
            .into_iter()
            .filter_map(|call| self.input(call))
            .collect();
        let failed = single && matches!(inputs.first(), Some(Input::Message(_)));
        match <[Input; 1]>::try_from(inputs) {
            Ok([input]) => self.editor.apply(input),
            Err(mut many) => {
                self.editor.apply_batch(&mut many);
                inputs = many;
                assert!(inputs.is_empty(), "a batch is taken whole");
            }
        }
        // Only one input is certain to leave its message on top, a batch may push it out
        assert!(
            !failed || self.editor.message().is_some(),
            "a failure the frontend reports is told"
        );
        self.collect_outputs();
        self.check_told();
        self.check_placed();
    }

    /// The input a call stands for, none when there is nothing to hand over.
    fn input(&mut self, call: Call) -> Option<Input> {
        Some(match call {
            Call::Key(key) => Input::Key(key),
            Call::Action(action) => Input::Action(action),
            Call::Hover { id, answer } => hover(id, answer),
            Call::Resize(area) => {
                self.area = area;
                Input::Resize(area)
            }
            Call::File { path, bytes } => Input::File {
                path: fuzz_path(path),
                name: fuzz_path(path).as_path().into(),
                bytes: bytes.into(),
                line: None,
            },
            Call::Missing { path } => Input::Missing {
                path: fuzz_path(path),
                name: fuzz_path(path).as_path().into(),
                line: None,
            },
            Call::Saved { path, from, text } => Input::Saved {
                path: fuzz_path(path),
                name: fuzz_path(path).as_path().into(),
                from: from.map(fuzz_path),
                rope: Rope::from(text),
            },
            Call::Renamed { from, to } => Input::Renamed {
                from: fuzz_path(from),
                to: fuzz_path(to),
            },
            Call::Diagnostics {
                path,
                version,
                found,
            } => diagnostics(path, version, &found),
            Call::Server { root, state } => server(root, state),
            Call::ServerLog { root, text } => server_log(root, &text),
            Call::Drawn(index) => {
                if self.held.is_empty() {
                    return None;
                }
                Input::Drawn(self.held.swap_remove(index % self.held.len()))
            }
            Call::Grammar { tag, bytes } => Input::Grammar {
                tag: LanguageTag::new(GRAMMAR_TAGS[tag]),
                grammar: bytes.map(|bytes| GrammarFiles {
                    wasm: bytes.into(),
                    highlights: Box::default(),
                    injections: Box::default(),
                    overlays: Box::default(),
                }),
            },
            Call::Start { is_trusted } => Input::Start {
                places: Places::new(Path::new("/p"), None),
                is_trusted,
            },
            Call::Tick(seconds) => Input::Tick(Duration::from_secs(seconds)),
            Call::BadLanguage {
                max_width,
                tab_width,
            } => bad_language(max_width, tab_width),
            Call::Failed { kind, path, reason } => {
                let path: Box<Path> = Path::new(PATHS[path]).into();
                let reason = reason.into();
                Input::Message(Message::Failed(match kind {
                    0 => Failure::Read { path, reason },
                    1 => Failure::Write { path, reason },
                    2 => Failure::Search { id: 1, reason },
                    3 => Failure::Shell { id: 1, reason },
                    _ => Failure::Language {
                        tag: LanguageTag::new(PATHS[0]),
                        reason,
                    },
                }))
            }
            Call::SearchResults { id, text } => Input::SearchResults {
                id,
                text: text.into(),
            },
            Call::ShellOutput { id, text } => Input::Shell {
                id,
                event: ShellEvent::Output(text.into()),
            },
            Call::ShellExit { id, status } => Input::Shell {
                id,
                event: ShellEvent::Exit(status),
            },
            Call::Config {
                tab_width,
                margin,
                min_digits,
                padding,
            } => {
                let mut config = Config::default();
                config.text.tab_width = NonZeroUsize::new(tab_width)?;
                config.scroll.margin = margin;
                config.line_numbers.min_digits = min_digits;
                config.line_numbers.padding = padding;
                Input::Config(Box::new(config))
            }
        })
    }

    /// Takes what the editor sent out, the way the frontend would: the frames it draws, and
    /// the documents a server would be told of.
    fn collect_outputs(&mut self) {
        for output in self.editor.drain_outputs().collect::<Vec<_>>() {
            match output {
                Output::Frame(frame) => {
                    assert_eq!(
                        frame.area(),
                        self.area,
                        "a frame sent out is as big as the terminal"
                    );
                    self.held.push(frame);
                }
                Output::Document {
                    path,
                    version,
                    rope,
                    ..
                } => self.take_document(path, version, rope),
                Output::Close { path } => {
                    assert!(
                        self.told.remove(&path).is_some(),
                        "only what was told is closed"
                    );
                }
                _ => {}
            }
        }
        assert!(
            self.held.len() <= FRAME_COUNT,
            "only the frames the pool made are ever out"
        );
    }
}

impl Frontend {
    /// Checks what a document says of itself against what was said before, and keeps it.
    fn take_document(&mut self, path: FilePath, version: u64, rope: Rope) {
        if let Some(before) = self.told.get(&path) {
            assert!(
                version >= before.version,
                "the version never goes down, {} then {version}",
                before.version
            );
            assert!(
                version > before.version || rope == before.rope,
                "a change of the text raises the version"
            );
        }
        self.told.insert(path, Told { version, rope });
    }

    /// Checks that the frontend knows every document as it is now, since the editor tells it
    /// before a call returns, so a server is never behind what is shown.
    fn check_told(&self) {
        for (path, rope) in texts(&self.editor.workspace, &self.editor.scratch) {
            let told = self.told.get(path).map(|told| &told.rope);
            assert!(
                told == Some(rope),
                "{} was told as it is now, got {:?}, holds {:?}",
                path.as_path().display(),
                told.map(ToString::to_string),
                rope.to_string()
            );
        }
    }
}

impl Frontend {
    /// Checks that what is said of an open document is placed in its text, or lost.
    fn check_placed(&self) {
        for (path, rope) in texts(&self.editor.workspace, &self.editor.scratch) {
            for report in self.editor.diagnostics.reports(path) {
                check_ranges(report.ranges(), path, rope);
            }
        }
    }
}

/// Checks the ranges of a report of the open document of `path`, which holds `rope`.
fn check_ranges(ranges: &Ranges, path: &FilePath, rope: &Rope) {
    let inside = |byte| byte <= rope.byte_len() && rope.is_char_boundary(byte);
    match ranges {
        Ranges::Sent { .. } => panic!("{path:?} is open, so it is placed"),
        Ranges::Placed(ranges) => assert!(
            ranges
                .iter()
                .all(|range| inside(range.start) && inside(range.end)),
            "{ranges:?} are in the {} bytes of {path:?}",
            rope.byte_len()
        ),
        Ranges::Lost => {}
    }
}

thread_local! {
    /// The loader of the editor the last case ran, for the next one. Starting a loader starts
    /// a wasm engine, which takes about 80 ms, and no case here loads a grammar for the next
    /// one to find.
    static LOADER: RefCell<Option<Loader>> = const { RefCell::new(None) };
}

/// Draws and lays out whole terminals, about 3 ms a case, so this test runs a quarter of the
/// cases the others do.
fn config() -> ProptestConfig {
    let default = ProptestConfig::default();
    ProptestConfig {
        cases: default.cases / 4 + 1,
        ..default
    }
}

proptest! {
    #![proptest_config(config())]

    #[test]
    fn no_sequence_of_inputs_breaks_the_invariants(
        area in text_fuzz::area(),
        batches in collection::vec(collection::vec(call(), 1..5), 0..16),
    ) {
        let loader = LOADER.take().unwrap_or_else(|| Loader::new().unwrap());
        let mut frontend = Frontend {
            editor: Editor::with_loader(area, &Config::default(), loader).unwrap(),
            area,
            held: vec![],
            told: HashMap::new(),
        };
        for batch in batches {
            frontend.run_all(batch);
            frontend.editor.check_invariants();
        }
        LOADER.set(Some(into_loader(frontend.editor.workspace)));
    }
}
