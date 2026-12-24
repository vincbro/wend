//! Reusable modal question widget shared by the Harness and Inbox overlays.
//!
//! Supports single-choice options, multi-choice checkboxes, free-text replies, or any combination
//! of options + free text, built directly on `wend-core`'s `TextBox` and Markdown renderer.

use std::num::NonZeroUsize;

use wend_harness::InboxItem;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::divider;

use super::Result;
use crate::{
    config::{Config, Target},
    input::{
        action::Action,
        key::{Key, KeyCode},
    },
    markdown,
    text_box::{StyledText, TextBox},
};

const MAX_HEADER_ROWS: u16 = 6;

/// What a caller passes into [`QuestionForm`] to ask the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Question {
    pub(crate) from: Box<str>,
    pub(crate) prompt: Box<str>,
    pub(crate) options: Box<[Box<str>]>,
    pub(crate) multi: bool,
    pub(crate) free_text: bool,
}

impl Question {
    pub(crate) fn from_inbox_item(item: &InboxItem) -> Self {
        Self {
            from: item.from.clone(),
            prompt: item.question.clone(),
            options: item.options.clone(),
            multi: item.multi,
            free_text: item.free_text || item.options.is_empty(),
        }
    }
}

/// The user's submitted answer from [`QuestionForm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct QuestionAnswer {
    pub(crate) selected: Box<[usize]>,
    pub(crate) text: Option<Box<str>>,
}

/// Outcome of feeding one key press to [`QuestionForm`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum QuestionOutcome {
    Pending(Handled),
    Submitted(QuestionAnswer),
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Focus {
    Options,
    FreeText,
}

/// Reusable `TextBox`-backed question form supporting selectable options and/or free-text input.
///
/// Invariants:
/// - `header` and `options_list` are always read-only and never in insert mode.
/// - When the active question has no options, focus is always `FreeText`.
/// - When the active question disallows `free_text`, focus is always `Options` and `editor` is
///   read-only and never in insert mode.
#[derive(Debug)]
pub(crate) struct QuestionForm {
    header: TextBox,
    options_list: TextBox,
    editor: TextBox,
    question: Option<Question>,
    selected: Vec<bool>,
    focus: Focus,
}

impl QuestionForm {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut header = TextBox::new(empty, config, Target::TextBox)?;
        header.text_mut().set_read_only(true);
        header.set_frozen(true);
        header.text_mut().set_growable();

        let mut options_list = TextBox::new(empty, config, Target::TextBox)?;
        let text = options_list.text_mut();
        text.set_read_only(true);
        text.set_growable();

        let mut editor = TextBox::new(empty, config, Target::TextBox)?;
        let text = editor.text_mut();
        text.limit_lines(NonZeroUsize::MIN);
        text.set_growable();
        text.set_read_only(true);
        editor.set_frozen(true);

