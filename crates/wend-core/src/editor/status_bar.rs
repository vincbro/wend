use std::fmt::Write;

use unicode_segmentation::UnicodeSegmentation;
use unicode_width::UnicodeWidthStr;

use crate::{
    frame::{Cell, CellPosition, Content, Grapheme, Rect, Style},
    input::Mode,
    layout::{Canvas, Edge, Element, Layout, Size},
    number,
};

/// What a message says, which decides how it is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MessageKind {
    /// Something went wrong.
    Error,
    /// Something went as the user asked.
    Info,
    /// Something is not as it should be, but the editor goes on without it.
    Warning,
}

/// What the row says of the document shown.
#[derive(Debug, Clone, Copy)]
pub(super) struct Facts<'a> {
    pub(super) mode: Mode,
    pub(super) name: &'a str,
    pub(super) is_unsaved: bool,
    pub(super) language: Option<&'a str>,
    /// Counted from 1, as `column` is.
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) lines: usize,
}

/// The columns the block of the mode takes.
const MODE_COLS: usize = 5;

/// Which of the pieces on the right that can go are shown, the ones to try first at the front:
/// the language and the number of lines.
const RIGHT_SIDES: [(bool, bool); 3] = [(true, true), (false, true), (false, false)];

/// The bottom row of the editor: the mode on the left, the name of the file in the middle of
/// the row, and the language, the position and the number of lines on the right. A message
/// takes the whole row while there is one. A change to what it shows marks it dirty until it
/// is drawn.
///
/// A row too narrow for all of it leaves out whole pieces and never cuts one: the language
/// first, then the number of lines, then the name.
#[derive(Debug)]
pub(super) struct StatusBar {
    mode: Mode,
    name: String,
    is_unsaved: bool,
    /// Empty for plain text.
    language: String,
    line: usize,
    column: usize,
    lines: usize,
    /// The line and the column as they are drawn, written when they change.
    position: String,
    /// The number of lines as it is drawn, written when it changes.
    total: String,
    message: String,
    kind: MessageKind,
    is_dirty: bool,
}

impl StatusBar {
    pub(super) fn new() -> Self {
        Self {
            mode: Mode::Normal,
            name: String::new(),
            is_unsaved: false,
            language: String::new(),
            // No document has these, so the first facts are written
            line: 0,
            column: 0,
            lines: 0,
            position: String::new(),
            total: String::new(),
            message: String::new(),
            kind: MessageKind::Error,
            is_dirty: true,
        }
    }

    /// Makes `facts` what the row says.
    pub(super) fn update(&mut self, facts: Facts<'_>) {
        let language = facts.language.unwrap_or_default();
        if self.mode != facts.mode || self.is_unsaved != facts.is_unsaved {
            self.mode = facts.mode;
            self.is_unsaved = facts.is_unsaved;
            self.is_dirty = true;
        }
        if self.name != facts.name || self.language != language {
            self.name.clear();
            self.name.push_str(facts.name);
            self.language.clear();
            self.language.push_str(language);
            self.is_dirty = true;
        }
        if (self.line, self.column) != (facts.line, facts.column) {
            (self.line, self.column) = (facts.line, facts.column);
            self.position.clear();
            write!(self.position, "{}:{}", self.line, self.column)
                .expect("writing to a string can't fail");
            self.is_dirty = true;
        }
        if self.lines != facts.lines {
            self.lines = facts.lines;
            let unit = if self.lines == 1 { "line" } else { "lines" };
            self.total.clear();
            write!(self.total, "{} {unit}", self.lines).expect("writing to a string can't fail");
            self.is_dirty = true;
        }
    }

    /// What the row shows in place of the facts, none while it shows them.
    pub(super) fn message(&self) -> Option<&str> {
        Some(self.message.as_str()).filter(|message| !message.is_empty())
    }

    /// What kind the message shown is, an error when there is none.
    #[cfg(test)]
    pub(super) fn kind(&self) -> MessageKind {
        self.kind
    }

    /// Shows `message` in place of the facts, until the next `clear_message`.
    pub(super) fn show(&mut self, kind: MessageKind, message: &str) {
        self.is_dirty = true;
        self.kind = kind;
        self.message.clear();
        self.message.push_str(message);
    }

    pub(super) fn clear_message(&mut self) {
        self.is_dirty |= !self.message.is_empty();
        self.message.clear();
    }

