use wend_harness::{InboxItem, InboxStatus};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::Mode;
use wend_ui::Handled;
use wend_widgets::window::{Fitted, Shape};

use super::{
    Overlay, Result,
    question::{Question, QuestionForm, QuestionOutcome},
};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, InboxAction, OverlayAction, OverlayKind},
        key::Key,
    },
    output::{HarnessOutput, Output},
    text_box::{StyledText, TextBox},
};

const WIDTH: u8 = 85;
const MAX_HEIGHT: u16 = 22;

#[derive(Debug, Clone, PartialEq, Eq)]
enum View {
    List,
    Question {
        item_id: Box<str>,
        opened_directly: bool,
    },
}

/// Floating overlay listing escalated user inbox questions (`<leader>i`) and hosting the shared
/// [`QuestionForm`] when answering an item (either picked from the list or auto-popped in
/// `Surface::Harness`).
///
/// After every public call `list` is read-only and never in insert mode. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct InboxOverlay {
    list: TextBox,
    form: QuestionForm,
    items: Box<[InboxItem]>,
    view: View,
    answer: Option<Output>,
}

impl InboxOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut list = TextBox::new(empty, config, Target::Overlay(OverlayKind::Inbox))?;
        list.text_mut().set_read_only(true);
        list.set_searchable(true);
        list.text_mut().set_growable();

        let form = QuestionForm::new(config)?;
        let mut overlay = Self {
            list,
            form,
            items: Box::default(),
            view: View::List,
            answer: None,
        };
        overlay.rebuild_text();
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open(&mut self, items: &[InboxItem]) {
        self.items = Box::from(items);
        self.view = View::List;
        self.form.clear();
        self.answer = None;
        self.rebuild_text();
        self.check_invariants();
    }

    /// Opens the overlay directly onto `item_id`'s [`QuestionForm`] (used for Harness auto-popup).
    /// Falls back to the list view if `item_id` is not found or is no longer open.
    pub(crate) fn open_question(&mut self, items: &[InboxItem], item_id: &str) {
        self.items = Box::from(items);
        self.answer = None;
        self.rebuild_text();
        if let Some(item) = self
            .items
            .iter()
            .find(|entry| &*entry.id == item_id && entry.status == InboxStatus::Open)
            .cloned()
        {
            self.form.open(Question::from_inbox_item(&item));
            self.view = View::Question {
                item_id: item.id,
                opened_directly: true,
            };
        } else {
            self.view = View::List;
            self.form.clear();
        }
        self.check_invariants();
    }

    pub(crate) fn refresh(&mut self, items: &[InboxItem]) {
        self.items = Box::from(items);
        if let View::Question { item_id, .. } = &self.view {
            let still_open = self
                .items
                .iter()
                .any(|entry| entry.id == *item_id && entry.status == InboxStatus::Open);
            if !still_open {
                self.view = View::List;
                self.form.clear();
            }
        }
        self.rebuild_text();
        self.check_invariants();
    }

    fn rebuild_text(&mut self) {
        let mut styled = StyledText::new();
        for (index, item) in self.items.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            append_inbox_row(item, &mut styled);
        }
        if styled.is_empty() {
            styled.push_styled(
                "(inbox empty — questions from tasks or orchestra appear here)",
                Tag::LineNumber,
            );
        }
        styled.apply(&mut self.list);
    }

    fn handle_question_key(
        &mut self,
        item_id: Box<str>,
        opened_directly: bool,
        key: Key,
        requests: &mut Vec<Action>,
    ) -> Handled {
        match self.form.key_press(key, requests) {
            QuestionOutcome::Pending(handled) => handled,
            QuestionOutcome::Submitted(submitted) => {
                self.answer = Some(Output::Harness(HarnessOutput::AnswerInbox {
                    item_id,
                    selected: submitted.selected,
                    answer: submitted.text,
                }));
                self.view = View::List;
                self.form.clear();
                Handled::Close
            }
            QuestionOutcome::Cancelled => {
                self.view = View::List;
                self.form.clear();
                if opened_directly {
                    Handled::Close
                } else {
                    Handled::Consumed
                }
            }
        }
    }

    fn start_question(&mut self, item: &InboxItem) {
        self.form.open(Question::from_inbox_item(item));
        self.view = View::Question {
            item_id: item.id.clone(),
            opened_directly: false,
        };
    }
}

