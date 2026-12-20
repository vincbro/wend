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
    outline: Content,
    /// The columns of the widest line.
    widest: usize,
    /// The most rows of the text that are shown, as the last `spec` said.
    most_rows: u16,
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
            most_rows: 0,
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
            return;
        };
        let cursor = units::from_rect(Rect::new(at.col, at.row, Area::new(1, 1)));
        let bounds = units::from_rect(bounds);
        let rect = Float::below().place(BOX, cursor, bounds, &spec, &mut Measured(self));
        self.render(units::to_rect(rect), canvas);
    }

    /// Draws the box, outline included, in `rect`, which the layout floated it to. Nothing is
    /// drawn when there is no room for a line.
    pub(crate) fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        if rect.area.cols < PADDING || rect.area.rows < 3 {
            return;
        }
        layout::draw_outline(rect, self.outline, canvas);
        let inside = Rect::new(
            rect.col.saturating_add(PADDING / 2),
            rect.row.saturating_add(1),
            Area::new(rect.area.cols - PADDING, rect.area.rows - 2),
        );
        canvas.child(&mut self.text_box, inside);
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
