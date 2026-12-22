//! Drives a text with random calls and checks its invariants after each one (S-INVARIANTS). The
//! strategies and the model of its text are what the fuzz tests of the things that hold a text
//! use too.

use std::{iter, num::NonZeroUsize, ops::Range};

use proptest::{collection, prelude::*};
use unicode_segmentation::UnicodeSegmentation;

use super::{Direction, Motion, Paint, PaintSource, Selection, Slot, Text, TextSettings, paint};
use crate::{
    buffer::{Buffer, Changes},
    diagnostics::Severity,
    frame::{Area, Frame, Rect},
    input::{Mode, action::TextAction},
    layout::{Canvas, Element},
    probe,
    text::tests::paints_of,
    theme::Tag,
};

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
    Problems(Vec<(usize, usize, Severity)>),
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
                let mut layer = layer_of(&paints);
                view.set_paints(PaintSource::Tint, &mut layer);
                assert!(layer.is_empty(), "the paints are taken, none left over");
            }
            Self::Words(words) => {
                let mut layer = layer_of(&words);
                view.set_paints(PaintSource::Words, &mut layer);
                assert!(layer.is_empty(), "the words are taken, none left over");
            }
        }
    }
}

/// The layer `paints` say, in the order they start and apart, each at least a byte wide: what
/// would overlap is pushed on.
pub(crate) fn layer_of(paints: &[(usize, usize, Tag)]) -> Vec<Paint> {
    let mut sorted = paints.to_vec();
    sorted.sort_by_key(|&(start, ..)| start);
    let mut free = 0;
    let mut layer = vec![];
    for (start, len, tag) in sorted {
        let start = start.max(free);
        free = start + len.max(1);
        layer.push(Paint {
            range: start..free,
            tag,
        });
    }
    layer
}

/// What each byte of a text is painted as, kept by hand: one entry for each byte, so what the
/// text does to its paints is worked out from the bytes, and not by the map of their ends.
///
/// Text that is put in takes the paint of the byte before it, which is what text typed at the end
/// of a paint or inside it does, and text put in at the start of one does not.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PaintModel {
    bytes: Vec<Option<Tag>>,
}

impl PaintModel {
    pub(crate) fn new(len: usize) -> Self {
        Self {
            bytes: vec![None; len],
        }
    }

    /// Paints `layer`, over bytes that may not be there.
    fn set(&mut self, layer: &[Paint]) {
        self.bytes.fill(None);
        for paint in layer {
            let end = paint.range.end.min(self.bytes.len());
            let start = paint.range.start.min(end);
            self.bytes[start..end].fill(Some(paint.tag));
        }
    }

    /// Paints `layer`, which may overlap, over bytes that may not be there: a byte several paints
    /// cover is painted as the smallest of their tags, which is how the worst problem wins.
    fn set_lowest(&mut self, layer: &[Paint]) {
        self.bytes.fill(None);
        for paint in layer {
            let end = paint.range.end.min(self.bytes.len());
            let start = paint.range.start.min(end);
            for byte in &mut self.bytes[start..end] {
                *byte = Some(byte.map_or(paint.tag, |tag| tag.min(paint.tag)));
            }
        }
    }

    /// What became of the text, as the buffer says, for a text now `len` bytes long.
    pub(crate) fn follow(&mut self, changes: &Changes, len: usize) {
        let Changes::Edits(edits) = changes else {
            *self = Self::new(len);
            return;
        };
        for edit in edits {
            let range = edit.removed();
            let tag = range.start.checked_sub(1).and_then(|byte| self.bytes[byte]);
            self.bytes
                .splice(range, iter::repeat_n(tag, edit.inserted_len()));
        }
    }

    /// What each byte of a text `len` bytes long is painted as by `layer`.
    pub(crate) fn of(layer: &[Paint], len: usize) -> Self {
        let mut model = Self::new(len);
        model.set(layer);
        model
    }

    /// What each byte of a text `len` bytes long is painted as by `layer`, which may overlap, see
    /// `set_lowest`.
    pub(crate) fn of_lowest(layer: &[Paint], len: usize) -> Self {
        let mut model = Self::new(len);
        model.set_lowest(layer);
        model
    }
}

/// The problems `problems` say as paints in the order they start, each at least a byte wide, that
/// may overlap.
pub(crate) fn problems_of(problems: &[(usize, usize, Severity)]) -> Vec<Paint> {
    let mut paints: Vec<_> = problems
        .iter()
        .map(|&(start, len, severity)| Paint {
            range: start..(start + len).max(start + 1),
            tag: severity.tag(),
        })
        .collect();
    paints.sort_by_key(|paint| (paint.range.start, paint.tag));
    paints
}