        let form = Self {
            header,
            options_list,
            editor,
            question: None,
            selected: Vec::new(),
            focus: Focus::Options,
        };
        form.check_invariants();
        Ok(form)
    }

    pub(crate) fn open(&mut self, mut question: Question) {
        if question.options.is_empty() {
            question.free_text = true;
        }
        let mut header_styled = StyledText::new();
        if !question.from.trim().is_empty() {
            header_styled.push_styled(&format!("[{}] ", question.from), Tag::Info);
        }
        markdown::render(question.prompt.trim(), &mut header_styled);
        header_styled.apply(&mut self.header);

        self.selected = vec![false; question.options.len()];
        let has_options = !question.options.is_empty();
        let allow_free_text = question.free_text;
        self.question = Some(question);
        self.rebuild_options();

        drop(self.editor.open_buffer(Buffer::new()));
        if has_options {
            self.focus = Focus::Options;
            self.options_list.set_frozen(false);
            self.editor.set_frozen(true);
            let text = self.editor.text_mut();
            text.set_read_only(!allow_free_text);
            text.set_mode(Mode::Normal);
            if allow_free_text {
                drop(
                    self.editor
                        .open_buffer(Buffer::from("Tab or i to type a note...")),
                );
            }
        } else {
            self.focus = Focus::FreeText;
            self.options_list.set_frozen(true);
            self.editor.set_frozen(false);
            let text = self.editor.text_mut();
            text.set_read_only(false);
            text.set_mode(Mode::Insert);
        }
        self.check_invariants();
    }

    pub(crate) fn clear(&mut self) {
        self.question = None;
        self.selected.clear();
        self.focus = Focus::Options;
        self.options_list.set_frozen(true);
        self.editor.set_frozen(true);
        let text = self.editor.text_mut();
        text.set_read_only(true);
        text.set_mode(Mode::Normal);
        self.check_invariants();
    }

    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.header.set_config(config)?;
        self.options_list.set_config(config)?;
        self.editor.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    #[must_use]
    pub(crate) fn footer_hint(&self) -> &'static str {
        let Some(question) = &self.question else {
            return "Esc close";
        };
        match (
            !question.options.is_empty(),
            question.multi,
            question.free_text,
        ) {
            (true, true, true) => "Space toggle · Tab/i note · Enter submit · Esc back",
            (true, false, true) => "j/k pick · Tab/i reply · Enter submit · Esc back",
            (true, true, false) => "Space toggle · Enter submit · Esc back",
            (true, false, false) => "j/k pick · Enter submit · Esc back",
            (false, _, _) => "Enter submit · Esc back",
        }
    }

    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> QuestionOutcome {
        let Some(question) = &self.question else {
            return QuestionOutcome::Cancelled;
        };
        let has_options = !question.options.is_empty();
        let allow_free_text = question.free_text;

        if key.code == KeyCode::Tab
            && !key.modifiers.control
            && !key.modifiers.alt
            && has_options
            && allow_free_text
        {
            match self.focus {
                Focus::Options => self.focus_free_text(),
                Focus::FreeText => self.focus_options(),
            }
            self.check_invariants();
            return QuestionOutcome::Pending(Handled::Consumed);
        }

        let outcome = match self.focus {
            Focus::Options => self.key_press_options(key, requests),
            Focus::FreeText => self.key_press_free_text(key, requests, has_options),
        };
        self.check_invariants();
        outcome
    }

    fn key_press_options(&mut self, key: Key, requests: &mut Vec<Action>) -> QuestionOutcome {
        let Some(question) = &self.question else {
            return QuestionOutcome::Cancelled;
        };
        let allow_free_text = question.free_text;
        let is_multi = question.multi;
        // A key that a combo is waiting for is the list's, whatever it does here by itself
        let is_own_key = !self.options_list.is_combo_pending();
        if is_own_key && key == Key::new(KeyCode::Esc) {
            return QuestionOutcome::Cancelled;
        }
        if is_own_key && key == Key::new(KeyCode::Char('i')) && allow_free_text {
            self.focus_free_text();
            return QuestionOutcome::Pending(Handled::Consumed);
        }
        if is_own_key && key == Key::new(KeyCode::Char(' ')) {
            let line = self.options_list.text().head_line();
            self.toggle_option(line, is_multi);
            return QuestionOutcome::Pending(Handled::Consumed);
        }
        if key.code == KeyCode::Enter && !key.modifiers.control && !key.modifiers.alt {
            return self.submit_from_options();
        }
        let handled = self.options_list.key_press(key, requests);
        if self.options_list.text().mode() == Mode::Insert {
            self.options_list.text_mut().set_mode(Mode::Normal);
        }
        QuestionOutcome::Pending(handled)
    }

    fn key_press_free_text(
        &mut self,
        key: Key,
        requests: &mut Vec<Action>,
        has_options: bool,
    ) -> QuestionOutcome {
        if key == Key::new(KeyCode::Esc)
            && self.editor.text().mode() == Mode::Normal
            && !self.editor.is_combo_pending()
        {
            if has_options {
                self.focus_options();
                return QuestionOutcome::Pending(Handled::Consumed);
            }
            return QuestionOutcome::Cancelled;
        }
        if key.code == KeyCode::Enter && !key.modifiers.control && !key.modifiers.alt {
            return self.submit_from_free_text();
        }
        let handled = self.editor.key_press(key, requests);
        QuestionOutcome::Pending(handled)
    }

    fn focus_free_text(&mut self) {
        if self.editor.text().buffer().rope() == "Tab or i to type a note..." {
            drop(self.editor.open_buffer(Buffer::new()));
        }
        self.focus = Focus::FreeText;
        self.options_list.set_frozen(true);
        self.editor.set_frozen(false);
        let text = self.editor.text_mut();
        text.set_read_only(false);
        text.set_mode(Mode::Insert);
    }

    fn focus_options(&mut self) {
        self.focus = Focus::Options;
        self.editor.text_mut().set_mode(Mode::Normal);
        self.editor.set_frozen(true);
        self.options_list.set_frozen(false);
    }

    fn toggle_option(&mut self, index: usize, is_multi: bool) {
        let Some(slot) = self.selected.get_mut(index) else {
            return;
        };
        if is_multi {
            *slot = !*slot;
        } else {
            let next = !*slot;
            self.selected.fill(false);
            if let Some(slot) = self.selected.get_mut(index) {
                *slot = next;
            }
        }
        self.rebuild_options();
        self.options_list.text_mut().go_to_line(index + 1);
    }

    fn submit_from_options(&self) -> QuestionOutcome {
        let mut chosen = self.selected_indices();
        let text = self.free_text_value();
        if chosen.is_empty() && text.is_none() {
            let line = self.options_list.text().head_line();
            if line < self.selected.len() {
                chosen.push(line);
            }
        }
        if chosen.is_empty() && text.is_none() {
            return QuestionOutcome::Pending(Handled::Consumed);
        }
        QuestionOutcome::Submitted(QuestionAnswer {
            selected: chosen.into_boxed_slice(),
            text,
        })
    }

    fn submit_from_free_text(&self) -> QuestionOutcome {
        let chosen = self.selected_indices();
        let text = self.free_text_value();
        if chosen.is_empty() && text.is_none() {
            return QuestionOutcome::Pending(Handled::Consumed);
        }
        QuestionOutcome::Submitted(QuestionAnswer {
            selected: chosen.into_boxed_slice(),
            text,
        })
    }

    fn selected_indices(&self) -> Vec<usize> {
        self.selected
            .iter()
            .enumerate()
            .filter_map(|(index, &picked)| picked.then_some(index))
            .collect()
    }

    fn free_text_value(&self) -> Option<Box<str>> {
        let question = self.question.as_ref()?;
        if !question.free_text {
            return None;
        }
        let raw = self.editor.text().buffer().rope().to_string();
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed == "Tab or i to type a note..." {
            None
        } else {
            Some(trimmed.into())
        }
    }

    fn rebuild_options(&mut self) {
        let mut styled = StyledText::new();
        let Some(question) = &self.question else {
            styled.apply(&mut self.options_list);
            return;
        };
        for (index, label) in question.options.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            let picked = self.selected.get(index).copied().unwrap_or(false);
            let (marker, color) = match (question.multi, picked) {
                (true, true) => ("[x] ", Tag::DiffAdded),
                (true, false) => ("[ ] ", Tag::LineNumber),
                (false, true) => ("● ", Tag::DiffAdded),
                (false, false) => ("○ ", Tag::LineNumber),
            };
            styled.push_styled(marker, color);
            let label_color = if picked { Tag::Info } else { Tag::Plain };
            styled.push_styled(label, label_color);
        }
        styled.apply(&mut self.options_list);
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.header.check_invariants();
        self.options_list.check_invariants();
        self.editor.check_invariants();
        assert!(
            self.header.text().is_read_only(),
            "question header is read-only"
        );
        assert!(
            self.options_list.text().is_read_only(),
            "question options list is read-only"
        );
        assert!(
            self.header.text().mode() != Mode::Insert
                && self.options_list.text().mode() != Mode::Insert,
            "read-only question boxes never enter insert mode"
        );
        if let Some(question) = &self.question {
            if question.options.is_empty() {
                assert_eq!(
                    self.focus,
                    Focus::FreeText,
                    "free-text-only question focuses the editor"
                );
            }
            if !question.free_text {
                assert_eq!(
                    self.focus,
                    Focus::Options,
                    "options-only question never focuses the editor"
                );
                assert!(
                    self.editor.text().is_read_only(),
                    "editor stays read-only when free_text is disabled"
                );
                assert!(
                    self.editor.text().mode() != Mode::Insert,
                    "editor never enters insert mode when free_text is disabled"
                );
            }
        }
    }
}

