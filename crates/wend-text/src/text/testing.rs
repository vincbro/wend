//! What the tests of a text and of what is built on it share, behind the `testing` feature: the
//! texts and the draws they make, the strategies for every call on a text, and the models that
//! say what a text and its paints should hold, with none of the code they check.

use std::iter;

use proptest::{collection, prelude::*};
use unicode_segmentation::UnicodeSegmentation;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, CellPosition, Frame, Rect},
    testing::probe,
    theme::Tag,
};

use super::{Direction, Motion, Paint, PaintSource, Selection, Slot, Text, TextSettings};
use crate::{
    Mode, TextAction,
    buffer::{Buffer, Changes},
};

/// What `source` paints in `text`: what was set, moved along with the edits since.
#[must_use]
pub fn paints_of(text: &Text, source: PaintSource) -> &[Paint] {
    text.paints.layer(source)
}

/// Where each glyph of the wrap of `text` is in the frame and the byte it starts at.
///
/// # Panics
///
/// If a slot that says it is a glyph has none.
#[must_use]
pub fn glyph_cells(text: &Text) -> Vec<(CellPosition, usize)> {
    let wrap = text.viewport.wrap();
    wrap.slots()
        .filter_map(|(pos, slot)| {
            let Slot::Glyph(_) = slot else {
                return None;
            };
            let start = wrap.glyph(slot).expect("a glyph slot has a glyph").start();
            Some((Text::cell_position(text.rect(), pos), start))
        })
        .collect()
}

/// A text `cols` columns wide and `rows` tall that shows `text`, with the default settings.
#[must_use]
pub fn text(text: &str, cols: u16, rows: u16) -> Text {
    let mut shown = Text::new(
        Rect::new(0, 0, Area::new(cols, rows)),
        TextSettings::default(),
    );
    shown.open_buffer(Buffer::from(text));
    shown.refresh_wrap();
    shown
}

/// Renders the text into a frame that is exactly as big as it is.
pub fn rendered(shown: &mut Text) -> Frame {
    let mut frame = Frame::new(shown.rect.area, None);
    let rect = shown.rect;
    let theme = probe::theme();
    shown.render(rect, &mut Canvas::root(&mut frame, &theme));
    frame
}

/// Every action a user can reach in a text, to run on it and its read-only twin.
#[must_use]
pub fn every_action() -> Vec<TextAction> {
    let mut actions = vec![
        TextAction::Insert('x'),
        TextAction::Insert('\n'),
        TextAction::Delete,
        TextAction::DeleteSelection,
        TextAction::OpenLine,
        TextAction::CollapseSelection,
        TextAction::CollapseStart,
        TextAction::CollapseEnd,
        TextAction::OpenLineAbove,
        TextAction::SelectRow,
        TextAction::SelectAll,
        TextAction::Motion(Motion::WordEnd),
        TextAction::Motion(Motion::Find('o')),
        TextAction::Motion(Motion::Till('o')),
        TextAction::Motion(Motion::MatchingBracket),
        TextAction::Revert,
    ];
    for mode in [Mode::Normal, Mode::Select, Mode::Insert] {
        actions.push(TextAction::Mode(mode));
    }
    for direction in [Direction::Backward, Direction::Forward] {
        actions.extend(
            [
                Motion::Horizontal,
                Motion::Vertical,
                Motion::Word,
                Motion::Line,
                Motion::Paragraph,
                Motion::Page,
                Motion::HalfPage,
                Motion::File,
            ]
            .map(|motion| TextAction::Motion(motion(direction))),
        );
    }
    actions
}