/// The problems `problems` say, made apart the way an owner does it.
fn flat_problems_of(problems: &[(usize, usize, Severity)]) -> Vec<Paint> {
    let mut flat = vec![];
    paint::flatten_worst(problems_of(problems).into_iter(), &mut flat, &mut vec![]);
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
            probe::diagnostic(frame.get(at)).map(Severity::tag),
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

/// Text made of the pieces that break naive code: wide, zero-width and combining glyphs,
/// tabs, both line breaks and empty lines.
pub(crate) fn text() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "a",
        "b",
        " ",
        "\t",
        "\n",
        "\r\n",
        "\n\n",
        "é",
        "e\u{301}",
        "漢",
        "🦀",
        "👨‍👩‍👧",
        "\u{200b}",
        "word_word",
        "a line long enough to wrap around a narrow view, more than once",
    ]);
    collection::vec(pieces, 0..40).prop_map(|pieces| pieces.concat())
}

/// From no cells at all to wider than the text ever gets.
pub(crate) fn rect() -> impl Strategy<Value = Rect> {
    (0..=150u16, 0..=12u16).prop_map(|(cols, rows)| Rect::new(0, 0, Area::new(cols, rows)))
}

/// Any size a terminal reports, from no cells at all to a big one.
pub(crate) fn area() -> impl Strategy<Value = Area> {
    (0..=150u16, 0..=40u16).prop_map(|(cols, rows)| Area::new(cols, rows))
}

pub(crate) fn direction() -> impl Strategy<Value = Direction> {
    prop_oneof![Just(Direction::Backward), Just(Direction::Forward)]
}

fn motion() -> impl Strategy<Value = Motion> {
    prop_oneof![
        direction().prop_map(Motion::Horizontal),
        direction().prop_map(Motion::Vertical),
        direction().prop_map(Motion::Word),
        direction().prop_map(Motion::Line),
        direction().prop_map(Motion::Page),
        direction().prop_map(Motion::File),
    ]
}

fn mode() -> impl Strategy<Value = Mode> {
    prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)]
}

/// Any action a text performs, with its arguments.
pub(crate) fn text_action() -> impl Strategy<Value = TextAction> {
    prop_oneof![
        motion().prop_map(TextAction::Motion),
        mode().prop_map(TextAction::Mode),
        any::<char>().prop_map(TextAction::Insert),
        Just(TextAction::Delete),
        Just(TextAction::DeleteSelection),
        Just(TextAction::OpenLine),
        Just(TextAction::CollapseSelection),
        Just(TextAction::CollapseStart),
        Just(TextAction::CollapseEnd),
        Just(TextAction::OpenLineAbove),
        Just(TextAction::SelectRow),
        Just(TextAction::Revert),
    ]
}

pub(crate) fn severity() -> impl Strategy<Value = Severity> {
    prop_oneof![
        Just(Severity::Error),
        Just(Severity::Warning),
        Just(Severity::Information),
        Just(Severity::Hint),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        8 => text_action().prop_map(Call::Perform),
        2 => rect().prop_map(Call::Resize),
        1 => Just(Call::CursorPosition),
        2 => Just(Call::Draw),
        1 => (1..9usize, 0..12usize).prop_map(|(tab_width, margin)| Call::Settings(tab_width, margin)),
        1 => any::<bool>().prop_map(Call::Freeze),
        1 => (0..12_u16).prop_map(Call::Grow),
        1 => prop_oneof![text(), code()].prop_map(Call::Update),
        1 => prop_oneof![text(), code()].prop_map(Call::OpenBuffer),
        2 => collection::vec((0..80usize, 0..8usize, tag()), 0..5).prop_map(Call::Words),
        2 => collection::vec((0..80usize, 0..8usize, severity()), 0..6).prop_map(Call::Problems),
        1 => collection::vec((0..80usize, 0..8usize), 0..4).prop_map(Call::Matches),
        2 => collection::vec((0..80usize, 0..8usize, tag()), 0..5).prop_map(Call::Paints),
    ]
}

/// Rust, with strings in it and the escapes that nest in them, as often as not broken, for the
/// highlights of a text to have something to nest.
pub(crate) fn code() -> impl Strategy<Value = String> {
    let pieces = prop::sample::select(vec![
        "fn a() {}",
        "let s = \"x\\ny\";",
        "\"fn b() {}\"",
        "// 漢\n",
        "\n",
        "😀",
        "\"",
        " ",
        "{",
    ]);
    collection::vec(pieces, 0..12).prop_map(|pieces| pieces.concat())
}

