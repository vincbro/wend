//! A headless editing session, timed over files of growing size.
//!
//! It drives `Editor` the way a terminal client does: a key and then a frame.
//! Each phase is its own group with one entry per file size, and reports the time of a
//! single action, the frame after it included.

use std::{
    hint,
    path::Path,
    time::{Duration, Instant},
};

use criterion::{BatchSize, BenchmarkId, Criterion, Throughput};
use wend_core::{
    FilePath,
    config::Config,
    editor::Editor,
    input::{
        Input,
        action::{Action, TextBoxAction},
    },
    output::Output,
};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Frame, Rect},
    theme::{Tag, Theme},
};
use wend_text::{
    TextAction,
    buffer::Buffer,
    text::{Direction, Motion, Paint, PaintSource, Text, TextSettings},
};

/// The path of `name` in the root of the file system.
fn file_path(name: &str) -> FilePath {
    FilePath::new(&Path::new("/").join(name)).expect("a name joined to the root is absolute")
}

/// File sizes in bytes.
const SIZES: [usize; 3] = [100_000, 1_000_000, 10_000_000];

/// A common terminal size. The editor caps its view at 100 columns.
const COLS: u16 = 120;
const ROWS: u16 = 40;

/// What the delete phase types first, and then deletes again.
const TYPED: &str = "let typed = \"some text\";";

/// Lines that look like source code, cycled to fill a file.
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

/// Opens the editor and returns its initial frame as well.
///
/// Returning the frame avoids allocating a second frame in `phase()`.
fn opened(text: &str) -> (Editor, Frame) {
    let mut editor = Editor::new(Area::new(COLS, ROWS), &Config::default())
        .expect("the wasm engine starts on every supported platform");
    // The file reaches the editor the way the frontend sends it, and the editor draws it
    let file = Input::File {
        path: file_path("bench.txt"),
        name: Path::new("/").join("bench.txt").into(),
        bytes: text.as_bytes().into(),
        line: None,
    };
    editor.apply(file);
    let frame = editor
        .drain_outputs()
        .find_map(|output| match output {
            Output::Frame(frame) => Some(frame),
            _ => None,
        })
        .expect("a new file is drawn into a spare frame");

    (editor, frame)
}

/// Does a view action without drawing, the draw is timed on its own.
fn act(editor: &mut Editor, action: TextBoxAction) {
    editor.perform(&Action::TextBox(action));
}

/// Updates the existing frame, reusing it between draws.
fn draw(editor: &mut Editor, frame: &mut Frame) {
    editor.update_frame(frame);
    hint::black_box(());
}

fn press(editor: &mut Editor, frame: &mut Frame, motion: Motion, times: usize) {
    for _ in 0..times {
        act(editor, TextBoxAction::Text(TextAction::Motion(motion)));
        draw(editor, frame);
    }
}

fn type_text(editor: &mut Editor, frame: &mut Frame) {
    for c in TYPED.chars() {
        act(editor, TextBoxAction::Text(TextAction::Insert(c)));
        draw(editor, frame);
    }
}

/// Times `iterations` actions, opening a fresh editor every `run` actions.
///
/// One action from a fresh editor would time the same press over and over. A run also
/// crosses lines, wrapped rows and scrolls, and the average covers all of them. Setup and
/// destruction are outside the timer.
fn time_actions(
    source: &str,
    iterations: u64,
    run: u64,
    setup: fn(&mut Editor, &mut Frame),
    action: &impl Fn(&mut Editor, &mut Frame),
) -> Duration {
    let mut elapsed = Duration::ZERO;
    let mut left = iterations;

    while left > 0 {
        let actions = left.min(run);
        let (mut editor, mut frame) = opened(source);
        setup(&mut editor, &mut frame);

        let start = Instant::now();
        for _ in 0..actions {
            action(&mut editor, &mut frame);
        }
        elapsed += start.elapsed();

        hint::black_box((editor, frame));
        left -= actions;
    }

    elapsed
}

