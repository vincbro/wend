//! Drives a text box with random calls and checks its invariants after each one (S-INVARIANTS).

use std::num::NonZeroUsize;

use proptest::{collection, prelude::*};
use unicode_segmentation::UnicodeSegmentation;

use super::{
    Direction, Motion, Selection, TextBox, annotations::AnnotationList, hover_box::HoverBox,
};
use crate::{
    buffer::Buffer,
    config::{Config, Target},
    diagnostics::Severity,
    frame::{Area, Rect},
    input::{
        Mode,
        action::TextBoxAction,
        key::{Key, KeyCode, Modifiers},
    },
    layout::Element,
};

/// One public call on a text box, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Perform(TextBoxAction),
    Resize(Rect),
    CursorPosition,
    Update(String),
    /// Stretches to draw as wrong, as starts and lengths that may be past the text.
    Mark(Vec<(usize, usize)>),
    LendHover,
    OpenBuffer(String),
    /// What `Motion::Match` looks for, and what a prompt searches from.
    Query(String, usize),
    Freeze(bool),
    /// Grows the box to its text, as the owner of one that is sized by it does.
    Grow(u16),
}

impl Call {
    fn run(self, view: &mut TextBox) {
        match self {
            Self::Perform(action) => view.perform(action),
            Self::Resize(rect) => view.resize(rect),
            Self::Freeze(is_frozen) => view.set_frozen(is_frozen),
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
            Self::CursorPosition => {
                view.cursor_position();
            }
            Self::LendHover => {
                let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
                view.lend_hover(&mut hover);
            }
            Self::Mark(marks) => {
                let mut list = AnnotationList::default();
                for (start, len) in marks {
                    let annotation = list.add(start..start + len, Severity::Error);
                    annotation.message.push_str("wrong");
                }
                view.set_annotations(&mut list);
            }
            Self::Update(text) => view.update(text.as_bytes()).unwrap(),
            Self::Query(query, from) => {
                view.set_query(&query);
                let origin = Selection::point(from.min(view.buffer().rope().byte_len()));
                view.find_from(&query, view.selection());
                // The origin may be inside a grapheme, which the selection snaps
                view.restore_selection(origin);
            }
            Self::OpenBuffer(text) => {
                view.open_buffer(Buffer::from(text.as_str()));
            }
        }
    }
}

/// Keys the default bindings start combos with, others they leave unbound, and the named keys.
pub(crate) fn key() -> impl Strategy<Value = Key> {
    let code = prop_oneof![
        4 => prop::sample::select(vec!['g', 'h', 'j', 'k', 'l', 'x', ' ', 'z']).prop_map(KeyCode::Char),
        1 => any::<char>().prop_map(KeyCode::Char),
        1 => Just(KeyCode::Enter),
        1 => Just(KeyCode::Esc),
        1 => Just(KeyCode::Backspace),
        1 => Just(KeyCode::Tab),
    ];
    (code, any::<bool>(), any::<bool>()).prop_map(|(code, control, alt)| Key {
        code,
        modifiers: Modifiers {
            alt,
            control,
            shift: false,
        },
    })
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

fn direction() -> impl Strategy<Value = Direction> {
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
        direction().prop_map(Motion::Match),
    ]
}

fn mode() -> impl Strategy<Value = Mode> {
    prop_oneof![Just(Mode::Normal), Just(Mode::Select), Just(Mode::Insert)]
}

/// Any action a text box performs, with its arguments.
pub(crate) fn text_box_action() -> impl Strategy<Value = TextBoxAction> {
    prop_oneof![
        motion().prop_map(TextBoxAction::Motion),
        mode().prop_map(TextBoxAction::Mode),
        any::<char>().prop_map(TextBoxAction::Insert),
        Just(TextBoxAction::Delete),
        Just(TextBoxAction::DeleteSelection),
        Just(TextBoxAction::OpenLine),
        Just(TextBoxAction::CollapseSelection),
        Just(TextBoxAction::CollapseStart),
        Just(TextBoxAction::CollapseEnd),
        Just(TextBoxAction::OpenLineAbove),
        Just(TextBoxAction::SelectRow),
        Just(TextBoxAction::Revert),
        Just(TextBoxAction::Find),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        8 => text_box_action().prop_map(Call::Perform),
        2 => rect().prop_map(Call::Resize),
        1 => Just(Call::CursorPosition),
        1 => any::<bool>().prop_map(Call::Freeze),
        1 => (0..12_u16).prop_map(Call::Grow),
        1 => text().prop_map(Call::Update),
        1 => collection::vec((0..80usize, 0..8usize), 0..4).prop_map(Call::Mark),
        1 => Just(Call::LendHover),
        1 => text().prop_map(Call::OpenBuffer),
        2 => (prop::sample::select(vec!["a", "b", "é", "ab", "漢", "A", " ", "word", ""]), 0..80usize)
            .prop_map(|(query, from)| Call::Query(query.to_owned(), from)),
    ]
}

/// Naive plain-`String` model of a `TextBox`'s text (TODO 19.3). Independently predicts the
/// exact resulting text after every edit, revert, update, open, line-limit, read-only, and
/// frozen transition, without sharing any rope or wrap logic with `TextBox`.
struct Model {
    text: String,
    clean: String,
    dirty: bool,
    line_limit: Option<usize>,
    read_only: bool,
    frozen: bool,
}

