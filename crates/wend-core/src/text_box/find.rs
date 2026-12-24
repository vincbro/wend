use wend_term::{
    canvas::{Canvas, Element},
    frame::Rect,
    theme::Tag,
};
use wend_text::text::Viewpoint;
use wend_ui::{Align, Float, Id, Insets, Size, Spec};
use wend_widgets::outline::draw_outline;

use super::TextBox;
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, FindAction, OverlayAction, OverlayKind},
        key::Key,
    },
    text_box::{
        Result,
        input_box::InputBox,
        search_box::{Event, SearchBox},
        units,
    },
};

const PROMPT_BOX: Id = Id::new(0);

/// What stands before the query.
const PROMPT: &str = "/ ";

/// The prompt a text box searches its own text with, along the bottom of its rect while it is
/// open, floating over the text. A match is scrolled to the middle of the box, clear of it.
///
/// The viewpoint the text had when the prompt opened is kept: closing without confirming goes
/// back to it. The prompt is one line of text, which `check_invariants` checks through its
/// search box.
#[derive(Debug, Clone)]
pub(super) struct FindPrompt {
    search: SearchBox,
    /// Where the text looked, to go back to.
    origin: Viewpoint,
    /// The rows of the prompt, which grows with its query: its line and the border around it.
    height: u16,
}

impl FindPrompt {
    /// The most rows the prompt grows to.
    const MAX_HEIGHT: u16 = InputBox::MAX_ROWS + 2 * Self::BORDER;

    /// How many cells the border takes on each side.
    const BORDER: u16 = 1;

    pub(super) fn set_config(&mut self, config: &Config) -> Result<()> {
        self.search.set_config(config)
    }

    pub(super) fn query(&self) -> &str {
        self.search.query()
    }

    /// The rows the prompt takes, which is none before it was fitted to its box.
    pub(super) fn height(&self) -> u16 {
        self.height
    }
}

impl TextBox {
    /// Opens the prompt of a box that can be searched, and does nothing for one that can't.
    pub(super) fn open_find(&mut self) {
        if !self.searching.is_searchable() || self.find.is_some() {
            return;
        }
        self.text.mark_dirty();
        // The config was checked when it was set, and that built the keys of this target too
        let find = |action| Action::Overlay(OverlayAction::Find(action));
        let Ok(search) = SearchBox::new(
            &self.config,
            Target::Overlay(OverlayKind::Find),
            PROMPT,
            find(FindAction::Confirm),
            Some(find(FindAction::Close)),
        ) else {
            return;
        };
        self.find = Some(Box::new(FindPrompt {
            search,
            origin: self.text.viewpoint(),
            height: 0,
        }));
        self.fit_find();
    }

    /// Feeds `key` to the prompt, and searches again when the query changed. The actions the
    /// prompt doesn't own are left in `requests`, which this clears first.
    pub(super) fn find_key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        let Some(find) = self.find.as_deref_mut() else {
            return;
        };
        let pressed = find.search.key_press(key, requests);
        let origin = find.origin.selection();
        // Before the search, which keeps its match clear of the prompt
        self.fit_find();
        match pressed.event {
            Some(Event::Changed) => self.find_prompted(origin),
            Some(Event::Confirmed) => self.confirm_find(),
            Some(Event::Cancelled) => self.close_find(),
            None => {}
        }
    }

    /// Closes the prompt and keeps the match selected, and the query for `n` and `p`.
    fn confirm_find(&mut self) {
        let Some(find) = self.find.take() else {
            return;
        };
        self.text.mark_dirty();
        self.text.set_covered_rows(0);
        self.set_query(find.query());
        self.check_invariants();
    }

    /// Closes the prompt, if it is open, and puts the selection back to where it was.
    pub(crate) fn close_find(&mut self) {
        let Some(find) = self.find.take() else {
            return;
        };
        self.text.mark_dirty();
        self.text.set_covered_rows(0);
        // The scroll is put back too, which the search moved to show its matches
        self.text.restore_viewpoint(find.origin);
        self.check_invariants();
    }

    /// The rect the prompt takes along the bottom, over the text, none while it is closed.
    pub(super) fn prompt_rect(&self) -> Option<Rect> {
        let height = units::from_cells(self.find.as_ref()?.height);
        let within = units::from_rect(self.text.rect());
        let spec = Spec::row().size(Size::GROW, Size::Fixed(height));
        let bottom = Float::inside(Align::Start, Align::End, Insets::NONE);
        Some(units::to_rect(bottom.place(
            PROMPT_BOX,
            within,
            within,
            &spec,
            &mut (),
        )))
    }

    #[must_use]
    pub fn is_finding(&self) -> bool {
        self.find.is_some()
    }

    /// Gives the prompt the rows its query takes in the box as it is now.
    fn fit_find(&mut self) {
        let area = self.text.rect().area;
        if let Some(find) = self.find.as_deref_mut() {
            let border = 2 * FindPrompt::BORDER;
            let inside = find.search.rows(
                area.cols.saturating_sub(border),
                FindPrompt::MAX_HEIGHT.saturating_sub(border),
            );
            find.height = inside.saturating_add(border).min(FindPrompt::MAX_HEIGHT);
            // So what a search shows is kept clear of the prompt
            self.text.set_covered_rows(find.height);
        }
    }

    /// Draws the prompt into its rect, over what the text drew.
    pub(super) fn render_find(&mut self, canvas: &mut Canvas<'_>) {
        // The box may have been resized since the last key
        self.fit_find();
        let Some(rect) = self.prompt_rect() else {
            return;
        };
        if let Some(find) = self.find.as_deref_mut() {
            draw_outline(rect, Tag::Border, canvas);
            canvas.child(&mut find.search, rect.inset(FindPrompt::BORDER));
        }
    }
}

