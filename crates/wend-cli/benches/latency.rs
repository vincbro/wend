//! How fast a key reaches the terminal, and how often a frame can be redrawn.
//!
//! Both run the whole path of the frontend with no terminal attached: `Editor::apply`
//! (parsing included), the frame it sends out, `Screen::present` building the escape
//! sequences, and one write of them to `/dev/null`. Only the terminal itself is missing,
//! so the numbers are what wend adds to a key press.
//!
//! - `input_delay` times one key press from the key to the written frame, per file size.
//! - `fps` redraws the same frame over and over. Its throughput line is frames per second.
//!
//! Each runs twice, `full` drawing every cell of every frame and `diff` drawing only what
//! differs from the frame before, as the frontend does.

use std::{
    fmt::{self, Write as _},
    fs::{File, OpenOptions},
    hint,
    path::Path,
    sync::OnceLock,
    time::{Duration, Instant},
};

use criterion::{BenchmarkGroup, BenchmarkId, Criterion, Throughput, measurement::WallTime};
use wend_core::{
    FilePath,
    config::{Config, LanguageSettings},
    editor::Editor,
    input::{
        GrammarFiles, Input, OverlayFiles,
        key::{Key, KeyCode},
    },
    output::Output,
    syntax::LanguageTag,
};
use wend_term::{
    frame::{Area, Frame},
    screen::Screen,
};

// The Rust grammar of the benches, read from the cache `just grammars` fills
#[path = "../../wend-core/tests/support/grammar.rs"]
mod grammar;

// The frontend's own modules, so the bench times the code that ships
// These files carry unit tests that the bench, with no test harness, never runs
#[allow(
    dead_code,
    unused_imports,
    reason = "test helpers of the file are compiled but not run here"
)]
#[path = "../src/theme.rs"]
mod theme;

/// The path of `name` in the root of the file system.
fn file_path(name: &str) -> FilePath {
    FilePath::new(&Path::new("/").join(name)).expect("a name joined to the root is absolute")
}

/// File sizes in bytes.
const SIZES: [usize; 2] = [100_000, 1_000_000];

/// How a frame is drawn: every cell of it, or only what differs from the frame on screen.
const MODES: [(&str, bool); 2] = [("full", false), ("diff", true)];

/// A common terminal size.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// Lines that look like source code, cycled to fill a file. The same as the session bench.
const LINES: [&str; 9] = [
    "fn wrap(buffer: &Buffer, area: Area) -> Wrap {",
    "    let width = area.width().min(100); // keep lines readable",
    "    for (row, slot) in slots.iter().enumerate() {",
    "        // 漢字とかなが混ざったコメント",
    "        let name = \"café naïve résumé 🦀\";",
    "\tif slot.is_blank() {",
    "    }",
    "",
    "    let message = \"a line long enough to wrap on any terminal, so scrolling and \
     moving through it go through the wrapped row paths of the wrap, which a file of \
     short lines never touches, and it keeps going a little longer to wrap twice\";",
];

