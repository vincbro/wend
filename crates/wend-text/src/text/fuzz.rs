//! Drives a text with random calls and checks its invariants after each one (S-INVARIANTS). The
//! strategies and the models it compares with are in `testing`, which the fuzz tests of the things
//! that hold a text use too.

use std::{num::NonZeroUsize, ops::Range};

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Frame, Rect},
    testing,
    testing::probe,
    theme::Tag,
};

use super::{
    Direction, Motion, Paint, PaintSource, Slot, Text, TextSettings, paint,
    testing as text_testing,
    testing::{PaintModel, TextModel},
};
use crate::{TextAction, buffer::Buffer};

/// One public call on a text, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Perform(TextAction),
    Resize(Rect),
    CursorPosition,
    /// Draws the text, which lays it out and takes back what was dirty.
    Draw,
    Update(String),
    OpenBuffer(String),
    Freeze(bool),
    /// Gives the text new settings for its tab width and margin.
    Settings(usize, usize),
    /// Grows the text to its rows, as the owner of one that is sized by it does.
    Grow(u16),
    /// What is said to be wrong, as starts, lengths and severities, the stretches possibly past
    /// the text and overlapping. The layer of `PaintSource::Problems`, which an owner makes
    /// apart with `flatten_worst` first.
    Problems(Vec<(usize, usize, Tag)>),
    /// Stretches to draw as a match, as starts and lengths, possibly past the text. The layer of
    /// `PaintSource::Matches`, whose paints are apart and so are merged where they overlap.
    Matches(Vec<(usize, usize)>),
    /// A tint, as starts, lengths and tags, the stretches possibly past the text.
    Paints(Vec<(usize, usize, Tag)>),
    /// Words, as starts, lengths and tags, the stretches possibly past the text. The layer of
    /// `PaintSource::Words`, which the owner of a syntax makes and which is a tint here.
    Words(Vec<(usize, usize, Tag)>),
}

impl Call {
    fn run(self, view: &mut Text) {
        match self {
            Self::Perform(action) => view.perform(action),
            Self::Resize(rect) => view.resize(rect),
            Self::CursorPosition => {
                view.cursor_position();
            }
            Self::Draw => {
                let rect = view.rect();
                let mut frame = Frame::new(rect.area, None);
                view.render(rect, &mut Canvas::root(&mut frame, &probe::theme()));
                assert!(
                    !view.is_dirty(),
                    "drawing the text takes back what was dirty"
                );
                check_matches_drawn(view, &frame);
                check_problems_drawn(view, &frame);
            }
            Self::Update(text) => view.update(text.as_bytes()).unwrap(),
            Self::OpenBuffer(text) => {
                view.open_buffer(Buffer::from(text.as_str()));
            }
            Self::Freeze(is_frozen) => view.set_frozen(is_frozen),
            Self::Settings(tab_width, margin) => {
                let settings = TextSettings {
                    tab_width: NonZeroUsize::new(tab_width).unwrap(),
                    scroll_margin: margin,
                };
                view.set_settings(settings);
                assert_eq!(view.settings(), settings);
            }
            Self::Grow(max) => {
                view.set_growable();
                let rect = view.rect();
                let rows = view.rows(rect.area.cols, max);
                assert!(rows <= max, "never more than asked for");
                view.resize(Rect::new(
                    rect.col,
                    rect.row,
                    Area::new(rect.area.cols, rows),
                ));
            }
            Self::Problems(problems) => {
                let mut layer = flat_problems_of(&problems);
                view.set_paints(PaintSource::Problems, &mut layer);
                assert!(layer.is_empty(), "the problems are taken, none left over");
            }
            Self::Matches(ranges) => {
                let mut layer = matches_of(&ranges);
                view.set_paints(PaintSource::Matches, &mut layer);
                assert!(layer.is_empty(), "the matches are taken, none left over");
            }
            Self::Paints(paints) => {
                let mut layer = text_testing::layer_of(&paints);
                view.set_paints(PaintSource::Tint, &mut layer);
                assert!(layer.is_empty(), "the paints are taken, none left over");
            }
            Self::Words(words) => {
                let mut layer = text_testing::layer_of(&words);
                view.set_paints(PaintSource::Words, &mut layer);
                assert!(layer.is_empty(), "the words are taken, none left over");
            }
        }
    }
}