    /// The pieces on the right that `side` shows, in the order they are drawn.
    fn right_pieces(&self, side: (bool, bool)) -> impl Iterator<Item = &str> {
        let (has_language, has_total) = side;
        let language = Some(self.language.as_str()).filter(|name| has_language && !name.is_empty());
        let total = has_total.then_some(self.total.as_str());
        [language, Some(self.position.as_str()), total]
            .into_iter()
            .flatten()
    }

    /// The columns the right side takes: its pieces, two columns between them and one on
    /// each end.
    fn right_cols(&self, side: (bool, bool)) -> usize {
        self.right_pieces(side).map(|piece| piece.width() + 2).sum()
    }

    /// The first of the right sides that leaves `taken` columns of a row of `cols` free.
    fn right_side(&self, taken: usize, cols: usize) -> Option<(bool, bool)> {
        RIGHT_SIDES
            .into_iter()
            .find(|&side| taken + self.right_cols(side) <= cols)
    }

    fn render_facts(&self, rect: Rect, canvas: &mut Canvas<'_>) {
        let cols = rect.area.width();
        if cols < MODE_COLS {
            return;
        }
        let (mode, content) = match self.mode {
            Mode::Normal => (" NOR ", Content::StatusNormal),
            Mode::Select => (" SEL ", Content::StatusSelect),
            Mode::Insert => (" INS ", Content::StatusInsert),
        };
        write_text(canvas, rect, 0, mode, content);

        let mark_cols = if self.is_unsaved { 2 } else { 0 };
        let name_cols = self.name.width() + mark_cols;
        // A column on the left of the name keeps it off the mode, the right side has its own
        let with_name = self.right_side(MODE_COLS + 1 + name_cols, cols);
        let Some(side) = with_name.or_else(|| self.right_side(MODE_COLS, cols)) else {
            return;
        };
        let right = cols - self.right_cols(side);
        let mut col = right + 1;
        for piece in self.right_pieces(side) {
            col = write_text(canvas, rect, col, piece, Content::Status) + 2;
        }
        if with_name.is_none() {
            return;
        }
        // In the middle of the whole row, unless one of the sides is there
        let start = ((cols - name_cols) / 2).clamp(MODE_COLS + 1, right - name_cols);
        let end = write_text(canvas, rect, start, &self.name, Content::Status);
        if self.is_unsaved {
            write_text(canvas, rect, end, " ●", Content::Status);
        }
    }
}

impl Element for StatusBar {
    fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    fn layout(&self) -> Layout {
        Layout::Dock {
            edge: Edge::Bottom,
            size: Size::Fixed(1),
        }
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        if rect.area.rows == 0 {
            return;
        }
        // A message is drawn as what it says
        let content = match (self.message.is_empty(), self.kind) {
            (true, _) => Content::Status,
            (false, MessageKind::Error) => Content::Error,
            (false, MessageKind::Info) => Content::Info,
            (false, MessageKind::Warning) => Content::Warning,
        };
        // The background reaches the end of the row, past what is said
        for col in 0..rect.area.width() {
            write_text(canvas, rect, col, " ", content);
        }
        if self.message.is_empty() {
            self.render_facts(rect, canvas);
        } else {
            write_text(canvas, rect, 0, &self.message, content);
        }
    }
}