fn phase(
    criterion: &mut Criterion,
    name: &str,
    run: u64,
    setup: fn(&mut Editor, &mut Frame),
    action: impl Fn(&mut Editor, &mut Frame),
) {
    let mut group = criterion.benchmark_group(name);

    for size in SIZES {
        let source = text(size);

        group.bench_with_input(
            BenchmarkId::from_parameter(size),
            &source,
            |bencher, source| {
                bencher.iter_custom(|iterations| {
                    time_actions(source, iterations, run, setup, &action)
                });
            },
        );
    }

    group.finish();
}

/// Builds the buffer and draws the first frame. File reading is excluded.
fn open(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("open");

    for size in SIZES {
        let source = text(size);

        group.throughput(Throughput::Bytes(source.len() as u64));

        group.bench_with_input(
            BenchmarkId::from_parameter(size),
            &source,
            |bencher, source| {
                bencher.iter_with_large_drop(|| opened(source));
            },
        );
    }

    group.finish();
}

/// Redraws without moving, the part of every motion phase that isn't the motion.
fn draw_only(criterion: &mut Criterion) {
    phase(criterion, "draw", 100, nothing, draw);
}

fn motions(criterion: &mut Criterion) {
    both_directions(criterion, "horizontal", Motion::Horizontal, 100);
    both_directions(criterion, "vertical", Motion::Vertical, 100);
    both_directions(criterion, "word", Motion::Word, 100);
    both_directions(criterion, "line", Motion::Line, 100);
    both_directions(criterion, "page", Motion::Page, 20);
}

/// Times a motion each way. Forward starts at the top of the file and backward near the end,
/// so both have `run` presses of text to move through.
fn both_directions(
    criterion: &mut Criterion,
    name: &str,
    motion: fn(Direction) -> Motion,
    run: u64,
) {
    phase(
        criterion,
        &format!("{name}_forward"),
        run,
        nothing,
        |editor, frame| press(editor, frame, motion(Direction::Forward), 1),
    );
    phase(
        criterion,
        &format!("{name}_backward"),
        run,
        near_end,
        |editor, frame| press(editor, frame, motion(Direction::Backward), 1),
    );
}

/// A second press wouldn't move, so every run is a single press.
fn file_edges(criterion: &mut Criterion) {
    phase(criterion, "file_forward", 1, nothing, |editor, frame| {
        press(editor, frame, Motion::File(Direction::Forward), 1);
    });
    phase(criterion, "file_backward", 1, near_end, |editor, frame| {
        press(editor, frame, Motion::File(Direction::Backward), 1);
    });
}

/// Ends up a few pages before the end of the file with a full screen of text. Right after
/// the jump most rows are empty, which would make every backward draw look cheap.
fn near_end(editor: &mut Editor, frame: &mut Frame) {
    press(editor, frame, Motion::File(Direction::Forward), 1);
    press(editor, frame, Motion::Page(Direction::Backward), 3);
}

fn type_and_delete(criterion: &mut Criterion) {
    let run = TYPED.len() as u64;

    phase(criterion, "type", run, nothing, |editor, frame| {
        act(editor, TextBoxAction::Text(TextAction::Insert('x')));
        draw(editor, frame);
    });

    phase(criterion, "delete", run, type_text, |editor, frame| {
        act(editor, TextBoxAction::Text(TextAction::Delete));
        draw(editor, frame);
    });
}

/// The edit that makes a revert do something is setup, so every run is a single revert.
fn revert(criterion: &mut Criterion) {
    phase(
        criterion,
        "revert",
        1,
        |editor, _frame| act(editor, TextBoxAction::Text(TextAction::Insert('x'))),
        |editor, frame| {
            act(editor, TextBoxAction::Text(TextAction::Revert));
            draw(editor, frame);
        },
    );
}

fn nothing(_: &mut Editor, _: &mut Frame) {}