impl Model {
    fn new(initial: &str, line_limit: Option<usize>, read_only: bool) -> Self {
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

    fn open_buffer(&mut self, text: &str) {
        self.clean = text.to_owned();
        self.text = clip_lines(text, self.line_limit);
        self.dirty = self.text != self.clean;
    }

    fn update(&mut self, text: &str) {
        self.clean = text.to_owned();
        if !self.dirty {
            self.text = clip_lines(text, self.line_limit);
            self.dirty = self.text != self.clean;
        }
    }

    fn apply(&mut self, call: &Call, before_selection: Selection) {
        match call {
            Call::OpenBuffer(text) => self.open_buffer(text),
            Call::Update(text) => self.update(text),
            Call::Freeze(frozen) => self.frozen = *frozen,
            Call::Perform(action) if !self.frozen && !self.read_only => {
                self.perform(*action, before_selection);
            }
            Call::Perform(_)
            | Call::Resize(_)
            | Call::CursorPosition
            | Call::Mark(_)
            | Call::LendHover
            | Call::Query(..)
            | Call::Grow(_) => {}
        }
    }

    fn perform(&mut self, action: TextBoxAction, selection: Selection) {
        match action {
            TextBoxAction::Insert(c) => {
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
            TextBoxAction::Delete => {
                let to = selection.start();
                if to > 0 {
                    let from = prev_grapheme_start(&self.text, to);
                    self.replace_within_limit(from, to, "");
                }
            }
            TextBoxAction::DeleteSelection => {
                let from = selection.start();
                let to = next_grapheme_end(&self.text, selection.end());
                if from < to {
                    self.replace_within_limit(from, to, "");
                }
            }
            TextBoxAction::OpenLine => {
                let end = line_end(&self.text, selection.head());
                let opened = format!("\n{}", indent_after(&self.text, end));
                self.replace_within_limit(end, end, &opened);
            }
            TextBoxAction::OpenLineAbove => {
                let start = line_start(&self.text, selection.head());
                let opened = format!("{}\n", indent_of(&self.text, start));
                self.replace_within_limit(start, start, &opened);
            }
            TextBoxAction::Revert => {
                let clean = self.clean.clone();
                self.text = clip_lines(&clean, self.line_limit);
                self.dirty = self.text != self.clean;
            }
            TextBoxAction::Motion(_)
            | TextBoxAction::Mode(_)
            | TextBoxAction::CollapseSelection
            | TextBoxAction::CollapseStart
            | TextBoxAction::CollapseEnd
            | TextBoxAction::InsertTyped
            | TextBoxAction::Find
            | TextBoxAction::SelectRow => {}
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
        initial in text(),
        line_limit in prop::option::of(1..4usize),
        read_only in any::<bool>(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut view = TextBox::new(start, &Config::default(), Target::TextBox).unwrap();
        if let Some(limit) = line_limit {
            view.limit_lines(NonZeroUsize::new(limit).unwrap());
        }
        view.open_buffer(Buffer::from(initial.as_str()));
        view.set_read_only(read_only);
        view.check_invariants();

        let mut model = Model::new(&initial, line_limit, read_only);
        prop_assert_eq!(&view.buffer().rope().to_string(), &model.text);
        for call in calls {
            let before = view.selection();
            model.apply(&call, before);
            call.run(&mut view);
            view.check_invariants();
            prop_assert_eq!(
                &view.buffer().rope().to_string(),
                &model.text,
                "text box diverged from naive String model"
            );
        }
    }
}

#[test]
fn migrated_view_fuzz_regressions_hold() {
    // Saved shrink 1 from proptest-regressions/view/fuzz.txt
    let mut view = TextBox::new(
        Rect::new(0, 0, Area::new(0, 0)),
        &Config::default(),
        Target::TextBox,
    )
    .unwrap();
    view.resize(Rect::new(0, 0, Area::new(1, 1)));
    view.check_invariants();

    // Saved shrink 2 from proptest-regressions/view/fuzz.txt
    let mut view = TextBox::new(
        Rect::new(0, 0, Area::new(0, 0)),
        &Config::default(),
        Target::TextBox,
    )
    .unwrap();
    view.open_buffer(Buffer::from(
        "éa line long enough to wrap around a narrow view, more than oncee\u{301}👨\u{200d}👩\u{200d}👧\na line long enough to wrap around a narrow view, more than once\r\n",
    ));
    view.resize(Rect::new(0, 0, Area::new(71, 1)));
    view.perform(TextBoxAction::SelectRow);
    view.perform(TextBoxAction::Motion(Motion::Word(Direction::Backward)));
    view.check_invariants();

    // Saved shrink 3 from proptest-regressions/view/fuzz.txt
    let mut view = TextBox::new(
        Rect::new(0, 0, Area::new(0, 0)),
        &Config::default(),
        Target::TextBox,
    )
    .unwrap();
    view.open_buffer(Buffer::from("a\n\n\na\na漢"));
    view.perform(TextBoxAction::Insert('¡'));
    view.perform(TextBoxAction::Insert('\u{3fffe}'));
    view.resize(Rect::new(0, 0, Area::new(1, 11)));
    view.perform(TextBoxAction::Motion(Motion::Page(Direction::Forward)));
    view.check_invariants();
}
