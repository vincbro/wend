use std::ops::Range;

use wend_term::{frame::Cell as TermCell, style::Style};

use super::Element;
use crate::{
    config::Border,
    frame::{Area, Cell, CellPosition, Frame, Grapheme, Layer, Look, Rect},
    theme::{CursorDrawnBy, Theme},
};

/// Where an element draws: a frame, cut down to the rect the element was given and on the
/// layer it belongs to.
///
/// The canvas stamps its layer on every cell and drops what falls outside its rect, so an
/// element can't draw outside its space or on the wrong layer. It gives a cell its colors from
/// the theme too, so an element only says what a cell is.
#[derive(Debug)]
pub struct Canvas<'frame> {
    frame: &'frame mut Frame,
    theme: &'frame Theme,
    clip: Rect,
    layer: Layer,
    /// How the lines drawn on it look, which its children take after.
    border: Border,
    /// The look written last and what the theme made of it, since a run of cells is mostly the
    /// same look.
    last_look: Look,
    last_style: Style,
}

impl<'frame> Canvas<'frame> {
    /// Starts a draw of the whole of `frame`, which is blanked first, with the colors of
    /// `theme`.
    #[must_use]
    pub fn root(frame: &'frame mut Frame, theme: &'frame Theme) -> Self {
        frame.clear();
        frame.set_cursor_shown(theme.cursor_drawn_by == CursorDrawnBy::Terminal);
        Self {
            clip: Rect::new(0, 0, frame.area()),
            frame,
            theme,
            layer: Layer::BOTTOM,
            border: Border::default(),
            last_look: Look::default(),
            last_style: theme.resolve(Look::default()),
        }
    }

    /// The area of the frame this draws on.
    pub(crate) fn frame_area(&self) -> Area {
        self.frame.area()
    }

    /// A canvas over `frame`, which is another frame than this one, with the same theme, layer,
    /// border and rect, for a window that is drawn apart to be laid over this one with
    /// [`Canvas::lay_over`].
    pub(crate) fn offscreen<'a>(&'a self, frame: &'a mut Frame) -> Canvas<'a> {
        Canvas {
            frame,
            theme: self.theme,
            clip: self.clip,
            layer: self.layer,
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        }
    }

    /// Puts what `other` drew above the bottom layer in `rows` on this frame.
    pub(crate) fn lay_over(&mut self, other: &Frame, rows: Range<u16>) {
        self.frame.lay_over(other, rows);
    }

    /// Draws lines in `border` from here on, on this canvas and its children.
    pub(crate) fn set_border(&mut self, border: Border) {
        self.border = border;
    }

    pub(crate) fn border(&self) -> Border {
        self.border
    }

    /// Draws `child` in `rect`, cut down to what of it is inside this canvas.
    pub fn child(&mut self, child: &mut impl Element, rect: Rect) {
        let mut canvas = Canvas {
            frame: &mut *self.frame,
            theme: self.theme,
            clip: rect.intersection(self.clip),
            layer: self.layer,
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        };
        child.render(rect, &mut canvas);
    }