/// The layer `paints` say, in the order they start and apart, each at least a byte wide: what
/// would overlap is pushed on.
#[must_use]
pub fn layer_of(paints: &[(usize, usize, Tag)]) -> Vec<Paint> {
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
pub struct PaintModel {
    bytes: Vec<Option<Tag>>,
}

impl PaintModel {
    #[must_use]
    pub fn new(len: usize) -> Self {
        Self {
            bytes: vec![None; len],
        }
    }

    /// Paints `layer`, over bytes that may not be there.
    pub fn set(&mut self, layer: &[Paint]) {
        self.bytes.fill(None);
        for paint in layer {
            let end = paint.range.end.min(self.bytes.len());
            let start = paint.range.start.min(end);
            self.bytes[start..end].fill(Some(paint.tag));
        }
    }

    /// Paints `layer`, which may overlap, over bytes that may not be there: a byte several paints
    /// cover is painted as the smallest of their tags, which is how the worst problem wins.
    pub fn set_lowest(&mut self, layer: &[Paint]) {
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
    pub fn follow(&mut self, changes: &Changes, len: usize) {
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
    #[must_use]
    pub fn of(layer: &[Paint], len: usize) -> Self {
        let mut model = Self::new(len);
        model.set(layer);
        model
    }

    /// What each byte of a text `len` bytes long is painted as by `layer`, which may overlap, see
    /// `set_lowest`.
    #[must_use]
    pub fn of_lowest(layer: &[Paint], len: usize) -> Self {
        let mut model = Self::new(len);
        model.set_lowest(layer);
        model
    }
}

/// The problems `problems` say as paints in the order they start, each at least a byte wide, that
/// may overlap.
#[must_use]
pub fn problems_of(problems: &[(usize, usize, Tag)]) -> Vec<Paint> {
    let mut paints: Vec<_> = problems
        .iter()
        .map(|&(start, len, tag)| Paint {
            range: start..(start + len).max(start + 1),
            tag,
        })
        .collect();
    paints.sort_by_key(|paint| (paint.range.start, paint.tag));
    paints
}

/// Naive plain-`String` model of a text (TODO 19.3). Independently predicts the exact resulting
/// text after every edit, revert, update, open, line-limit, read-only and frozen transition,
/// without sharing any rope or wrap logic with `Text`.
#[derive(Debug)]
pub struct TextModel {
    text: String,
    clean: String,
    dirty: bool,
    line_limit: Option<usize>,
    read_only: bool,
    frozen: bool,
}

impl TextModel {
    #[must_use]
    pub fn new(initial: &str, line_limit: Option<usize>, read_only: bool) -> Self {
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
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn open_buffer(&mut self, text: &str) {
        text.clone_into(&mut self.clean);
        self.text = clip_lines(text, self.line_limit);
        self.dirty = self.text != self.clean;
    }

    pub fn update(&mut self, text: &str) {
        text.clone_into(&mut self.clean);
        if !self.dirty {
            self.text = clip_lines(text, self.line_limit);
            self.dirty = self.text != self.clean;
        }
    }

    /// Whether `update(text)` replaces the text: it does when there is no unsaved edit to keep
    /// and the file is not the one the text was.
    #[must_use]
    pub fn replaces_on_update(&self, text: &str) -> bool {
        !self.dirty && self.clean != text
    }

    /// Whether a revert replaces the text: it does when it is not the clean one, which a revert
    /// of edits that cancelled out leaves be, and a read-only text is not reverted at all.
    #[must_use]
    pub fn replaces_on_revert(&self) -> bool {
        !self.read_only && self.dirty && self.text != self.clean
    }

    pub fn set_frozen(&mut self, frozen: bool) {
        self.frozen = frozen;
    }

    /// What `action` does to the text when it is done with the selection `selection`, which is
    /// nothing in a frozen or read-only text.
    pub fn perform(&mut self, action: TextAction, selection: Selection) {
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
            | TextAction::FindTyped
            | TextAction::TillTyped
            | TextAction::SelectRow
            | TextAction::SelectAll => {}
        }
    }

    pub fn replace_within_limit(&mut self, start: usize, end: usize, text: &str) {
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

pub fn direction() -> impl Strategy<Value = Direction> {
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
        Just(Motion::WordEnd),
        direction().prop_map(Motion::Paragraph),
        direction().prop_map(Motion::HalfPage),
        sought().prop_map(Motion::Find),
        sought().prop_map(Motion::Till),
        Just(Motion::MatchingBracket),
    ]
}

/// A character to move to: any, and as often one that a text is likely to have.
fn sought() -> impl Strategy<Value = char> {
    prop_oneof![
        any::<char>(),
        prop::sample::select(vec!['a', ' ', '\n', '"', '{', '漢']),
    ]
}

fn mode() -> impl Strategy<Value = Mode> {
    prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)]
}

/// Any action a text performs, with its arguments.
pub fn text_action() -> impl Strategy<Value = TextAction> {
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
        Just(TextAction::SelectAll),
        Just(TextAction::FindTyped),
        Just(TextAction::TillTyped),
        Just(TextAction::Revert),
    ]
}

/// Rust, with strings in it and the escapes that nest in them, as often as not broken, for the
/// highlights of a text to have something to nest.
pub fn code() -> impl Strategy<Value = String> {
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
pub fn tag() -> impl Strategy<Value = Tag> {
    prop::sample::select(vec![Tag::Keyword, Tag::String, Tag::Comment, Tag::Border])
}

/// What a language server finds wrong, as the tag of a severity, from the worst to the mildest.
pub fn diagnostic() -> impl Strategy<Value = Tag> {
    prop::sample::select(vec![
        Tag::DiagnosticError,
        Tag::DiagnosticWarning,
        Tag::DiagnosticInformation,
        Tag::DiagnosticHint,
    ])
}
