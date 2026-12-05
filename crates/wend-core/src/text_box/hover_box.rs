use std::ops;

use unicode_width::UnicodeWidthStr;

use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, CellPosition, Content, Rect},
    input::{Mode, action::Action, key::Key},
    layout::{self, Canvas, Element},
    text_box::{Result, TextBox},
};

/// The columns of the box that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;

/// A box with an outline that floats next to a place in a text box, with text of its own in a
/// read-only text box. It draws no cursor and ignores keys until its owner focuses it, which
/// lets it be read, searched and selected from.
///
/// It always fits inside the rect it is drawn in, shrinking to do so, under the place or above
/// it where there is more room. Who owns it says what is in it, where it goes and how big it
/// may get.
///
/// After every public call its text box is read-only, and not in insert mode. `check_invariants` checks it.
#[derive(Debug, Clone)]
pub(crate) struct HoverBox {
    text_box: TextBox,
    /// What the outline is drawn as.
    outline: Content,
    /// The columns of the widest line.
    widest: usize,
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
        self.widest = text.lines().map(UnicodeWidthStr::width).max().unwrap_or(0);
        self.check_invariants();
    }

    /// Gives the box the keys, or takes them back, which leaves its cursor in normal mode.
    pub(crate) fn set_focused(&mut self, is_focused: bool) {
        self.text_box.set_mode(Mode::Normal);
        self.text_box.set_frozen(!is_focused);
        self.check_invariants();
    }

    pub(crate) fn is_dirty(&self) -> bool {
        Element::is_dirty(&self.text_box)
    }

    /// Feeds `key` to the text box and leaves what it doesn't own in `requests`, which this
    /// clears first.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) {
        self.text_box.key_press(key, requests);
        // The text is the owner's, so there is nothing to type
        if self.text_box.mode() == Mode::Insert {
            self.text_box.set_mode(Mode::Normal);
        }
        self.check_invariants();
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
        let max_cols = most.cols.min(bounds.area.cols);
        if max_cols <= PADDING {
            return;
        }
        let widest = u16::try_from(self.widest).unwrap_or(u16::MAX);
        let cols = widest.saturating_add(PADDING).min(max_cols);
        let wanted = self
            .text_box
            .rows(cols - PADDING, most.rows.saturating_sub(2))
            .saturating_add(2);
        // The place can be outside, when the bounds have no room at all
        let below = (bounds.row + bounds.area.rows).saturating_sub(at.row + 1);
        let above = at.row.saturating_sub(bounds.row);
        let (row, rows) = if wanted <= below || below >= above {
            (at.row + 1, wanted.min(below))
        } else {
            let rows = wanted.min(above);
            (at.row - rows, rows)
        };
        // Two borders and a line
        if rows < 3 {
            return;
        }
        let col = at.col.min(bounds.col + bounds.area.cols - cols);
        layout::draw_outline(
            Rect::new(col, row, Area::new(cols, rows)),
            self.outline,
            canvas,
        );
        let inside = Rect::new(
            col + PADDING / 2,
            row + 1,
            Area::new(cols - PADDING, rows - 2),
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