/// The same text for the same `len` on every run, cut on a char boundary.
fn text(len: usize) -> String {
    let mut text = String::with_capacity(len + 256);
    for line in LINES.iter().cycle() {
        if text.len() >= len {
            break;
        }
        text.push_str(line);
        text.push('\n');
    }
    let mut end = len.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

/// What a document is, which decides its text, its name and so its grammars.
#[derive(Clone, Copy)]
enum Kind {
    /// Rust code, which the `input_delay` and `fps` groups are of.
    Rust,
    /// Markdown as it is written: headings, paragraphs with emphasis, code and links, lists,
    /// quotes and tables.
    Prose,
    /// The same, with a block of Rust code after every paragraph, which is a layer of its own.
    Fences,
    /// A paragraph of fifty bytes after another, which is the most nodes a size of document has.
    Tiny,
    /// All of it one paragraph, which is one node of the size of the document.
    Giant,
}

impl Kind {
    const ALL: [Self; 5] = [
        Self::Rust,
        Self::Prose,
        Self::Fences,
        Self::Tiny,
        Self::Giant,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Prose => "prose",
            Self::Fences => "fences",
            Self::Tiny => "tiny",
            Self::Giant => "giant",
        }
    }

    fn file(self) -> &'static str {
        match self {
            Self::Rust => "bench.rs",
            _ => "bench.md",
        }
    }

    /// The same text for the same `len` on every run, cut on a char boundary.
    fn text(self, len: usize) -> String {
        let mut text = match self {
            Self::Rust => return text(len),
            Self::Prose => blocks(len, false),
            Self::Fences => blocks(len, true),
            Self::Tiny => repeated(len, |n, out| {
                write!(
                    out,
                    "A short paragraph number {n} with *emphasis* in it.\n\n"
                )
            }),
            Self::Giant => repeated(len, |_, out| {
                out.write_str(
                    "A very long paragraph with *emphasis* and **strong** words and `code`, \
                     a [link](https://example.com) and plain text, that goes on without a break. ",
                )
            }),
        };
        let mut end = len.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text
    }
}

/// Calls `piece` with 0, 1, 2, ... until the text is `len` long.
fn repeated(len: usize, piece: impl Fn(usize, &mut String) -> fmt::Result) -> String {
    let mut text = String::with_capacity(len + 512);
    let mut n = 0;
    while text.len() < len {
        piece(n, &mut text).expect("writing to a String works");
        n += 1;
    }
    text
}

/// Markdown made of blocks of every kind, and after each paragraph a fenced block of Rust code
/// if `fences` says so.
fn blocks(len: usize, fences: bool) -> String {
    repeated(len, |n, out| {
        write!(
            out,
            "# Heading number {n}\n\n\
             A paragraph with *emphasis*, **strong text**, `inline code` and a [link](https://example.com/{n}). \
             It runs long enough to wrap on a terminal, and then a little longer than that, so that \
             the wrapped rows are looked at as well.\n\n\
             - a list item with *emphasis*\n- another one with `code`\n\n\
             > a quote with **strong** words\n> that goes on to a second line\n\n\
             | a | b |\n| - | - |\n| c | *d* |\n\n"
        )?;
        if fences {
            out.write_str("```rust\n")?;
            for line in &LINES[..5] {
                writeln!(out, "{line}")?;
            }
            out.write_str("```\n\n")?;
        }
        Ok(())
    })
}

/// The grammars of the benches, read once from the cache `just grammars` fills.
struct Files {
    rust: GrammarFiles,
    markdown: GrammarFiles,
}

impl Files {
    fn get() -> &'static Self {
        static FILES: OnceLock<Files> = OnceLock::new();
        FILES.get_or_init(|| {
            let read =
                |name: &str| grammar::grammar(name).expect("the grammar of the benches is built");
            let (wasm, highlights) =
                grammar::rust_grammar().expect("the grammar of the benches is built");
            let rust = GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: Box::default(),
                overlays: Box::default(),
            };
            let (wasm, highlights) = read("markdown");
            let (inline_wasm, inline_highlights) = read("markdown_inline");
            let markdown = GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: grammar::injections("markdown")
                    .expect("the grammar of the benches is built")
                    .into(),
                overlays: Box::new([OverlayFiles {
                    tag: LanguageTag::new("markdown_inline"),
                    wasm: inline_wasm.into(),
                    highlights: inline_highlights.into(),
                    on: Box::new([Box::from("inline"), Box::from("pipe_table_cell")]),
                }]),
            };
            Self { rust, markdown }
        })
    }

    /// What the frontend answers for the language `tag`.
    fn of(&self, tag: &str) -> Option<GrammarFiles> {
        match tag {
            "rust" => Some(self.rust.clone()),
            "markdown" => Some(self.markdown.clone()),
            _ => None,
        }
    }
}