/// A few of the tags that tell a tint apart.
pub(crate) fn tag() -> impl Strategy<Value = Tag> {
    prop::sample::select(vec![Tag::Keyword, Tag::String, Tag::Comment, Tag::Border])
}

/// Naive plain-`String` model of a text (TODO 19.3). Independently predicts the exact resulting
/// text after every edit, revert, update, open, line-limit, read-only and frozen transition,
/// without sharing any rope or wrap logic with `Text`.
pub(crate) struct TextModel {
    text: String,
    clean: String,
    dirty: bool,
    line_limit: Option<usize>,
    read_only: bool,
    frozen: bool,
}

impl TextModel {
    pub(crate) fn new(initial: &str, line_limit: Option<usize>, read_only: bool) -> Self {
        let mut model = Self {
            text: String::new(),
            clean: String::new(),
            dirty: false,
            line_limit,
            read_only,
            frozen: false,
        };
        model.open_buffer(initial);
        model
    }

    /// What the text should hold.
    pub(crate) fn text(&self) -> &str {
        &self.text
    }

    pub(crate) fn open_buffer(&mut self, text: &str) {
        self.clean = text.to_owned();
        self.text = clip_lines(text, self.line_limit);
        self.dirty = self.text != self.clean;
    }

    pub(crate) fn update(&mut self, text: &str) {
        self.clean = text.to_owned();
        if !self.dirty {
            self.text = clip_lines(text, self.line_limit);
            self.dirty = self.text != self.clean;
        }
    }

    /// Whether `update(text)` replaces the text: it does when there is no unsaved edit to keep
    /// and the file is not the one the text was.
    pub(crate) fn replaces_on_update(&self, text: &str) -> bool {
        !self.dirty && self.clean != text
    }

    /// Whether a revert replaces the text: it does when it is not the clean one, which a revert
    /// of edits that cancelled out leaves be, and a read-only text is not reverted at all.
    pub(crate) fn replaces_on_revert(&self) -> bool {
        !self.read_only && self.dirty && self.text != self.clean
    }

    pub(crate) fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// What `action` does to the text when it is done with the selection `selection`, which is
    /// nothing in a frozen or read-only text.
    pub(crate) fn perform(&mut self, action: TextAction, selection: Selection) {
        if self.frozen || self.read_only {
            return;
        }
        match action {
            TextAction::Insert(c) => {
                let at = selection.start();
                if c == '\n' {
                    let broken = broken_line(&self.text, at);
                    self.replace_within_limit(at, at, &broken);
                } else {
                    let mut buf = [0; 4];
                    let inserted = c.encode_utf8(&mut buf);
                    self.replace_within_limit(at, at, inserted);
                }
            }
            TextAction::Delete => {
                let to = selection.start();
                if to > 0 {
                    let from = prev_grapheme_start(&self.text, to);
                    self.replace_within_limit(from, to, "");
                }
            }
            TextAction::DeleteSelection => {
                let from = selection.start();
                let to = next_grapheme_end(&self.text, selection.end());
                if from < to {
                    self.replace_within_limit(from, to, "");
                }
            }
            TextAction::OpenLine => {
                let end = line_end(&self.text, selection.head());
                let opened = format!("\n{}", indent_after(&self.text, end));
                self.replace_within_limit(end, end, &opened);
            }
            TextAction::OpenLineAbove => {
                let start = line_start(&self.text, selection.head());
                let opened = format!("{}\n", indent_of(&self.text, start));
                self.replace_within_limit(start, start, &opened);
            }
            TextAction::Revert => {
                let clean = self.clean.clone();
                self.text = clip_lines(&clean, self.line_limit);
                self.dirty = self.text != self.clean;
            }
            TextAction::Motion(_)
            | TextAction::Mode(_)
            | TextAction::CollapseSelection
            | TextAction::CollapseStart
            | TextAction::CollapseEnd
            | TextAction::InsertTyped
            | TextAction::SelectRow => {}
        }
    }

    fn replace_within_limit(&mut self, start: usize, end: usize, text: &str) {
        let kept = fit_to_limit(&self.text, start, end, text, self.line_limit);
        if start == end && kept.is_empty() {
            return;
        }
        self.text.replace_range(start..end, kept);
        // Buffer::edit marks dirty without O(N) comparison against clean_rope
        self.dirty = true;
    }
}

