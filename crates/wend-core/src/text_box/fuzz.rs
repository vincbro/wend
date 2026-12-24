//! Drives a text box with random calls and checks its invariants after each one (S-INVARIANTS),
//! with the text checked against the model of the text's own fuzz test.

use std::{mem, num::NonZeroUsize};

use proptest::{collection, prelude::*};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Frame, Rect},
    testing,
};
use wend_text::{
    TextAction,
    buffer::{Buffer, Change, Changes},
    text::{
        Paint, PaintSource, Selection, TextSettings, testing as text_testing,
        testing::{PaintModel, TextModel},
    },
};

use super::{TextBox, annotations::AnnotationList, hover_box::HoverBox};
use crate::{
    config::{Config, Level, Target},
    diagnostics::Severity,
    input::{
        action::TextBoxAction,
        key::{Key, KeyCode, Modifiers},
    },
    probe,
};

/// One public call on a text box, with its arguments.
#[derive(Debug, Clone)]
enum Call {
    Perform(TextBoxAction),
    Resize(Rect),
    CursorPosition,
    /// Draws the box, which lays it out and draws what the owner and the prompt put over it.
    Draw,
    Update(String),
    /// What is said to be wrong, as starts, lengths and severities, the stretches possibly past
    /// the text.
    Mark(Vec<(usize, usize, Severity)>),
    /// Says again what is wrong, as the editor does when its diagnostics changed: the ranges the
    /// diagnostics hold, which followed the edits of the text since they were said.
    Annotate,
    /// Lends the box next to the cursor, and brings it up to date.
    LendHover,
    EndHover,
    HoverOff(bool),
    /// Settings that show the annotations as bad as `Level` says and worse, as a new config does.
    Diagnostics(Level),
    OpenBuffer(String),
    /// What a match action looks for, and what a prompt searches from.
    Query(String, usize),
    Freeze(bool),
    /// A key for the prompt, sent only while it is open, so it never reaches the text.
    PromptKey(Key),
    /// Settings that change the scroll margin, as a new config does while a prompt is open.
    Margin(usize),
    /// Gives the text new settings for its tab width and margin, as its owner can through
    /// `text_mut`.
    Settings(usize, usize),
    /// Grows the box to its text, as the owner of one that is sized by it does.
    Grow(u16),
}

impl Call {
    fn run(self, view: &mut TextBox, model: &Model) {
        match self {
            Self::Perform(action) => {
                let is_frozen = view.text().is_frozen();
                view.perform(action);
                // An action is for the text, so a box lent for what is said of it is taken back
                // by it, unless a frozen box ignored it
                if !is_frozen {
                    let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
                    assert!(
                        !view.refresh_hover(&mut hover),
                        "{action:?} ends the loan of the box next to the cursor"
                    );
                }
            }
            Self::Resize(rect) => view.text_mut().resize(rect),
            Self::Freeze(is_frozen) => view.set_frozen(is_frozen),
            Self::PromptKey(key) => {
                if view.is_finding() {
                    view.key_press(key, &mut vec![]);
                }
            }
            Self::Margin(margin) => {
                let mut config = Config::default();
                config.scroll.margin = margin;
                view.set_config(&config).unwrap();
                assert_eq!(
                    view.text().settings(),
                    TextSettings::from(&config),
                    "a config reaches the text"
                );
            }
            Self::Settings(tab_width, margin) => {
                let settings = TextSettings {
                    tab_width: NonZeroUsize::new(tab_width).unwrap(),
                    scroll_margin: margin,
                };
                view.text_mut().set_settings(settings);
                assert_eq!(view.text().settings(), settings);
            }
            Self::Diagnostics(level) => {
                let mut config = Config::default();
                config.diagnostics.underline = level;
                config.diagnostics.hover = level;
                view.set_config(&config).unwrap();
            }
            Self::EndHover => view.end_hover(),
            Self::HoverOff(is_off) => view.set_hover_off(is_off),
            Self::Grow(max) => {
                view.text_mut().set_growable();
                let rect = view.text().rect();
                let rows = view.rows(rect.area.cols, max);
                assert!(rows <= max, "never more than asked for");
                view.text_mut().resize(Rect::new(
                    rect.col,
                    rect.row,
                    Area::new(rect.area.cols, rows),
                ));
            }
            Self::CursorPosition => {
                view.text_mut().cursor_position();
            }
            Self::Draw => {
                let rect = view.text().rect();
                let mut frame = Frame::new(rect.area, None);
                view.render(rect, &mut Canvas::root(&mut frame, &probe::theme()));
                assert!(
                    !view.is_dirty(),
                    "drawing the box takes back what was dirty"
                );
            }
            Self::LendHover => {
                let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
                let is_lent = view.lend_hover(&mut hover);
                assert_eq!(
                    view.refresh_hover(&mut hover),
                    is_lent,
                    "what is lent is still to be shown right after, or it was never lent"
                );
                hover.check_invariants();
            }
            Self::Mark(marks) => view.set_annotations(&mut list_of(&marks)),
            Self::Annotate => view.set_annotations(&mut list_of(&model.annotations)),
            Self::Update(text) => view.update(text.as_bytes()).unwrap(),
            Self::Query(query, from) => {
                view.set_query(&query);
                let origin = Selection::point(from.min(view.text().buffer().rope().byte_len()));
                let selection = view.text().selection();
                view.find_from(&query, selection);
                // The origin may be inside a grapheme, which the selection snaps
                view.text_mut().restore_selection(origin);
            }
            Self::OpenBuffer(text) => {
                view.open_buffer(Buffer::from(text.as_str()));
            }
        }
    }
}