/// An editor and the frontend's half of the loop around it.
struct Session {
    editor: Editor,
    /// The frame `redraw` draws into, none while the screen holds it.
    frame: Option<Frame>,
    /// A second frame, for when the screen holds the first.
    spare: Option<Frame>,
    /// What the terminal shows, which is what a diff is made against. In the `full` mode it is
    /// forgotten after every frame.
    screen: Screen,
    diff: bool,
    sink: File,
    /// Outputs the editor sent that are not handled yet.
    outputs: Vec<Output>,
    /// The name and the text of the file that was opened, which `reload` sends again.
    file: &'static str,
    source: String,
    /// Whether the file `reload` sent last ended with a line break more than `source` does, so
    /// the next one is a text the buffer doesn't have, since text it has is not taken in again.
    is_reloaded_with_break: bool,
}

impl Session {
    /// Opens `text` as a document of `kind`, with its grammars loaded and the first frame drawn.
    fn open(kind: Kind, text: &str, diff: bool) -> Self {
        let area = Area::new(COLS, ROWS);
        let mut editor = Editor::new(area, &Config::default())
            .expect("the wasm engine starts on every platform");
        let (frame, spare) = (editor.frame(), editor.frame());
        let mut session = Self {
            editor,
            frame: Some(frame),
            spare: Some(spare),
            screen: Screen::new(),
            diff,
            sink: OpenOptions::new()
                .write(true)
                .open("/dev/null")
                .expect("/dev/null exists on the platforms the benches run on"),
            outputs: Vec::new(),
            file: kind.file(),
            source: text.to_owned(),
            is_reloaded_with_break: false,
        };
        // Built once, so a frame doesn't time reading a theme file
        session.deliver(Input::Theme(Box::new(
            theme::built_in("default").expect("default is built in"),
        )));
        session.deliver(Input::File {
            path: file_path(kind.file()),
            name: Path::new("/").join(kind.file()).into(),
            bytes: text.as_bytes().into(),
            line: None,
        });
        session
    }

    /// Hands `input` to the editor and does what the frontend does with everything it sends
    /// back: draw the frames and return them, load the grammar it asks for.
    fn deliver(&mut self, input: Input) {
        self.editor.apply(input);
        self.outputs.extend(self.editor.drain_outputs());
        while let Some(output) = self.outputs.pop() {
            match output {
                Output::Frame(frame) => self.show(frame),
                Output::Language { tag, .. } => {
                    let grammar = Files::get().of(tag.as_str());
                    self.editor.apply(Input::Language {
                        tag,
                        grammar,
                        settings: LanguageSettings::default(),
                    });
                }
                Output::Grammar { tag } => {
                    let grammar = Files::get().of(tag.as_str());
                    self.editor.apply(Input::Grammar { tag, grammar });
                }
                Output::Save { .. }
                | Output::Close { .. }
                | Output::Document { .. }
                | Output::Read { .. }
                | Output::Search { .. }
                | Output::Preview { .. }
                | Output::ListDir { .. }
                | Output::Shell { .. }
                | Output::ShellStop { .. }
                | Output::Trust { .. }
                | Output::Hover { .. }
                | Output::CodeActions { .. }
                | Output::Completion { .. }
                | Output::ResolveCompletion { .. }
                | Output::Wake(_)
                | Output::Harness(_)
                | Output::Quit => {}
            }
            self.outputs.extend(self.editor.drain_outputs());
        }
    }

    /// Draws `frame` and gives the editor back the frame that was on screen before it.
    fn show(&mut self, frame: Frame) {
        let returned = self.write(frame);
        if let Some(returned) = returned {
            self.editor.apply(Input::Drawn(returned));
        }
    }

    fn press(&mut self, c: char) {
        self.deliver(Input::Key(Key::new(KeyCode::Char(c))));
    }

    /// Leaves insert mode, throws the edits away and goes back to the top, so the next run starts
    /// from the text as it was opened, with its syntax made again, and the grammars are not loaded
    /// again for it, which takes longer than a run.
    fn start_over(&mut self) {
        self.deliver(Input::Key(Key::new(KeyCode::Esc)));
        self.press('u');
        self.press('g');
        self.press('s');
    }