/// The problems `problems` say, made apart the way an owner does it.
fn flat_problems_of(problems: &[(usize, usize, Tag)]) -> Vec<Paint> {
    let mut flat = vec![];
    paint::flatten_worst(
        text_testing::problems_of(problems).into_iter(),
        &mut flat,
        &mut vec![],
    );
    flat
}

/// The matches `ranges` say, as paints in order, apart and none empty: what overlaps is merged.
fn matches_of(ranges: &[(usize, usize)]) -> Vec<Paint> {
    let mut sorted: Vec<_> = ranges
        .iter()
        .map(|&(start, len)| start..start + len.max(1))
        .collect();
    sorted.sort_by_key(|range| range.start);
    let mut merged: Vec<Range<usize>> = vec![];
    for range in sorted {
        match merged.last_mut() {
            Some(last) if range.start <= last.end => last.end = last.end.max(range.end),
            _ => merged.push(range),
        }
    }
    merged
        .into_iter()
        .map(|range| Paint {
            range,
            tag: Tag::SearchMatch,
        })
        .collect()
}

/// Checks the cells of `frame`, which `view` was just drawn into, against a search of the layer of
/// problems for each byte: a cell of a glyph, and of its tails, is underlined as the layer says its
/// byte is, and the cells that are no glyph or a frozen text's are not underlined at all.
fn check_problems_drawn(view: &Text, frame: &Frame) {
    for (pos, slot) in view.viewport.wrap().slots() {
        let at = Text::cell_position(view.rect(), pos);
        if at.col >= frame.area().cols || at.row >= frame.area().rows {
            continue;
        }
        let found = match slot {
            Slot::Glyph(_) | Slot::Tail(_) if !view.is_frozen() => view
                .viewport
                .wrap()
                .glyph(slot)
                .and_then(|glyph| view.paints.tag_at(PaintSource::Problems, glyph.start())),
            Slot::Glyph(_) | Slot::Tail(_) | Slot::Marker(_) | Slot::Blank => None,
        };
        assert_eq!(
            probe::diagnostic(frame.get(at)),
            found,
            "the cell at {pos:?} is underlined as the layer says its byte is"
        );
    }
}