/// The list of annotations `marks` say, as starts, lengths and severities.
fn list_of(marks: &[(usize, usize, Severity)]) -> AnnotationList {
    let mut list = AnnotationList::default();
    for &(start, len, severity) in marks {
        let annotation = list.add(start..start + len, severity);
        annotation.message.push_str("wrong");
    }
    list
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

/// Any action a text box performs, with its arguments.
pub(crate) fn text_box_action() -> impl Strategy<Value = TextBoxAction> {
    prop_oneof![
        12 => text_testing::text_action().prop_map(TextBoxAction::Text),
        1 => text_testing::direction().prop_map(TextBoxAction::Match),
        1 => Just(TextBoxAction::Find),
    ]
}

fn level() -> impl Strategy<Value = Level> {
    prop_oneof![
        Just(Level::Error),
        Just(Level::Warning),
        Just(Level::Info),
        Just(Level::Hint),
        Just(Level::Off),
    ]
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        8 => text_box_action().prop_map(Call::Perform),
        2 => testing::rect().prop_map(Call::Resize),
        1 => Just(Call::CursorPosition),
        2 => Just(Call::Draw),
        3 => key().prop_map(Call::PromptKey),
        1 => (0..12usize).prop_map(Call::Margin),
        1 => (1..9usize, 0..12usize).prop_map(|(tab_width, margin)| Call::Settings(tab_width, margin)),
        1 => any::<bool>().prop_map(Call::Freeze),
        1 => (0..12_u16).prop_map(Call::Grow),
        1 => testing::text().prop_map(Call::Update),
        2 => collection::vec((0..80usize, 0..8usize, severity()), 0..4).prop_map(Call::Mark),
        2 => Just(Call::Annotate),
        1 => Just(Call::LendHover),
        1 => Just(Call::EndHover),
        1 => any::<bool>().prop_map(Call::HoverOff),
        1 => level().prop_map(Call::Diagnostics),
        1 => testing::text().prop_map(Call::OpenBuffer),
        2 => (prop::sample::select(vec!["a", "b", "é", "ab", "漢", "A", " ", "word", ""]), 0..80usize)
            .prop_map(|(query, from)| Call::Query(query.to_owned(), from)),
    ]
}

/// What the text box should hold: the model of its text, and of what is said to be wrong with
/// it, without sharing any logic with `TextBox`.
struct Model {
    text: TextModel,
    /// What was last said to be wrong, as starts, lengths and severities.
    annotations: Vec<(usize, usize, Severity)>,
    /// Where what was said is now, as the owner's own ranges follow the edits of the text: a
    /// start goes where a typed or replaced position does, an end stays where text is typed at it
    /// and goes back to the start of what was replaced over it. What the editor says again.
    store: Vec<(usize, usize, Severity)>,
    /// The least severe the settings underline.
    underline: Level,
    is_frozen: bool,
    /// Whether the last call made the text underline what the annotations say again.
    is_repainted: bool,
    /// What each byte is underlined as: what the annotations said when they were last shown, and
    /// then whatever the text did to its bytes since.
    underlined: PaintModel,
}

impl Model {
    fn new(initial: &str, line_limit: Option<usize>, read_only: bool) -> Self {
        Self {
            text: TextModel::new(initial, line_limit, read_only),
            annotations: vec![],
            store: vec![],
            underline: Config::default().diagnostics.underline,
            is_frozen: false,
            is_repainted: false,
            underlined: PaintModel::new(initial.len()),
        }
    }

