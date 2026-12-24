use az::SaturatingAs;
use unicode_width::UnicodeWidthStr;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, CellPosition, Rect},
    theme::Tag,
};
use wend_text::{
    Mode,
    buffer::Buffer,
    text::{Paint, PaintSource, Text},
};
use wend_ui::{Fixed, Float, Handled, Id, Insets, Size, Source, Spec};
use wend_widgets::outline::draw_outline;

use crate::{
    config::{Config, Target},
    input::{action::Action, key::Key},
    text_box::{Result, TextBox, units},
};

#[cfg(test)]
mod fuzz;

const BOX: Id = Id::new(0);

/// The columns of the box that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;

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
    outline: Tag,
    /// The columns of the widest line.
    widest: usize,
    /// The most rows of the text that are shown, as the last `spec` said.
    most_rows: u16,
    /// Scratch space for `set`, kept so that its memory is reused.
    paints: Vec<Paint>,
}

impl HoverBox {
    /// Fails when the keys of `config` for `target` can't make key trees.
    pub(crate) fn new(config: &Config, target: Target) -> Result<Self> {
        let mut text_box = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, target)?;
        text_box.text_mut().set_read_only(true);
        text_box.text_mut().set_growable();
        text_box.set_searchable(true);
        text_box.set_frozen(true);
        Ok(Self {
            text_box,
            outline: Tag::Border,
            widest: 0,
            most_rows: 0,
            paints: Vec::new(),
        })
    }

    /// Makes the box say `text`, with its stretches drawn as `paints` say, inside an outline
    /// drawn as `outline`. The `paints` are in the order they start and apart.
    pub(crate) fn set(&mut self, text: &str, paints: &[Paint], outline: Tag) {
        drop(self.text_box.open_buffer(Buffer::from(text)));
        self.paints.clear();
        self.paints.extend_from_slice(paints);
        self.text_box
            .text_mut()
            .set_paints(PaintSource::Tint, &mut self.paints);
        self.outline = outline;
        // And a cell for the cursor at the end of a line, or the widest one wraps
        let widest = text.lines().map(UnicodeWidthStr::width).max();
        self.widest = widest.map_or(0, |cols| cols.saturating_add(1));
        self.check_invariants();
    }

    /// The box of the text, to read.
    pub(crate) fn text_box(&self) -> &TextBox {
        &self.text_box
    }

    /// The box of the text, for its owner to dress with the language of the text.
    pub(crate) fn text_box_mut(&mut self) -> &mut TextBox {
        &mut self.text_box
    }

    /// Gives the box the keys, or takes them back, which leaves its cursor in normal mode.
    pub(crate) fn set_focused(&mut self, is_focused: bool) {
        self.text_box.text_mut().set_mode(Mode::Normal);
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
        if self.text_box.text().mode() == Mode::Insert {
            self.text_box.text_mut().set_mode(Mode::Normal);
        }
        self.check_invariants();
        handled
    }

    /// How the layout floats the box: as big as what it says, up to `most` and inside `bounds`.
    /// None when there is no room for a line. Zero is no most of its own.
    pub(crate) fn spec(&mut self, most: Area, bounds: Area) -> Option<Spec> {
        let or_all = |most: u16, all: u16| if most == 0 { all } else { most };
        let most = Area::new(
            or_all(most.cols, bounds.cols),
            or_all(most.rows, bounds.rows),
        );
        if most.cols.min(bounds.cols) <= PADDING {
            return None;
        }
        let up_to = |cells: u16| Size::Fit {
            min: Fixed::ZERO,
            max: units::from_cells(cells),
        };
        self.most_rows = most.rows.saturating_sub(2);
        Some(
            Spec::row()
                .size(up_to(most.cols), up_to(most.rows))
                .padding(Insets::symmetric(
                    units::from_cells(PADDING / 2),
                    Fixed::ONE,
                )),
        )
    }

    /// How wide what is in the box is, with all the room there is.
    pub(crate) fn width(&self) -> Fixed {
        units::from_cells(self.widest.saturating_as())
    }

    /// How tall what is in the box is when it is `width` wide, as far as it is shown.
    pub(crate) fn height(&mut self, width: Fixed) -> Fixed {
        let rows = self
            .text_box
            .rows(width.floor().saturating_as(), self.most_rows);
        units::from_cells(rows)
    }

    /// Draws the box next to `at`, inside `bounds` and no bigger than `most`, for the box that a
    /// text box shows by itself. The ones the overlays own are placed together, see
    /// `overlay::floats`. What doesn't fit is cut off, and with no room for a line nothing is
    /// drawn.
    pub(crate) fn render_at(
        &mut self,
        at: CellPosition,
        bounds: Rect,
        most: Area,
        canvas: &mut Canvas<'_>,
    ) {
        let Some(spec) = self.spec(most, bounds.area) else {
            self.text_box.text_mut().mark_drawn();
            return;
        };
        let cursor = units::from_rect(Rect::new(at.col, at.row, Area::new(1, 1)));
        let bounds = units::from_rect(bounds);
        let rect = Float::below().place(BOX, cursor, bounds, &spec, &mut Measured(self));
        self.render(units::to_rect(rect), canvas);
    }

    /// Draws the box, outline included, in `rect`, which the layout floated it to. Nothing is
    /// drawn when there is no room for a line, and then what is shown is as drawn as it can be:
    /// the box is not dirty, or the editor would draw again and again.
    pub(crate) fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.render_painted(rect, canvas, |_| {});
    }

    /// Draws what `render` does, with `paint` run on the text of the box between laying it out
    /// and drawing it, see `TextBox::render_painted`. It isn't run when nothing is drawn.
    pub(crate) fn render_painted(
        &mut self,
        rect: Rect,
        canvas: &mut Canvas<'_>,
        paint: impl FnMut(&mut Text),
    ) {
        if rect.area.cols < PADDING || rect.area.rows < 3 {
            self.text_box.text_mut().mark_drawn();
            return;
        }
        draw_outline(rect, self.outline, canvas);
        let inside = Rect::new(
            rect.col.saturating_add(PADDING / 2),
            rect.row.saturating_add(1),
            Area::new(rect.area.cols - PADDING, rect.area.rows - 2),
        );
        canvas.child(&mut self.text_box.painted(paint), inside);
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.text_box.check_invariants();
        assert!(
            self.text_box.text().is_read_only(),
            "the text is the owner's, and is never typed in"
        );
        assert!(
            self.text_box.text().mode() != Mode::Insert,
            "key_press and set_focused take the box out of insert mode"
        );
    }
}