/// What breaking the line at `at` puts there: the break, the blanks of the next line, and a
/// closer's line when the break is between an opener and its closer.
fn broken_line(text: &str, at: usize) -> String {
    let indent = indent_after(text, at);
    let own = indent_of(text, at);
    let is_closer_next = text[at..]
        .chars()
        .next()
        .is_some_and(|c| matches!(c, '}' | ')' | ']'));
    if is_closer_next && indent.len() > own.len() {
        format!("\n{indent}\n{own}")
    } else {
        format!("\n{indent}")
    }
}

/// The blanks of the line byte `at` is on, at its start.
fn indent_of(text: &str, at: usize) -> String {
    let start = line_start(text, at);
    let end = line_end(text, at);
    text[start..end]
        .chars()
        .take_while(|&c| c == ' ' || c == '\t')
        .collect()
}

/// The blanks a line started at `at` has: its own, and one step more after an opener.
fn indent_after(text: &str, at: usize) -> String {
    let mut indent = indent_of(text, at);
    let opens = text[line_start(text, at)..at]
        .chars()
        .rev()
        .find(|c| !c.is_whitespace())
        .is_some_and(|c| matches!(c, '{' | '(' | '['));
    if opens {
        indent.push_str(if indent.starts_with(' ') {
            "    "
        } else {
            "\t"
        });
    }
    indent
}

fn line_count(text: &str) -> usize {
    text.bytes().filter(|&byte| byte == b'\n').count() + 1
}

fn clip_lines(text: &str, limit: Option<usize>) -> String {
    let Some(limit) = limit else {
        return text.to_owned();
    };
    let Some((at, _)) = text.match_indices('\n').nth(limit - 1) else {
        return text.to_owned();
    };
    let cut = &text[..at];
    cut.strip_suffix('\r').unwrap_or(cut).to_owned()
}

fn fit_to_limit<'a>(
    current: &str,
    start: usize,
    end: usize,
    inserted: &'a str,
    limit: Option<usize>,
) -> &'a str {
    let Some(limit) = limit else {
        return inserted;
    };
    let removed = current[start..end]
        .bytes()
        .filter(|&byte| byte == b'\n')
        .count();
    let kept = line_count(current).saturating_sub(removed).max(1);
    let room = limit.saturating_sub(kept);
    let Some((at, _)) = inserted.match_indices('\n').nth(room) else {
        return inserted;
    };
    let cut = &inserted[..at];
    cut.strip_suffix('\r').unwrap_or(cut)
}

fn prev_grapheme_start(text: &str, byte: usize) -> usize {
    text[..byte]
        .grapheme_indices(true)
        .next_back()
        .map_or(0, |(at, _)| at)
}

fn next_grapheme_end(text: &str, byte: usize) -> usize {
    if byte >= text.len() {
        return text.len();
    }
    text[byte..]
        .grapheme_indices(true)
        .next()
        .map_or(text.len(), |(_, grapheme)| byte + grapheme.len())
}

fn line_start(text: &str, byte: usize) -> usize {
    text[..byte].rfind('\n').map_or(0, |at| at + 1)
}

fn line_end(text: &str, byte: usize) -> usize {
    // A `\r` ends a line only as the first half of `\r\n`, so one at the end of the text is text
    let Some(offset) = text[byte..].find('\n') else {
        return text.len();
    };
    let after = byte + offset;
    if after > 0 && text.as_bytes()[after - 1] == b'\r' {
        after - 1
    } else {
        after
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in rect(),
        initial in prop_oneof![text(), code()],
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
                    problems = PaintModel::of_lowest(&problems_of(given), model.text().len());
                }
                Call::Paints(given) => painted.set(&layer_of(given)),
                Call::Matches(given) => matched.set(&matches_of(given)),
                Call::Words(given) => worded.set(&layer_of(given)),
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
                &PaintModel::of(paints_of(&view, PaintSource::Tint), model.text().len()),
                &painted,
                "the tints follow the text byte for byte"
            );
            prop_assert_eq!(
                &PaintModel::of(paints_of(&view, PaintSource::Matches), model.text().len()),
                &matched,
                "the matches follow the text byte for byte"
            );
            prop_assert_eq!(
                &PaintModel::of(paints_of(&view, PaintSource::Problems), model.text().len()),
                &problems,
                "the worst problem of each byte follows the text"
            );
            prop_assert_eq!(
                &PaintModel::of(paints_of(&view, PaintSource::Words), model.text().len()),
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