/// Writes `text` on the first row of `rect` from its column `col`, up to the last grapheme that
/// fits whole. Returns the column after it.
fn write_text(
    canvas: &mut Canvas<'_>,
    rect: Rect,
    mut col: usize,
    text: &str,
    content: Content,
) -> usize {
    let style = Style {
        content,
        ..Style::default()
    };
    for symbol in text.graphemes(true) {
        let grapheme = Grapheme::from_bytes_iter(symbol.bytes());
        let width = grapheme.width();
        if col + width > rect.area.width() {
            break;
        }
        for offset in 0..width {
            // The cells a wide glyph reaches into are blanks it covers
            let cell = Cell {
                grapheme: if offset == 0 {
                    grapheme
                } else {
                    Grapheme::from_char(' ')
                },
                style,
                covered: offset > 0,
                ..Cell::default()
            };
            let at = rect.col + number::exact::<usize, u16>(col + offset);
            canvas.write(CellPosition::new(at, rect.row), cell);
        }
        col += width;
    }
    col
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::{Area, Frame};

    fn facts(name: &str) -> Facts<'_> {
        Facts {
            mode: Mode::Normal,
            name,
            is_unsaved: false,
            language: Some("rust"),
            line: 3,
            column: 7,
            lines: 40,
        }
    }

    fn drawn(status_bar: &mut StatusBar, cols: u16, rows: u16) -> Frame {
        let mut frame = Frame::new(Area::new(cols, rows), None);
        let all = Rect::new(0, 0, Area::new(cols, rows));
        Canvas::root(&mut frame).child(status_bar, all);
        frame
    }

    /// The last row of a row of `cols` that says `facts`, as the terminal shows it.
    fn row(facts: Facts<'_>, cols: u16) -> String {
        let mut status_bar = StatusBar::new();
        status_bar.update(facts);
        drawn(&mut status_bar, cols, 1)
            .row(0)
            .iter()
            .filter(|cell| !cell.covered)
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn the_mode_is_left_the_name_in_the_middle_and_the_position_right() {
        assert_eq!(
            row(facts("a.rs"), 50),
            " NOR                   a.rs   rust  3:7  40 lines "
        );
    }

    #[test]
    fn unsaved_changes_put_a_dot_after_the_name() {
        let unsaved = Facts {
            is_unsaved: true,
            ..facts("a.rs")
        };

        assert!(row(unsaved, 50).contains("a.rs ●"));
    }

    #[test]
    fn a_name_that_would_run_into_a_side_moves_off_center() {
        assert_eq!(
            row(facts("0123456789.rs"), 40),
            " NOR  0123456789.rs rust  3:7  40 lines "
        );
    }

    #[test]
    fn a_narrow_row_drops_whole_pieces_in_order() {
        assert_eq!(
            row(facts("a.rs"), 26),
            " NOR   a.rs 3:7  40 lines ",
            "language"
        );
        assert_eq!(row(facts("a.rs"), 16), " NOR  a.rs  3:7 ", "the total");
        assert_eq!(row(facts("a.rs"), 15), " NOR  a.rs 3:7 ", "still fits");
        assert_eq!(row(facts("a.rs"), 14), " NOR      3:7 ", "the name");
        assert_eq!(row(facts("a.rs"), 9), " NOR     ", "the position");
        assert_eq!(row(facts("a.rs"), 4), "    ", "nothing is cut in half");
    }

    #[test]
    fn a_wide_name_keeps_the_row_its_width() {
        let wide = row(facts("漢字.rs"), 50);

        assert!(wide.contains("漢字.rs"), "got {wide}");
        assert_eq!(wide.width(), 50);
    }

    #[test]
    fn the_same_facts_leave_the_row_clean() {
        let mut status_bar = StatusBar::new();
        status_bar.update(facts("a.rs"));
        drawn(&mut status_bar, 20, 1);

        status_bar.update(facts("a.rs"));
        assert!(!status_bar.is_dirty());

        status_bar.update(Facts {
            column: 8,
            ..facts("a.rs")
        });
        assert!(status_bar.is_dirty(), "the cursor moved");
    }

    #[test]
    fn a_message_takes_the_whole_row_until_it_is_cleared() {
        let mut status_bar = StatusBar::new();
        status_bar.update(facts("a.rs"));
        status_bar.show(MessageKind::Error, "unknown action `x`");
        assert_eq!(status_bar.message(), Some("unknown action `x`"));

        status_bar.clear_message();

        assert_eq!(status_bar.message(), None);
    }

    #[test]
    fn an_info_message_is_drawn_as_info_and_an_error_as_an_error() {
        let content_of = |kind| {
            let mut status_bar = StatusBar::new();
            status_bar.show(kind, "x");
            drawn(&mut status_bar, 4, 1).row(0)[0].style.content
        };

        assert_eq!(content_of(MessageKind::Info), Content::Info);
        assert_eq!(content_of(MessageKind::Error), Content::Error);
    }

    #[test]
    fn no_room_is_no_text() {
        let mut status_bar = StatusBar::new();
        status_bar.update(facts("a.rs"));

        assert!(drawn(&mut status_bar, 5, 0).iter().next().is_none());
        assert!(drawn(&mut status_bar, 0, 3).iter().next().is_none());
    }
}