/// A hover box as what a float is sized by.
struct Measured<'a>(&'a mut HoverBox);

impl Source for Measured<'_> {
    fn width(&mut self, _id: Id) -> Fixed {
        self.0.width()
    }

    fn height(&mut self, _id: Id, width: Fixed) -> Fixed {
        self.0.height(width)
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{
        frame::{Frame, Rect},
        theme::Theme,
    };

    use super::*;

    #[test]
    fn drawing_in_no_room_leaves_nothing_dirty_and_draws_nothing() {
        // Too narrow for the padding, too short for the outline and its line, and empty
        for area in [
            Area::new(PADDING - 1, 10),
            Area::new(20, 2),
            Area::new(0, 0),
        ] {
            let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
            hover.set("docs", &[], Tag::Border);
            assert!(hover.is_dirty(), "new text changes what is shown: {area:?}");
            let mut frame = Frame::new(Area::new(20, 10), None);

            hover.render(
                Rect::new(0, 0, area),
                &mut Canvas::root(&mut frame, &Theme::PLAIN),
            );

            assert!(!hover.is_dirty(), "a drawn box is not dirty: {area:?}");
            assert!(
                frame
                    .iter()
                    .all(|(_, cell)| cell.grapheme.as_str_sanitize() == " "),
                "nothing is drawn in {area:?}"
            );
        }
    }

    #[test]
    fn drawing_next_to_a_place_with_no_room_leaves_nothing_dirty() {
        let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
        hover.set("docs", &[], Tag::Border);
        let bounds = Rect::new(0, 0, Area::new(PADDING, 10));
        let mut frame = Frame::new(Area::new(20, 10), None);

        hover.render_at(
            CellPosition::new(0, 0),
            bounds,
            Area::new(0, 0),
            &mut Canvas::root(&mut frame, &Theme::PLAIN),
        );

        assert!(
            !hover.is_dirty(),
            "nothing fits, so nothing is left to draw"
        );
    }

    #[test]
    fn drawing_in_room_draws_the_outline_and_leaves_nothing_dirty() {
        let mut hover = HoverBox::new(&Config::default(), Target::TextBox).unwrap();
        hover.set("docs", &[], Tag::Border);
        let mut frame = Frame::new(Area::new(20, 10), None);

        hover.render(
            Rect::new(0, 0, Area::new(12, 5)),
            &mut Canvas::root(&mut frame, &Theme::PLAIN),
        );

        assert!(!hover.is_dirty());
        assert!(
            frame
                .iter()
                .any(|(_, cell)| cell.grapheme.as_str_sanitize() == "╭"),
            "the outline is drawn"
        );
    }
}