impl Element for QuestionForm {
    fn is_dirty(&self) -> bool {
        self.header.is_dirty() || self.options_list.is_dirty() || self.editor.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let has_options = self
            .question
            .as_ref()
            .is_some_and(|question| !question.options.is_empty());
        let has_free_text = self
            .question
            .as_ref()
            .is_some_and(|question| question.free_text);

        let editor_budget = if has_free_text { 2 } else { 0 };
        let header_max = max
            .saturating_sub(editor_budget + if has_options { 2 } else { 0 })
            .clamp(1, MAX_HEADER_ROWS);
        let header_rows = self.header.rows(cols, header_max).max(1);
        let options_rows = if has_options {
            let budget = max.saturating_sub(header_rows + 1 + editor_budget).max(1);
            1 + self.options_list.rows(cols, budget).max(1)
        } else {
            0
        };
        header_rows
            .saturating_add(options_rows)
            .saturating_add(editor_budget)
            .min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let has_options = self
            .question
            .as_ref()
            .is_some_and(|question| !question.options.is_empty());
        let has_free_text = self
            .question
            .as_ref()
            .is_some_and(|question| question.free_text);

        let (top_area, editor_area) = if has_free_text {
            let (above, below) = rect.split_bottom(2);
            (above, Some(below))
        } else {
            (rect, None)
        };

        if has_options {
            let max_header = top_area
                .area
                .rows
                .saturating_sub(2)
                .clamp(1, MAX_HEADER_ROWS);
            let header_rows = self.header.rows(top_area.area.cols, max_header).max(1);
            let (header_rect, below_header) = top_area.split_top(header_rows);
            let (div, options_rect) = below_header.split_top(1);
            canvas.child(&mut self.header, header_rect);
            divider::draw(div, canvas);
            canvas.child(&mut self.options_list, options_rect);
        } else {
            canvas.child(&mut self.header, top_area);
        }

        if let Some(below) = editor_area {
            let (div, input_rect) = below.split_top(1);
            divider::draw(div, canvas);
            canvas.child(&mut self.editor, input_rect);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_choice_enter_picks_cursor_option_immediately() {
        let config = Config::default();
        let mut form = QuestionForm::new(&config).unwrap();
        form.open(Question {
            from: "worker:t1".into(),
            prompt: "Pick one".into(),
            options: ["Alpha".into(), "Beta".into()].into(),
            multi: false,
            free_text: true,
        });
        form.options_list
            .text_mut()
            .resize(Rect::new(0, 0, Area::new(60, 4)));

        let mut requests = Vec::new();
        assert!(matches!(
            form.key_press(Key::new(KeyCode::Char('j')), &mut requests),
            QuestionOutcome::Pending(_)
        ));
        assert_eq!(
            form.key_press(Key::new(KeyCode::Enter), &mut requests),
            QuestionOutcome::Submitted(QuestionAnswer {
                selected: [1].into(),
                text: None,
            })
        );
    }

    #[test]
    fn multi_choice_toggles_multiple_and_combines_with_free_text() {
        let config = Config::default();
        let mut form = QuestionForm::new(&config).unwrap();
        form.open(Question {
            from: "orchestra".into(),
            prompt: "Which crates?".into(),
            options: ["core".into(), "cli".into(), "harness".into()].into(),
            multi: true,
            free_text: true,
        });
        form.options_list
            .text_mut()
            .resize(Rect::new(0, 0, Area::new(60, 6)));

        let mut requests = Vec::new();
        drop(form.key_press(Key::new(KeyCode::Char(' ')), &mut requests));
        drop(form.key_press(Key::new(KeyCode::Char('j')), &mut requests));
        drop(form.key_press(Key::new(KeyCode::Char('j')), &mut requests));
        drop(form.key_press(Key::new(KeyCode::Char(' ')), &mut requests));
        drop(form.key_press(Key::new(KeyCode::Tab), &mut requests));
        for c in "plus docs".chars() {
            drop(form.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        assert_eq!(
            form.key_press(Key::new(KeyCode::Enter), &mut requests),
            QuestionOutcome::Submitted(QuestionAnswer {
                selected: [0, 2].into(),
                text: Some("plus docs".into()),
            })
        );
    }

    #[test]
    fn free_text_only_starts_in_insert_mode_and_submits() {
        let config = Config::default();
        let mut form = QuestionForm::new(&config).unwrap();
        form.open(Question {
            from: "orchestra".into(),
            prompt: "What should the branch be called?".into(),
            options: Box::default(),
            multi: false,
            free_text: true,
        });

        let mut requests = Vec::new();
        for c in "feat/inbox".chars() {
            drop(form.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        assert_eq!(
            form.key_press(Key::new(KeyCode::Enter), &mut requests),
            QuestionOutcome::Submitted(QuestionAnswer {
                selected: Box::default(),
                text: Some("feat/inbox".into()),
            })
        );
    }

    #[test]
    fn the_second_key_of_a_combo_is_not_the_forms() {
        let config = Config::default();
        let mut form = QuestionForm::new(&config).unwrap();
        form.open(Question {
            from: "orchestra".into(),
            prompt: "Which crates?".into(),
            options: ["core".into(), "cli".into()].into(),
            multi: true,
            free_text: true,
        });
        let mut requests = Vec::new();
        let mut press =
            |form: &mut QuestionForm, code: KeyCode| form.key_press(Key::new(code), &mut requests);

        drop(press(&mut form, KeyCode::Char('f')));
        drop(press(&mut form, KeyCode::Char('i')));
        assert_eq!(form.focus, Focus::Options, "`fi` went to the note");
        drop(press(&mut form, KeyCode::Char('t')));
        drop(press(&mut form, KeyCode::Char(' ')));
        assert_eq!(form.selected, [false, false], "`t<space>` picked");
        drop(press(&mut form, KeyCode::Char('g')));
        assert!(
            matches!(press(&mut form, KeyCode::Esc), QuestionOutcome::Pending(_)),
            "`g<esc>` cancelled the question"
        );

        drop(press(&mut form, KeyCode::Tab));
        drop(press(&mut form, KeyCode::Esc));
        drop(press(&mut form, KeyCode::Char('g')));
        drop(press(&mut form, KeyCode::Esc));
        assert_eq!(form.focus, Focus::FreeText, "`g<esc>` left the note");
    }
}