/// The lines of the text of the `paints` group, ten bytes each.
const PAINT_LINES: usize = 10_000;

/// How many paints the layers of the `paints` group have: few, and as many as a big file has.
const PAINT_COUNTS: [usize; 2] = [500, 10_000];

/// A text of `PAINT_LINES` lines with the cursor inside the word of the middle one, which is the
/// first of a paint.
fn plain_text() -> Text {
    let mut text = Text::new(
        Rect::new(0, 0, Area::new(COLS, ROWS)),
        TextSettings::default(),
    );
    drop(text.open_buffer(Buffer::from("abcd efgh\n".repeat(PAINT_LINES).as_str())));
    text.go_to_line(PAINT_LINES / 2 + 1);
    text.perform(TextAction::Motion(Motion::Horizontal(Direction::Forward)));
    text
}

/// `count` paints of four bytes, spread evenly over the text of `plain_text`. The last one is
/// drawn as `last`, so two layers can differ at their very end.
fn layer(count: usize, last: Tag) -> Vec<Paint> {
    let stride = PAINT_LINES * 10 / count;
    let mut layer: Vec<Paint> = (0..count)
        .map(|index| Paint {
            range: index * stride..index * stride + 4,
            tag: Tag::Keyword,
        })
        .collect();
    layer.last_mut().expect("there is at least one paint").tag = last;
    layer
}

/// What an edit costs a text that has a layer of paints to move, and what replacing a layer of
/// the same size costs, so the cheaper of the two is what an owner of paints should do.
fn paints(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("paints");

    // The same insert, with nothing to map: what the paints add is the difference
    group.bench_function("insert_without_paints", |bencher| {
        let text = plain_text();
        bencher.iter_batched_ref(
            || text.clone(),
            |text| text.insert('x'),
            BatchSize::PerIteration,
        );
    });

    for count in PAINT_COUNTS {
        group.bench_with_input(
            BenchmarkId::new("insert_with_paints", count),
            &count,
            |bencher, &count| {
                let mut text = plain_text();
                text.set_paints(PaintSource::Tint, &mut layer(count, Tag::Keyword));
                bencher.iter_batched_ref(
                    || text.clone(),
                    |text| text.insert('x'),
                    BatchSize::PerIteration,
                );
            },
        );

        // The two layers differ at their last paint, so the text takes a whole compare to find
        // out. Filling the vec again is the least an owner has to do to have a layer to give.
        group.bench_with_input(
            BenchmarkId::new("set_paints", count),
            &count,
            |bencher, &count| {
                let mut text = plain_text();
                let layers = [layer(count, Tag::Keyword), layer(count, Tag::String)];
                let mut next = 0;
                let mut owned = Vec::with_capacity(count);
                bencher.iter(|| {
                    owned.extend_from_slice(&layers[next]);
                    next = 1 - next;
                    text.set_paints(PaintSource::Tint, &mut owned);
                    hint::black_box(&owned);
                });
            },
        );
    }

    group.finish();
}

/// How far apart the matches of the `matches` group start: close, as a query of one letter finds
/// them in the text of a file, and far, as a word does.
const MATCH_STRIDES: [(&str, usize); 2] = [("near", 2), ("far", 200)];

/// How many matches each of `MATCH_STRIDES` has, so the view of the group holds about a thousand
/// of the near ones and about ten of the far ones.
const MATCH_COUNTS: [usize; 2] = [1_000, 10];