    fn apply(&mut self, call: &Call, before_selection: Selection) {
        // The text underlines again what it is told of after a new text, after a new config,
        // and whenever it is told something. A text that is not replaced keeps the underlines it
        // has moved along with its edits (an update that is of what it has, or of a box with
        // edits, and a revert that leaves the text as it is), which is set below.
        self.is_repainted = match call {
            Call::OpenBuffer(_)
            | Call::Mark(_)
            | Call::Annotate
            | Call::Diagnostics(_)
            | Call::Margin(_) => true,
            // An update and a revert are set below, once it is known whether they replace the text
            Call::Update(_)
            | Call::Perform(_)
            | Call::Resize(_)
            | Call::CursorPosition
            | Call::Draw
            | Call::PromptKey(_)
            | Call::LendHover
            | Call::EndHover
            | Call::HoverOff(_)
            | Call::Query(..)
            | Call::Freeze(_)
            | Call::Settings(..)
            | Call::Grow(_) => false,
        };
        match call {
            Call::OpenBuffer(text) => self.text.open_buffer(text),
            Call::Update(text) => {
                self.is_repainted = self.text.replaces_on_update(text);
                self.text.update(text);
            }
            Call::Freeze(frozen) => {
                self.is_frozen = *frozen;
                self.text.set_frozen(*frozen);
            }
            Call::Mark(annotations) => {
                self.annotations.clone_from(annotations);
                self.store.clone_from(annotations);
            }
            Call::Annotate => self.annotations.clone_from(&self.store),
            Call::Diagnostics(level) => self.underline = *level,
            // A config that says nothing of the annotations has the default underlines
            Call::Margin(_) => self.underline = Config::default().diagnostics.underline,
            Call::Perform(TextBoxAction::Text(action)) => {
                if matches!(action, TextAction::Revert) {
                    self.is_repainted = !self.is_frozen && self.text.replaces_on_revert();
                }
                self.text.perform(*action, before_selection);
            }
            Call::Perform(TextBoxAction::Match(_) | TextBoxAction::Find)
            | Call::Resize(_)
            | Call::CursorPosition
            | Call::Draw
            | Call::PromptKey(_)
            | Call::LendHover
            | Call::EndHover
            | Call::HoverOff(_)
            | Call::Query(..)
            | Call::Settings(..)
            | Call::Grow(_) => {}
        }
    }

    /// Takes in what became of the text in the call that `apply` was told of.
    fn follow(&mut self, changes: &Changes) {
        let len = self.text.text().len();
        if let Changes::Edits(edits) = changes {
            for edit in edits {
                self.store = self
                    .store
                    .iter()
                    .map(|&(start, len, severity)| follow_range(edit, start, len, severity))
                    .collect();
            }
        }
        if mem::take(&mut self.is_repainted) {
            let shown: Vec<_> = self
                .annotations
                .iter()
                .copied()
                .filter(|(_, _, severity)| self.underline.shows(*severity))
                .collect();
            self.underlined = PaintModel::of_lowest(&problems_of(&shown), len);
        } else {
            self.underlined.follow(changes, len);
        }
    }
}

/// Where the range `start..start + len` is after `edit`, worked out from the bytes it took away
/// and the ones it put in, the way the diagnostics follow an edit: a start that is in what was
/// taken away goes to the end of what replaced it, and an end that is in it goes back to where
/// that began.
fn follow_range(
    edit: &Change,
    start: usize,
    len: usize,
    severity: Severity,
) -> (usize, usize, Severity) {
    let (at, removed, inserted) = (
        edit.removed().start,
        edit.removed().len(),
        edit.inserted_len(),
    );
    let end = start + len;
    let new_start = if start < at {
        start
    } else if start < at + removed {
        at + inserted
    } else {
        start - removed + inserted
    };
    let new_end = if end <= at {
        end
    } else if end < at + removed {
        at
    } else {
        end - removed + inserted
    };
    (new_start, new_end.max(new_start) - new_start, severity)
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in testing::rect(),
        initial in testing::text(),
        line_limit in prop::option::of(1..4usize),
        read_only in any::<bool>(),
        searchable in any::<bool>(),
        calls in collection::vec(call(), 0..40),
    ) {
        let mut view = TextBox::new(start, &Config::default(), Target::TextBox).unwrap();
        if let Some(limit) = line_limit {
            view.text_mut().limit_lines(NonZeroUsize::new(limit).unwrap());
        }
        view.open_buffer(Buffer::from(initial.as_str()));
        view.text_mut().set_read_only(read_only);
        view.set_searchable(searchable);
        view.check_invariants();

        let mut model = Model::new(&initial, line_limit, read_only);
        prop_assert_eq!(&view.text().buffer().rope().to_string(), model.text.text());
        for call in calls {
            let before = view.text().selection();
            model.apply(&call, before);
            call.run(&mut view, &model);
            view.check_invariants();
            prop_assert_eq!(
                &view.text().buffer().rope().to_string(),
                model.text.text(),
                "text box diverged from naive String model"
            );
            let changes = view.text_mut().take_changes();
            model.follow(&changes);
            prop_assert_eq!(
                &PaintModel::of(
                    text_testing::paints_of(view.text(), PaintSource::Problems),
                    model.text.text().len()
                ),
                &model.underlined,
                "the underlines diverged from what the annotations and the settings say"
            );
        }
    }
}

fn severity() -> impl Strategy<Value = Severity> {
    prop_oneof![
        Just(Severity::Error),
        Just(Severity::Warning),
        Just(Severity::Information),
        Just(Severity::Hint),
    ]
}

/// The problems `problems` say as paints in the order they start, each at least a byte wide, that
/// may overlap.
fn problems_of(problems: &[(usize, usize, Severity)]) -> Vec<Paint> {
    let tagged: Vec<_> = problems
        .iter()
        .map(|&(start, len, severity)| (start, len, severity.tag()))
        .collect();
    text_testing::problems_of(&tagged)
}