    /// The same canvas cut down to what of it is inside `to`, for an element that is laid out
    /// larger than what there is to see of it yet.
    pub(crate) fn clipped(&mut self, to: Rect) -> Canvas<'_> {
        Canvas {
            frame: &mut *self.frame,
            theme: self.theme,
            clip: self.clip.intersection(to),
            layer: self.layer,
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        }
    }

    /// The same canvas cut down to `to` and one layer up, for a window that floats over what is
    /// drawn on this one.
    pub(crate) fn lifted(&mut self, to: Rect) -> Canvas<'_> {
        Canvas {
            frame: &mut *self.frame,
            theme: self.theme,
            clip: self.clip.intersection(to),
            layer: self.layer.lift(1),
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        }
    }

    /// The same canvas let `cols` further to the right, for what an element may draw past the
    /// room it was given when its owner has that room to spare.
    pub(crate) fn widen(&mut self, cols: u16) -> Canvas<'_> {
        let mut clip = self.clip;
        let to_edge = self
            .frame
            .area()
            .cols
            .saturating_sub(clip.col + clip.area.cols);
        clip.area.cols += cols.min(to_edge);
        Canvas {
            frame: &mut *self.frame,
            theme: self.theme,
            clip,
            layer: self.layer,
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        }
    }

    /// The same canvas on the top layer, which nothing floats over. What draws on it takes no
    /// child that floats.
    pub(crate) fn on_top(&mut self) -> Canvas<'_> {
        Canvas {
            frame: &mut *self.frame,
            theme: self.theme,
            clip: self.clip,
            layer: Layer::TOP,
            border: self.border,
            last_look: self.last_look,
            last_style: self.last_style,
        }
    }

    /// Writes `cell` on this canvas's layer. Nothing is written outside the canvas's rect, or
    /// over a cell on a higher layer.
    pub fn write(&mut self, pos: CellPosition, mut cell: Cell) {
        if !self.clip.contains(pos) {
            return;
        }
        // A terminal prints all of a wide grapheme, so one that reaches past the rect would too
        if pos.col + 1 == self.clip.col + self.clip.area.cols && cell.grapheme.width() > 1 {
            cell.grapheme = Grapheme::blank();
        }
        if cell.look != self.last_look {
            self.last_look = cell.look;
            self.last_style = self.theme.resolve(cell.look);
        }
        self.frame.write(
            pos,
            TermCell {
                grapheme: cell.grapheme,
                style: self.last_style,
                layer: self.layer,
                covered: cell.covered,
            },
        );
    }

    /// Puts the cursor at `pos` as `set_cursor` does, over `cols` cells that are drawn as `look`
    /// if the terminal's cursor ends up on them.
    pub(crate) fn set_cursor_over(&mut self, pos: CellPosition, look: Look, cols: u16) {
        if !self.clip.contains(pos) {
            return;
        }
        let style = self.theme.resolve(look);
        self.frame.put_cursor_over(pos, self.layer, style, cols);
    }

    /// Puts the cursor at `pos`, unless that is outside the canvas's rect or the cursor is on a
    /// higher layer already.
    pub fn set_cursor(&mut self, pos: CellPosition) {
        if self.clip.contains(pos) {
            self.frame.put_cursor(pos, self.layer);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Theme;

    #[test]
    fn a_wide_grapheme_with_only_half_of_it_inside_is_a_blank() {
        let mut frame = Frame::new(Area::new(3, 1), None);
        let wide = Cell {
            grapheme: Grapheme::from_char('漢'),
            look: Look::default(),
            covered: false,
        };

        Canvas::root(&mut frame, &Theme::PLAIN).write(CellPosition::new(2, 0), wide);

        let written = frame.get(CellPosition::new(2, 0)).grapheme;
        assert_eq!(written, Grapheme::blank());
    }

    fn letter(c: char) -> Cell {
        Cell {
            grapheme: Grapheme::from_char(c),
            ..Cell::default()
        }
    }

    fn text(frame: &Frame, row: u16) -> String {
        frame
            .row(row)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    /// Writes `z` in the last column of the frame, whatever its rect is.
    struct Stray;

    impl Element for Stray {
        fn is_dirty(&self) -> bool {
            true
        }

        fn render(&mut self, _rect: Rect, canvas: &mut Canvas<'_>) {
            canvas.write(CellPosition::new(3, 0), letter('z'));
        }
    }

    #[test]
    fn a_cell_outside_the_rect_is_dropped() {
        let mut frame = Frame::new(Area::new(4, 1), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        canvas.child(&mut Stray, Rect::new(0, 0, Area::new(2, 1)));
        assert_eq!(
            text(&frame, 0),
            "    ",
            "column 3 is outside the two columns"
        );

        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        canvas.child(&mut Stray, Rect::new(0, 0, Area::new(4, 1)));
        assert_eq!(text(&frame, 0), "   z", "and inside all four");
    }

    #[test]
    fn starting_a_draw_blanks_the_frame_and_the_cursor() {
        let mut frame = Frame::new(Area::new(2, 1), Some(CellPosition::new(1, 0)));
        Canvas::root(&mut frame, &Theme::PLAIN).write(CellPosition::new(0, 0), letter('a'));
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        canvas.write(CellPosition::new(1, 0), letter('b'));

        assert_eq!(
            text(&frame, 0),
            " b",
            "nothing is left from the draw before"
        );
        assert_eq!(frame.cursor(), None, "and no cursor");
    }

    #[test]
    fn the_cursor_stays_on_the_highest_layer_that_put_it() {
        let mut frame = Frame::new(Area::new(3, 1), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        let all = Rect::new(0, 0, Area::new(3, 1));

        canvas.lifted(all).set_cursor(CellPosition::new(2, 0));
        canvas.set_cursor(CellPosition::new(0, 0));

        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(2, 0)),
            "the lifted one's, not the one put after it"
        );
    }
}