    /// The file arrives again with a line break more or less than it had the time before, as when
    /// it changes on the disk, which gives the buffer a new text with no edit for the trees to
    /// follow. The same text would change nothing.
    fn reload(&mut self) {
        self.is_reloaded_with_break = !self.is_reloaded_with_break;
        let mut bytes = self.source.clone().into_bytes();
        if self.is_reloaded_with_break {
            bytes.push(b'\n');
        }
        self.deliver(Input::File {
            path: file_path(self.file),
            name: Path::new("/").join(self.file).into(),
            bytes: bytes.into(),
            line: None,
        });
    }

    /// Draws the frame again with nothing changed.
    fn redraw(&mut self) {
        let mut frame = self
            .frame
            .take()
            .or_else(|| self.spare.take())
            .expect("one of the two frames is free");
        self.editor.update_frame(&mut frame);
        self.frame = self.write(frame);
    }

    /// Writes `frame` out in one go, as the frontend does, over what the terminal shows when the
    /// draw uses that. Returns the frame that is free to draw into again.
    fn write(&mut self, frame: Frame) -> Option<Frame> {
        if !self.diff {
            drop(self.screen.invalidate());
        }
        let replaced = self
            .screen
            .present(frame, &mut self.sink)
            .expect("writing to /dev/null works");
        if self.diff {
            replaced
        } else {
            self.screen.invalidate()
        }
    }
}

/// How the sessions of a run are made: a new one for each run, or one for all of them that starts
/// over between runs.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sessions {
    Fresh,
    Reused,
}

/// Times `iterations` actions, `run` to a session, so a run crosses lines, wrapped rows and
/// scrolls and the average covers them. `setup` keys are typed first, outside the timer.
fn time_actions(
    kind: Kind,
    source: &str,
    (diff, sessions): (bool, Sessions),
    (iterations, run): (u64, u64),
    setup: &str,
    action: &impl Fn(&mut Session),
) -> Duration {
    let mut elapsed = Duration::ZERO;
    let mut left = iterations;
    let mut reused = None;

    while left > 0 {
        let actions = left.min(run);
        let mut session = match (sessions, reused.take()) {
            (Sessions::Reused, Some(mut session)) => {
                Session::start_over(&mut session);
                session
            }
            _ => Session::open(kind, source, diff),
        };
        setup.chars().for_each(|c| session.press(c));

        let start = Instant::now();
        for _ in 0..actions {
            action(&mut session);
        }
        elapsed += start.elapsed();

        if sessions == Sessions::Reused {
            reused = Some(session);
        } else {
            hint::black_box(session);
        }
        left -= actions;
    }

    hint::black_box(reused);
    elapsed
}

/// Times one benchmark of `keys`, which is the presses per session, the keys typed first and
/// the key pressed.
fn bench_keys(
    group: &mut BenchmarkGroup<'_, WallTime>,
    id: BenchmarkId,
    source: &String,
    diff: bool,
    (run, setup, key): (u64, &str, char),
) {
    group.bench_with_input(id, source, |bencher, source| {
        bencher.iter_custom(|iterations| {
            let press = |session: &mut Session| session.press(key);
            time_actions(
                Kind::Rust,
                source,
                (diff, Sessions::Fresh),
                (iterations, run),
                setup,
                &press,
            )
        });
    });
}

/// One key pressed over and over, after `setup` keys. `run` presses share a session.
fn input_delay(criterion: &mut Criterion) {
    // (name, keys typed first, key timed, presses per session)
    let phases = [
        ("type", "i", 'x', 25),
        ("down", "", 'j', 100),
        ("page_down", "", 'J', 20),
    ];

    for (name, setup, key, run) in phases {
        let mut group = criterion.benchmark_group(format!("input_delay/{name}"));
        for size in SIZES {
            let source = text(size);
            for (mode, diff) in MODES {
                let id = BenchmarkId::new(mode, size);
                bench_keys(&mut group, id, &source, diff, (run, setup, key));
            }
        }
        group.finish();
    }
}