/// Checks the cells of `frame`, which `view` was just drawn into, against a search of the layer of
/// matches for each byte, which has no cursor to move: a cell of a glyph is drawn as a match when
/// the layer says its byte is one and the text's own selection or a freeze doesn't take it.
fn check_matches_drawn(view: &Text, frame: &Frame) {
    let selected = view.selection_range();
    for (pos, slot) in view.viewport.wrap().slots() {
        let Some(glyph) = view.viewport.wrap().glyph(slot) else {
            continue;
        };
        if let Slot::Marker(_) | Slot::Blank = slot {
            continue;
        }
        let start = glyph.start();
        let found = view.paints.tag_at(PaintSource::Matches, start).is_some();
        let is_taken = view.is_frozen() || selected.contains(&start);
        let at = Text::cell_position(view.rect(), pos);
        // The frame is as big as the text, so what a text that is not at its corner shows past
        // the frame's edge is not drawn
        if at.col >= frame.area().cols || at.row >= frame.area().rows {
            continue;
        }
        let cell = frame.get(at);
        assert_eq!(
            probe::is_match(cell),
            found && !is_taken,
            "the cell at {pos:?} of the glyph at byte {start} is a match when its byte is one and \
             nothing is over it"
        );
    }
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        8 => text_testing::text_action().prop_map(Call::Perform),
        2 => testing::rect().prop_map(Call::Resize),
        1 => Just(Call::CursorPosition),
        2 => Just(Call::Draw),
        1 => (1..9usize, 0..12usize).prop_map(|(tab_width, margin)| Call::Settings(tab_width, margin)),
        1 => any::<bool>().prop_map(Call::Freeze),
        1 => (0..12_u16).prop_map(Call::Grow),
        1 => prop_oneof![testing::text(), text_testing::code()].prop_map(Call::Update),
        1 => prop_oneof![testing::text(), text_testing::code()].prop_map(Call::OpenBuffer),
        2 => collection::vec((0..80usize, 0..8usize, text_testing::tag()), 0..5).prop_map(Call::Words),
        2 => collection::vec((0..80usize, 0..8usize, text_testing::diagnostic()), 0..6).prop_map(Call::Problems),
        1 => collection::vec((0..80usize, 0..8usize), 0..4).prop_map(Call::Matches),
        2 => collection::vec((0..80usize, 0..8usize, text_testing::tag()), 0..5).prop_map(Call::Paints),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in testing::rect(),
        initial in prop_oneof![testing::text(), text_testing::code()],
        line_limit in prop::option::of(1..4usize),
        read_only in any::<bool>(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut view = Text::new(start, TextSettings::default());
        if let Some(limit) = line_limit {
            view.limit_lines(NonZeroUsize::new(limit).unwrap());
        }
        view.open_buffer(Buffer::from(initial.as_str()));
        view.set_read_only(read_only);
        view.check_invariants();

        let mut model = TextModel::new(&initial, line_limit, read_only);
        view.take_changes();
        let mut painted = PaintModel::new(model.text().len());
        let mut matched = PaintModel::new(model.text().len());
        let mut problems = PaintModel::new(model.text().len());
        let mut worded = PaintModel::new(model.text().len());
        prop_assert_eq!(&view.buffer().rope().to_string(), model.text());
        for call in calls {
            let before = view.selection();
            match &call {
                Call::Perform(action) => model.perform(*action, before),
                Call::Update(text) => model.update(text),
                Call::OpenBuffer(text) => model.open_buffer(text),
                Call::Freeze(frozen) => model.set_frozen(*frozen),
                Call::Problems(given) => {
                    problems = PaintModel::of_lowest(&text_testing::problems_of(given), model.text().len());
                }
                Call::Paints(given) => painted.set(&text_testing::layer_of(given)),
                Call::Matches(given) => matched.set(&matches_of(given)),
                Call::Words(given) => worded.set(&text_testing::layer_of(given)),
                Call::Resize(_)
                | Call::CursorPosition
                | Call::Draw
                | Call::Settings(..)
                | Call::Grow(_) => {}
            }
            call.run(&mut view);
            view.check_invariants();
            prop_assert_eq!(
                &view.buffer().rope().to_string(),
                model.text(),
                "text diverged from naive String model"
            );
            let changes = view.take_changes();
            painted.follow(&changes, model.text().len());
            matched.follow(&changes, model.text().len());
            problems.follow(&changes, model.text().len());
            worded.follow(&changes, model.text().len());
            prop_assert_eq!(
                &PaintModel::of(text_testing::paints_of(&view, PaintSource::Tint), model.text().len()),
                &painted,
                "the tints follow the text byte for byte"
            );
            prop_assert_eq!(
                &PaintModel::of(text_testing::paints_of(&view, PaintSource::Matches), model.text().len()),
                &matched,
                "the matches follow the text byte for byte"
            );
            prop_assert_eq!(
                &PaintModel::of(text_testing::paints_of(&view, PaintSource::Problems), model.text().len()),
                &problems,
                "the worst problem of each byte follows the text"
            );
            prop_assert_eq!(
                &PaintModel::of(text_testing::paints_of(&view, PaintSource::Words), model.text().len()),
                &worded,
                "the words follow the text byte for byte"
            );
        }
    }
}