impl Overlay for InboxOverlay {
    fn title(&self) -> &'static str {
        match self.view {
            View::List => "Inbox",
            View::Question { .. } => "Question",
        }
    }

    fn footer_hint(&self) -> Option<&'static str> {
        match self.view {
            View::List => Some("Enter answer · Esc close"),
            View::Question { .. } => Some(self.form.footer_hint()),
        }
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if let View::Question {
            item_id,
            opened_directly,
        } = self.view.clone()
        {
            let handled = self.handle_question_key(item_id, opened_directly, key, requests);
            self.check_invariants();
            return Ok(handled);
        }

        let handled = self.list.key_press(key, requests);
        if self.list.text().mode() == Mode::Insert {
            self.list.text_mut().set_mode(Mode::Normal);
        }
        let pick = Action::Overlay(OverlayAction::Inbox(InboxAction::Pick));
        if !requests.contains(&pick) {
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| *action != pick);
        if let Some(item) = self.items.get(self.list.text().head_line()).cloned()
            && item.status == InboxStatus::Open
        {
            self.start_question(&item);
        }
        self.check_invariants();
        Ok(Handled::Consumed)
    }

    fn close(&mut self) -> Option<Output> {
        self.list.close_find();
        self.view = View::List;
        self.form.clear();
        self.check_invariants();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.list.set_config(config)?;
        self.form.set_config(config)?;
        self.rebuild_text();
        self.check_invariants();
        Ok(())
    }

    fn take_output(&mut self) -> Option<Output> {
        self.answer.take()
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.list.check_invariants();
        self.form.check_invariants();
        assert!(self.list.text().is_read_only(), "inbox list is read-only");
        assert!(
            self.list.text().mode() != Mode::Insert,
            "inbox list never enters insert mode"
        );
    }
}

impl Element for InboxOverlay {
    fn is_dirty(&self) -> bool {
        match self.view {
            View::List => self.list.is_dirty(),
            View::Question { .. } => self.form.is_dirty(),
        }
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        match self.view {
            View::List => self.list.rows(cols, max).max(1),
            View::Question { .. } => self.form.rows(cols, max).max(1),
        }
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        match self.view {
            View::List => canvas.child(&mut self.list, rect),
            View::Question { .. } => canvas.child(&mut self.form, rect),
        }
    }
}

fn append_inbox_row(item: &InboxItem, styled: &mut StyledText) {
    let (status, color) = match item.status {
        InboxStatus::Open => ("Open", Tag::Warning),
        InboxStatus::Answered => ("Answered", Tag::DiffAdded),
        InboxStatus::Escalated => ("Escalated", Tag::Error),
        InboxStatus::Dismissed => ("Dismissed", Tag::LineNumber),
    };
    styled.push_styled(&format!("[{status}] "), color);
    styled.push_styled(&format!("({}) ", item.from), Tag::Info);
    styled.push(item.summary());
    if !item.options.is_empty() && item.status == InboxStatus::Open {
        let kind = if item.multi { "multi" } else { "choice" };
        styled.push_styled(
            &format!(" [{} {kind}]", item.options.len()),
            Tag::LineNumber,
        );
    }
    if let Some(answer) = item.answer_summary() {
        styled.push_styled("  → ", Tag::DiffAdded);
        styled.push(&answer);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::input::key::KeyCode;

    fn sample_free_text_item() -> InboxItem {
        InboxItem {
            id: "q1".into(),
            from: "orchestra".into(),
            status: InboxStatus::Open,
            question: "Ship it?".into(),
            options: Box::default(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        }
    }

    fn sample_choice_item() -> InboxItem {
        InboxItem {
            id: "q2".into(),
            from: "worker:t1".into(),
            status: InboxStatus::Open,
            question: "Which transport?".into(),
            options: ["ACP".into(), "CLI".into()].into(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        }
    }

    #[test]
    fn replying_to_a_free_text_item_emits_answer_inbox() {
        let config = Config::default();
        let mut overlay = InboxOverlay::new(&config).unwrap();
        overlay.open(&[sample_free_text_item()]);
        let mut requests = Vec::new();
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Enter), &mut requests)
                .unwrap(),
            Handled::Consumed
        );
        for c in "yes".chars() {
            drop(overlay.key_press(Key::new(KeyCode::Char(c)), &mut requests));
        }
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Enter), &mut requests)
                .unwrap(),
            Handled::Close
        );
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::AnswerInbox {
                item_id,
                selected,
                answer,
            })) if &*item_id == "q1" && selected.is_empty() && answer.as_deref() == Some("yes")
        ));
    }

    #[test]
    fn direct_question_popup_picks_option_and_closes_on_cancel() {
        let config = Config::default();
        let mut overlay = InboxOverlay::new(&config).unwrap();
        let items = [sample_choice_item()];
        overlay.open_question(&items, "q2");
        assert_eq!(overlay.title(), "Question");

        let mut requests = Vec::new();
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Esc), &mut requests)
                .unwrap(),
            Handled::Close,
            "cancelling a directly opened question closes the overlay"
        );

        overlay.open_question(&items, "q2");
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Enter), &mut requests)
                .unwrap(),
            Handled::Close
        );
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::AnswerInbox {
                item_id,
                selected,
                answer,
            })) if &*item_id == "q2" && *selected == [0] && answer.is_none()
        ));
    }
}
