use std::ops;

use az::SaturatingAs;
use unicode_width::UnicodeWidthStr;
use wend_ui::{Fixed, Float, Handled, Id, Insets, Size, Source, Spec};

use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, CellPosition, Content, Rect},
    input::{Mode, action::Action, key::Key},
    layout::{self, Canvas, Element},
    syntax::LanguageTag,
    text_box::{Result, TextBox, units},
};

#[cfg(test)]
mod fuzz;

/// The columns of the box that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;

const BOX: Id = Id::new(0);

/// A box with an outline that floats next to a place in a text box, with text of its own in a
/// read-only text box. It draws no cursor and ignores keys until its owner focuses it, which
/// lets it be read, searched and selected from.
///
/// It is a float under the place, so it always fits inside the rect it is drawn in, shrinking to
/// do so, and goes above the place where there is more room. Who owns it says what is in it,
/// where it goes and how big it may get.
///
/// After every public call its text box is read-only, and not in insert mode. `check_invariants` checks it.
#[derive(Debug, Clone)]
pub(crate) struct HoverBox {
    text_box: TextBox,
    /// What the outline is drawn as.
    outline: Content,
    /// The columns of the widest line.
    widest: usize,
    /// The language the text is written in, which the owner dresses the text box for.
    language: Option<LanguageTag>,
}

impl HoverBox {
    /// Fails when the keys of `config` for `target` can't make key trees.
    pub(crate) fn new(config: &Config, target: Target) -> Result<Self> {
        let mut text_box = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, target)?;
        text_box.set_read_only(true);
        text_box.set_growable();
        text_box.set_searchable(true);
        text_box.set_frozen(true);
        Ok(Self {
            text_box,
            outline: Content::Border,
            widest: 0,
            language: None,
        })
    }

    /// Makes the box say `text`, with its stretches drawn as `tints` say, inside an outline
    /// drawn as `outline`.
    pub(crate) fn set(
        &mut self,
        text: &str,
        tints: &[(ops::Range<usize>, Content)],
        outline: Content,
    ) {
        drop(self.text_box.open_buffer(Buffer::from(text)));
        self.text_box.set_tints(tints);
        self.outline = outline;
        self.language = None;
        // And a cell for the cursor at the end of a line, or the widest one wraps
        let widest = text.lines().map(UnicodeWidthStr::width).max();
        self.widest = widest.map_or(0, |cols| cols.saturating_add(1));
        self.check_invariants();
    }

    /// Gives the box the keys, or takes them back, which leaves its cursor in normal mode.
    /// Says the text is written in `language`, until the next `set`.
    pub(crate) fn set_language(&mut self, language: Option<LanguageTag>) {
        self.language = language;
    }

    pub(crate) fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// The box of the text, for its owner to dress with the language.
    pub(crate) fn text_box_mut(&mut self) -> &mut TextBox {
        &mut self.text_box
    }

    pub(crate) fn set_focused(&mut self, is_focused: bool) {
        self.text_box.set_mode(Mode::Normal);
        self.text_box.set_frozen(!is_focused);
        self.check_invariants();
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        let result = self.text_box.set_config(config);
        self.check_invariants();
        result
    }

    pub(crate) fn is_dirty(&self) -> bool {
        Element::is_dirty(&self.text_box)
    }

    /// Feeds `key` to the text box and leaves what it doesn't own in `requests`, which this
    /// clears first.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.text_box.key_press(key, requests);
        // The text is the owner's, so there is nothing to type
        if self.text_box.mode() == Mode::Insert {
            self.text_box.set_mode(Mode::Normal);
        }
        self.check_invariants();
        handled
    }

    /// Draws the box next to `at`, inside `bounds` and no bigger than `most`. What doesn't fit
    /// is cut off, and with no room for a line nothing is drawn.
    pub(crate) fn render(
        &mut self,
        at: CellPosition,
        bounds: Rect,
        most: Area,
        canvas: &mut Canvas<'_>,
    ) {
        let Some(rect) = self.place(at, bounds, most) else {
            return;
        };
        layout::draw_outline(rect, self.outline, canvas);
        let inside = Rect::new(
            rect.col.saturating_add(PADDING / 2),
            rect.row.saturating_add(1),
            Area::new(rect.area.cols - PADDING, rect.area.rows - 2),
        );
        canvas.child(&mut self.text_box, inside);
    }

    /// Where the box goes, outline included. None when there is no room for a line.
    fn place(&mut self, at: CellPosition, bounds: Rect, most: Area) -> Option<Rect> {
        // Zero is no most of its own, so the box is as big as what it says, inside the bounds
        let or_all = |most: u16, all: u16| if most == 0 { all } else { most };
        let most = Area::new(
            or_all(most.cols, bounds.area.cols),
            or_all(most.rows, bounds.area.rows),
        );
        if most.cols.min(bounds.area.cols) <= PADDING {
            return None;
        }
        let cursor = units::from_rect(Rect::new(at.col, at.row, Area::new(1, 1)));
        let up_to = |cells: u16| Size::Fit {
            min: Fixed::ZERO,
            max: units::from_cells(cells),
        };
        let spec = Spec::row()
            .size(up_to(most.cols), up_to(most.rows))
            .padding(Insets::symmetric(
                units::from_cells(PADDING / 2),
                Fixed::ONE,
            ));
        let mut measured = Measured {
            text_box: &mut self.text_box,
            width: units::from_cells(self.widest.saturating_as()),
            most_rows: most.rows.saturating_sub(2),
        };
        let bounds = units::from_rect(bounds);
        let rect = units::to_rect(Float::below().place(BOX, cursor, bounds, &spec, &mut measured));
        (rect.area.cols >= PADDING && rect.area.rows >= 3).then_some(rect)
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.text_box.check_invariants();
        assert!(
            self.text_box.is_read_only(),
            "the text is the owner's, and is never typed in"
        );
        assert!(
            self.text_box.mode() != Mode::Insert,
            "key_press and set_focused take the box out of insert mode"
        );
    }
}