impl FindPrompt {
    /// Checks the rules of the prompt's search box. Debug builds only.
    pub(super) fn check_invariants(&self) {
        self.search.check_invariants();
    }
}

#[cfg(test)]
mod tests {
    use std::fmt::Write;

    use wend_term::frame::{Area, Frame};
    use wend_text::buffer::Buffer;

    use super::*;
    use crate::{
        input::{action::TextBoxAction, key::KeyCode},
        probe,
        text_box::tests,
    };

    /// A box of the lines `line 0` to `line 29`, 20 columns wide and `rows` tall, that is
    /// searchable and keeps no scroll margin, so only the prompt keeps a match clear.
    fn lines_box(rows: u16) -> TextBox {
        let config = Config::parse("scroll = { margin = 0 }\n").unwrap();
        let mut text_box = TextBox::new(
            Rect::new(0, 0, Area::new(20, rows)),
            &config,
            Target::TextBox,
        )
        .unwrap();
        let mut lines = String::new();
        for number in 0..30 {
            writeln!(lines, "line {number}").unwrap();
        }
        text_box.open_buffer(Buffer::from(lines.as_str()));
        text_box.set_searchable(true);
        text_box
    }

    fn type_text(text_box: &mut TextBox, typed: &str) {
        let mut requests = vec![];
        for c in typed.chars() {
            text_box.key_press(Key::new(KeyCode::Char(c)), &mut requests);
        }
    }

    #[test]
    fn the_prompt_grows_as_its_query_wraps() {
        let mut text_box = tests::text_box("abc", 10, 20);
        text_box.set_searchable(true);
        text_box.perform(TextBoxAction::Find);
        let short = text_box.prompt_rect().unwrap();

        let mut requests = vec![];
        for c in "abcdefghijklmnop".chars() {
            text_box.key_press(Key::new(KeyCode::Char(c)), &mut requests);
        }
        let long = text_box.prompt_rect().unwrap();

        assert_eq!(short.area.rows, 3, "a line and the border");
        assert!(long.area.rows > 3, "got {long:?}");
        assert_eq!(long.row + long.area.rows, 20, "it grows upward");
    }

    #[test]
    fn a_match_under_the_prompt_is_scrolled_clear_of_it() {
        let mut text_box = lines_box(20);
        text_box.perform(TextBoxAction::Find);

        type_text(&mut text_box, "line 17");

        let (row, _) = text_box.text().head_row_and_line().unwrap();
        let prompt = text_box.prompt_rect().unwrap();
        assert!(
            row < usize::from(prompt.row),
            "row {row} is above the prompt at {prompt:?}"
        );
    }

    #[test]
    fn a_match_that_is_in_view_and_clear_of_the_prompt_stays_where_it_is() {
        let mut text_box = lines_box(20);
        text_box.perform(TextBoxAction::Find);

        type_text(&mut text_box, "line 12");

        assert_eq!(
            text_box.text().head_row_and_line(),
            Some((12, 12)),
            "not scrolled"
        );
    }