/// What drawing a text costs when a search has matches in what is shown, at each cell. The text
/// is a 100 KB file of code and the view is as big as the editor's, so the matches are the ones
/// in view and the rest of the file has none, which is what the search gives.
fn matches(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("matches");
    let theme = Theme::default();

    for ((name, stride), count) in MATCH_STRIDES.into_iter().zip(MATCH_COUNTS) {
        group.bench_with_input(
            BenchmarkId::new(name, count),
            &(stride, count),
            |bencher, &(stride, count)| {
                let mut text = Text::new(
                    Rect::new(0, 0, Area::new(COLS, ROWS)),
                    TextSettings::default(),
                );
                drop(text.open_buffer(Buffer::from(self::text(100_000).as_str())));
                let mut paints: Vec<Paint> = (0..count)
                    .map(|index| Paint {
                        range: index * stride..index * stride + 1,
                        tag: Tag::SearchMatch,
                    })
                    .collect();
                set_matches(&mut text, &mut paints);
                let rect = Rect::new(0, 0, Area::new(COLS, ROWS));
                let mut frame = Frame::new(rect.area, None);
                bencher.iter(|| {
                    text.render(rect, &mut Canvas::root(&mut frame, &theme));
                    hint::black_box(&frame);
                });
            },
        );
    }

    group.finish();
}

/// Hands the text the matches to draw.
fn set_matches(text: &mut Text, matches: &mut Vec<Paint>) {
    text.set_paints(PaintSource::Matches, matches);
}

/// What the `problems` group draws: how far apart the problems start, how wide each is, and how
/// many there are, so the view holds about ten of the first and about a thousand of the others.
/// The first two are one byte wide and apart, the last are three bytes wide and overlap, and are
/// given to the text as an owner makes them apart, the worst of the two that cover a byte for
/// each byte.
const PROBLEMS: [(&str, usize, usize, usize); 3] = [
    ("far", 200, 1, 10),
    ("near", 2, 1, 1_000),
    ("overlapping", 2, 3, 1_000),
];

/// The tags of the problems, one for each of the severities, in turn.
const SEVERITIES: [Tag; 4] = [
    Tag::DiagnosticHint,
    Tag::DiagnosticError,
    Tag::DiagnosticInformation,
    Tag::DiagnosticWarning,
];

/// The layer of `count` problems that start `stride` bytes apart and are `width` bytes wide, as
/// the text is given it.
fn problems_layer(stride: usize, width: usize, count: usize) -> Vec<Paint> {
    let tag = |index: usize| SEVERITIES[index % SEVERITIES.len()];
    let mut layer = vec![];
    for index in 0..count {
        let start = index * stride;
        if width <= stride {
            layer.push(Paint {
                range: start..start + width,
                tag: tag(index),
            });
            continue;
        }
        // Each problem covers the byte it shares with the one before it as the worse of the two
        let shared = tag(index).min(tag(index.saturating_sub(1)));
        layer.push(Paint {
            range: start..start + 1,
            tag: if index == 0 { tag(index) } else { shared },
        });
        layer.push(Paint {
            range: start + 1..start + stride,
            tag: tag(index),
        });
    }
    layer
}

/// What drawing a text costs when it has problems in view, which it underlines at each cell. The
/// text is a 100 KB file of code and the view is as big as the editor's.
fn problems(criterion: &mut Criterion) {
    let mut group = criterion.benchmark_group("problems");
    let theme = Theme::default();

    for (name, stride, width, count) in PROBLEMS {
        group.bench_with_input(
            BenchmarkId::new(name, count),
            &(stride, width, count),
            |bencher, &(stride, width, count)| {
                let mut text = Text::new(
                    Rect::new(0, 0, Area::new(COLS, ROWS)),
                    TextSettings::default(),
                );
                drop(text.open_buffer(Buffer::from(self::text(100_000).as_str())));
                text.set_paints(
                    PaintSource::Problems,
                    &mut problems_layer(stride, width, count),
                );
                let rect = Rect::new(0, 0, Area::new(COLS, ROWS));
                let mut frame = Frame::new(rect.area, None);
                bencher.iter(|| {
                    text.render(rect, &mut Canvas::root(&mut frame, &theme));
                    hint::black_box(&frame);
                });
            },
        );
    }

    group.finish();
}

criterion::criterion_group!(
    benches,
    open,
    draw_only,
    motions,
    file_edges,
    type_and_delete,
    revert,
    paints,
    matches,
    problems
);

criterion::criterion_main!(benches);