/// How big what the box says is, for placing it.
struct Measured<'a> {
    text_box: &'a mut TextBox,
    /// The columns of the widest line.
    width: Fixed,
    /// The most rows of it that are shown.
    most_rows: u16,
}

impl Source for Measured<'_> {
    fn width(&mut self, _id: Id) -> Fixed {
        self.width
    }

    fn height(&mut self, _id: Id, width: Fixed) -> Fixed {
        units::from_cells(
            self.text_box
                .rows(width.floor().saturating_as(), self.most_rows),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{frame::Frame, theme::Theme};

    #[test]
    fn render_at_u16_max_row_does_not_overflow() {
        let config = Config::default();
        let mut hover = HoverBox::new(&config, Target::TextBox).unwrap();
        hover.set("hello", &[], Content::Border);
        let area = Area::new(20, 10);
        let mut frame = Frame::new(area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        hover.render(
            CellPosition::new(0, u16::MAX),
            Rect::new(0, 0, area),
            Area::new(20, 10),
            &mut canvas,
        );
    }

    #[test]
    fn render_clamps_left_of_bounds() {
        let config = Config::default();
        let mut hover = HoverBox::new(&config, Target::TextBox).unwrap();
        hover.set("hi", &[], Content::Border);
        let area = Area::new(20, 10);
        let mut frame = Frame::new(area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        hover.render(
            CellPosition::new(1, 2),
            Rect::new(5, 0, Area::new(15, 10)),
            Area::new(15, 10),
            &mut canvas,
        );

        let left_of_bounds = (0..5).any(|col| {
            frame
                .get(CellPosition::new(col, 3))
                .grapheme
                .as_str_sanitize()
                != " "
        });
        assert!(
            !left_of_bounds,
            "the hover box stays inside bounds even when `at.col` is to the left"
        );
    }

    #[test]
    fn render_at_u16_max_col_does_not_overflow() {
        let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
        hover.set("hello", &[], Content::Border);
        let area = Area::new(20, 10);
        let mut frame = Frame::new(area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        hover.render(
            CellPosition::new(u16::MAX, 2),
            Rect::new(u16::MAX, 0, area),
            area,
            &mut canvas,
        );
    }
}