/// Stretches that nest and overlap in any way, with any tags, in the order they start, as the
/// highlights of a syntax do.
fn raw_paints() -> impl Strategy<Value = Vec<Paint>> {
    collection::vec(
        (
            0..40usize,
            0..12usize,
            prop::sample::select(Tag::ALL.to_vec()),
        ),
        0..12,
    )
    .prop_map(|mut stretches| {
        stretches.sort_by_key(|&(start, ..)| start);
        stretches
            .into_iter()
            .map(|(start, len, tag)| Paint {
                range: start..start + len,
                tag,
            })
            .collect()
    })
}

/// Checks that `flat` is apart, in order and with no empty paint, and that the byte `byte` of it
/// is painted as `expected`, for every byte there is.
#[track_caller]
fn check_flat(raw: &[Paint], flat: &[Paint], expected: impl Fn(usize) -> Option<Tag>) {
    assert!(
        flat.iter().all(|paint| !paint.range.is_empty())
            && flat
                .windows(2)
                .all(|pair| pair[0].range.end <= pair[1].range.start),
        "{raw:?} made apart is in order, apart and has no empty paint, got {flat:?}"
    );
    let end = raw.iter().map(|paint| paint.range.end).max().unwrap_or(0) + 1;
    for byte in 0..end {
        let found = flat
            .iter()
            .find(|paint| paint.range.contains(&byte))
            .map(|paint| paint.tag);
        assert_eq!(
            found,
            expected(byte),
            "byte {byte} of {raw:?} made into {flat:?}"
        );
    }
}

proptest! {
    #[test]
    fn nested_paints_made_apart_are_the_last_that_covers_each_byte(raw in raw_paints()) {
        let mut flat = vec![];

        paint::flatten_latest(raw.iter().cloned(), &mut flat, &mut vec![]);

        // Looked up by a search of the raw paints for each byte, with no state to get wrong
        check_flat(&raw, &flat, |byte| {
            raw.iter().rev().find(|paint| paint.range.contains(&byte)).map(|paint| paint.tag)
        });
    }

    #[test]
    fn overlapping_paints_made_apart_are_the_smallest_tag_that_covers_each_byte(raw in raw_paints()) {
        let mut flat = vec![];

        paint::flatten_worst(raw.iter().cloned(), &mut flat, &mut vec![]);

        check_flat(&raw, &flat, |byte| {
            raw.iter().filter(|paint| paint.range.contains(&byte)).map(|paint| paint.tag).min()
        });
    }
}

#[test]
fn migrated_view_fuzz_regressions_hold() {
    // Saved shrink 1 from proptest-regressions/view/fuzz.txt
    let mut view = Text::new(Rect::new(0, 0, Area::new(0, 0)), TextSettings::default());
    view.resize(Rect::new(0, 0, Area::new(1, 1)));
    view.check_invariants();

    // Saved shrink 2 from proptest-regressions/view/fuzz.txt
    let mut view = Text::new(Rect::new(0, 0, Area::new(0, 0)), TextSettings::default());
    view.open_buffer(Buffer::from(
        "éa line long enough to wrap around a narrow view, more than oncee\u{301}👨\u{200d}👩\u{200d}👧\na line long enough to wrap around a narrow view, more than once\r\n",
    ));
    view.resize(Rect::new(0, 0, Area::new(71, 1)));
    view.perform(TextAction::SelectRow);
    view.perform(TextAction::Motion(Motion::Word(Direction::Backward)));
    view.check_invariants();

    // Saved shrink 3 from proptest-regressions/view/fuzz.txt
    let mut view = Text::new(Rect::new(0, 0, Area::new(0, 0)), TextSettings::default());
    view.open_buffer(Buffer::from("a\n\n\na\na漢"));
    view.perform(TextAction::Insert('¡'));
    view.perform(TextAction::Insert('\u{3fffe}'));
    view.resize(Rect::new(0, 0, Area::new(1, 11)));
    view.perform(TextAction::Motion(Motion::Page(Direction::Forward)));
    view.check_invariants();
}