    #[test]
    fn closing_the_prompt_puts_the_selection_and_the_scroll_back() {
        let mut text_box = lines_box(10);
        text_box.text_mut().go_to_line(4);
        let selection = text_box.text().selection();
        let first_row = text_box.text().head_row_and_line();
        text_box.perform(TextBoxAction::Find);
        type_text(&mut text_box, "line 25");
        assert_ne!(text_box.text().selection(), selection, "the search moved");

        let mut requests = vec![];
        text_box.key_press(Key::new(KeyCode::Esc), &mut requests);

        assert!(!text_box.is_finding());
        assert_eq!(text_box.text().selection(), selection, "back where it was");
        assert_eq!(
            text_box.text().head_row_and_line(),
            first_row,
            "and scrolled back"
        );
    }

    #[test]
    fn freezing_an_open_prompt_closes_it_and_uncovers_the_text() {
        let mut text_box = lines_box(20);
        text_box.perform(TextBoxAction::Find);
        assert_eq!(
            text_box.text().covered_rows(),
            3,
            "the prompt covers its rows"
        );

        text_box.set_frozen(true);

        assert!(!text_box.is_finding());
        assert_eq!(text_box.text().covered_rows(), 0, "nothing is covered");
        text_box.perform(TextBoxAction::Find);
        assert!(!text_box.is_finding(), "a frozen box opens none");
    }

    #[test]
    fn a_prompt_in_a_box_of_any_height_keeps_its_rows_covered_and_the_box_sound() {
        // From no rows, through a box the prompt is taller than, to one it fits in
        for rows in [0, 1, 2, 3, 4, 20] {
            let mut text_box = lines_box(rows);

            text_box.perform(TextBoxAction::Find);
            type_text(&mut text_box, "line 17");
            text_box.check_invariants();

            assert!(text_box.is_finding(), "{rows} rows");
            assert_eq!(
                text_box.text().covered_rows(),
                3,
                "{rows} rows: a line and the border"
            );
            let mut frame = Frame::new(text_box.text().rect().area, None);
            let rect = text_box.text().rect();
            text_box.render(rect, &mut Canvas::root(&mut frame, &probe::theme()));
            let mut requests = vec![];
            text_box.key_press(Key::new(KeyCode::Esc), &mut requests);
            assert_eq!(text_box.text().covered_rows(), 0, "{rows} rows: closed");
        }
    }

    #[test]
    fn a_match_in_wrapped_text_is_clear_of_a_prompt_that_grew_with_a_wrapped_query() {
        let config = Config::parse("scroll = { margin = 0 }\n").unwrap();
        let mut text_box =
            TextBox::new(Rect::new(0, 0, Area::new(10, 20)), &config, Target::TextBox).unwrap();
        let mut lines = String::new();
        for number in 0..30 {
            writeln!(lines, "this is a longer line {number}").unwrap();
        }
        text_box.open_buffer(Buffer::from(lines.as_str()));
        text_box.set_searchable(true);
        text_box.perform(TextBoxAction::Find);

        // 24 characters in 8 columns of prompt, and the text wraps in 10
        type_text(&mut text_box, "this is a longer line 11");

        let prompt = text_box.prompt_rect().unwrap();
        assert!(prompt.area.rows > 3, "the prompt grew: {prompt:?}");
        assert_eq!(
            text_box.text().covered_rows(),
            prompt.area.rows,
            "it covers what it takes"
        );
        let (row, line) = text_box.text().head_row_and_line().unwrap();
        assert_eq!(line, 11, "on the match");
        assert!(row < usize::from(prompt.row), "row {row} above {prompt:?}");
    }

    #[test]
    fn the_prompt_rows_stay_covered_through_a_resize_a_new_buffer_and_a_new_config() {
        let mut text_box = lines_box(20);
        text_box.perform(TextBoxAction::Find);
        type_text(&mut text_box, "line 2");

        text_box.text_mut().resize(Rect::new(0, 0, Area::new(8, 6)));
        text_box.check_invariants();
        text_box
            .text_mut()
            .resize(Rect::new(0, 0, Area::new(30, 0)));
        text_box.check_invariants();
        text_box
            .text_mut()
            .resize(Rect::new(0, 0, Area::new(20, 12)));
        text_box.open_buffer(Buffer::from("short"));
        text_box.check_invariants();
        let mut config = Config::default();
        config.scroll.margin = 0;
        text_box.set_config(&config).unwrap();
        text_box.check_invariants();

        assert!(text_box.is_finding(), "none of it closes the prompt");
        assert_eq!(text_box.text().covered_rows(), 3);
    }
}