/// Redraws a frame as fast as it can go. One iteration is one frame, so the throughput
/// criterion prints is frames per second. Nothing changes between frames, so the wrap and
/// the parse are not redone: this is the ceiling the other numbers are measured against.
fn fps(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("fps");
    group.throughput(Throughput::Elements(1));

    for size in SIZES {
        for (mode, diff) in MODES {
            let mut session = Session::open(Kind::Rust, &text(size), diff);
            group.bench_function(BenchmarkId::new(mode, size), |bencher| {
                bencher.iter(|| session.redraw());
            });
        }
    }

    group.finish();
}

/// What a group of the syntax benches measures, and the keys that get a session there first.
struct Phase {
    name: &'static str,
    /// Keys typed before the timer starts.
    setup: &'static str,
    /// Actions per session.
    run: u64,
    action: fn(&mut Session),
}

/// The paths of the syntax that change with what the text is: edits that touch one node, or
/// every node after it, a page of highlights across the layers, and the whole text arriving at
/// once, which is a parse of every node.
const PHASES: [Phase; 4] = [
    // Typing at the start moves every tree of the layers after it along
    Phase {
        name: "type_start",
        setup: "i",
        run: 25,
        action: |session| session.press('x'),
    },
    // Typing at the end moves none, and is the cheapest an edit gets
    Phase {
        name: "type_end",
        setup: "gei",
        run: 25,
        action: |session| session.press('x'),
    },
    Phase {
        name: "page_down",
        setup: "",
        run: 20,
        action: |session| session.press('J'),
    },
    // The file changing under the editor: the text is new, with no edit to follow, so every tree
    // is thrown away and made again
    Phase {
        name: "reload",
        setup: "",
        run: 3,
        action: Session::reload,
    },
];

/// Runs a group of the syntax benches short, as a document of 1 MB makes each iteration slow.
fn syntax_group<'a>(criterion: &'a mut Criterion, name: &str) -> BenchmarkGroup<'a, WallTime> {
    let mut group = criterion.benchmark_group(format!("syntax/{name}"));
    group.sample_size(10);
    group.warm_up_time(Duration::from_secs(1));
    group.measurement_time(Duration::from_secs(3));
    group
}

/// What a key press costs in each kind of document, which is what the layers of Markdown add to
/// Rust's one tree: a tree for each paragraph, a scan for the fenced blocks, and a merge of what
/// each says.
fn syntax(criterion: &mut Criterion) {
    for phase in &PHASES {
        let mut group = syntax_group(criterion, phase.name);
        for kind in Kind::ALL {
            for size in SIZES {
                bench_phase(&mut group, phase, kind, size);
            }
        }
        group.finish();
    }
}

/// Times one phase in one kind of document of `size` bytes.
fn bench_phase(group: &mut BenchmarkGroup<'_, WallTime>, phase: &Phase, kind: Kind, size: usize) {
    let source = kind.text(size);
    let id = BenchmarkId::new(kind.name(), size);
    group.bench_with_input(id, &source, |bencher, source| {
        bencher.iter_custom(|iterations| {
            let sessions = (true, Sessions::Reused);
            let counts = (iterations, phase.run);
            time_actions(kind, source, sessions, counts, phase.setup, &phase.action)
        });
    });
}

/// A frame redrawn with nothing changed, in each kind of document: the highlights of the layers
/// of what is on the screen, which the frame asks for again each time.
fn syntax_redraw(criterion: &mut Criterion) {
    let mut group = syntax_group(criterion, "redraw");
    group.throughput(Throughput::Elements(1));
    for kind in Kind::ALL {
        for size in SIZES {
            let mut session = Session::open(kind, &kind.text(size), true);
            group.bench_function(BenchmarkId::new(kind.name(), size), |bencher| {
                bencher.iter(|| session.redraw());
            });
        }
    }
    group.finish();
}

criterion::criterion_group!(benches, input_delay, fps, syntax, syntax_redraw);
criterion::criterion_main!(benches);
