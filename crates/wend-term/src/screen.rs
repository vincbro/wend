//! The terminal: what it shows, how to change it with the fewest bytes, and how to take it over
//! and give it back.

use std::io::{self, Write};

use crossterm::{
    Command, QueueableCommand, cursor,
    style::{self, Attribute, Color as CrosstermColor},
    terminal,
};

use crate::{
    frame::{Area, Cell, CellPosition, Frame, Layer},
    style::{Color, Modifiers, Style, Underline},
};

/// The most cells that are printed over again, when they are the same as what is there, instead
/// of moving the draw head over them. A move forward is four bytes, so more than three cost more.
const MOST_REPRINTED: u16 = 3;

/// Holds what the terminal shows, and writes the fewest bytes that turn it into the next frame.
///
/// It also holds what it has told the terminal about the style, the draw head and the cursor, so
/// the next frame goes on from there and writes nothing for what is already so.
#[derive(Debug, Default)]
pub struct Screen {
    /// The frame the terminal shows, none before the first one and after `invalidate`.
    shown: Option<Frame>,
    /// What the terminal has been told, none when it isn't known.
    terminal: Option<Terminal>,
    /// The bytes of the frame being drawn, kept so that their memory is reused.
    bytes: Vec<u8>,
    /// The two ways to change a style, kept to pick the shorter.
    delta: Vec<u8>,
    all: Vec<u8>,
}

/// What the terminal has been told so far.
#[derive(Debug, Clone, Copy)]
struct Terminal {
    /// What its next glyph is drawn with.
    style: Style,
    /// Where it draws the next glyph, none when that isn't certain. To the terminal this is its
    /// cursor, but cursor here always means the user's, which is the frame's.
    draw_head: Option<CellPosition>,
    /// Whether its cursor shows, none when that isn't certain.
    is_cursor_shown: Option<bool>,
}

impl Screen {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// The frame the terminal shows, none until one is presented.
    #[must_use]
    pub fn shown(&self) -> Option<&Frame> {
        self.shown.as_ref()
    }

    /// Forgets what the terminal shows and has been told, for when something else has changed
    /// it: the next frame draws every cell. Returns the frame it showed, which is free to draw
    /// into again.
    pub fn invalidate(&mut self) -> Option<Frame> {
        self.terminal = None;
        self.shown.take()
    }

    /// Writes to `writer` what turns what the terminal shows into `frame`, and keeps `frame` as
    /// what it shows. Nothing is written when they are the same.
    ///
    /// Returns the frame that was shown before, brought up to date while the two are compared: it
    /// shows what `frame` shows, with every cell on the bottom layer. It can be cleared and drawn
    /// from scratch, or drawn onto where something changed and nowhere else. None when no frame
    /// was shown.
    ///
    /// # Errors
    ///
    /// If `writer` fails. The terminal may then show half of the frame, so the screen forgets
    /// what it shows and the next frame draws every cell.
    pub fn present(&mut self, frame: Frame, writer: &mut impl Write) -> io::Result<Option<Frame>> {
        debug_assert!(
            frame.is_cursor_finished(),
            "whoever draws with `put_cursor_over` calls `finish_cursor` before the frame is shown"
        );
        let mut old = self.shown.take();
        // The cells of a frame of another size don't line up with these
        let previous = old.as_mut().filter(|old| old.area() == frame.area());
        let was_compared = previous.is_some();
        if !was_compared && let Some(terminal) = &mut self.terminal {
            // A resize moves the draw head
            terminal.draw_head = None;
        }
        self.bytes.clear();
        let mut painter = Painter {
            bytes: &mut self.bytes,
            delta: &mut self.delta,
            all: &mut self.all,
            terminal: self.terminal,
        };
        painter.paint(previous, &frame);
        painter.place_cursor(&frame);
        self.terminal = painter.terminal;
        match &mut old {
            Some(old) if was_compared => old.copy_cursor_from(&frame),
            Some(old) => old.copy_from(&frame),
            None => {}
        }
        if !self.bytes.is_empty() {
            // Terminals that support it hold the frame back until it is whole, so a half-drawn
            // one never shows. The others ignore it.
            let written = writer
                .write_all(BEGIN_UPDATE)
                .and_then(|()| writer.write_all(&self.bytes))
                .and_then(|()| writer.write_all(END_UPDATE))
                .and_then(|()| writer.flush());
            if let Err(error) = written {
                drop(self.invalidate());
                return Err(error);
            }
        }
        self.shown = Some(frame);
        Ok(old)
    }
}

const BEGIN_UPDATE: &[u8] = b"\x1b[?2026h";
const END_UPDATE: &[u8] = b"\x1b[?2026l";

/// Writes the bytes that draw a frame, and follows what they do to the terminal.
struct Painter<'a> {
    bytes: &'a mut Vec<u8>,
    delta: &'a mut Vec<u8>,
    all: &'a mut Vec<u8>,
    terminal: Option<Terminal>,
}

impl Painter<'_> {
    /// Draws every cell of `frame` that isn't what `previous`, which is on the terminal, has, and
    /// makes `previous` the same as `frame` on the way.
    fn paint(&mut self, mut previous: Option<&mut Frame>, frame: &Frame) {
        for row in 0..frame.area().rows {
            let shown = previous
                .as_deref_mut()
                .map(|previous| previous.row_mut(row));
            self.paint_row(frame.row(row), shown, row);
        }
    }

    /// Draws the cells of row `row` that aren't what `shown`, the same row on the terminal, has.
    fn paint_row(&mut self, cells: &[Cell], mut shown: Option<&mut [Cell]>, row: u16) {
        for (col, cell) in (0..).zip(cells) {
            let was_shown = shown
                .as_deref_mut()
                .is_some_and(|shown| sync(&mut shown[usize::from(col)], cell));
            if cell.covered || was_shown {
                continue;
            }
            let at = CellPosition::new(col, row);
            let mut terminal = self.terminal.take().unwrap_or_else(|| self.start());
            self.move_to(&mut terminal, cells, at);
            self.set_style(&mut terminal, cell.style);
            self.print(&mut terminal, cell, at, cells.len());
            self.terminal = Some(terminal);
        }
    }

    /// The terminal when nothing is known of it: a reset makes its style certain.
    fn start(&mut self) -> Terminal {
        write_style(self.bytes, Style::default());
        Terminal {
            style: Style::default(),
            draw_head: None,
            is_cursor_shown: None,
        }
    }

    /// Shows the cursor where `frame` has it, or hides it when `frame` shows none. A terminal
    /// shows its cursor at the draw head, so that is moved there, and the cells have to be drawn
    /// by now.
    fn place_cursor(&mut self, frame: &Frame) {
        let cursor = frame.shown_cursor();
        let Some(mut terminal) = self.terminal.take() else {
            return;
        };
        if let Some(at) = cursor
            && terminal.draw_head != Some(at)
        {
            self.queue(cursor::MoveTo(at.col, at.row));
            terminal.draw_head = Some(at);
        }
        let is_shown = cursor.is_some();
        if terminal.is_cursor_shown != Some(is_shown) {
            if is_shown {
                self.queue(cursor::Show);
            } else {
                self.queue(cursor::Hide);
            }
            terminal.is_cursor_shown = Some(is_shown);
        }
        self.terminal = Some(terminal);
    }

    /// Puts the draw head at `at`, in the cheapest way. `cells` is the row it is in.
    fn move_to(&mut self, terminal: &mut Terminal, cells: &[Cell], at: CellPosition) {
        let Some(from) = terminal.draw_head else {
            self.queue(cursor::MoveTo(at.col, at.row));
            terminal.draw_head = Some(at);
            return;
        };
        if from == at {
            return;
        }
        if from.row == at.row && from.col < at.col {
            let gap = at.col - from.col;
            let between = &cells[usize::from(from.col)..usize::from(at.col)];
            // A few cells that are already as they should be are cheaper to print than to skip
            if gap <= MOST_REPRINTED
                && between
                    .iter()
                    .all(|cell| is_ascii(cell) && cell.style == terminal.style)
            {
                self.reprint(between);
            } else {
                self.queue(cursor::MoveRight(gap));
            }
        } else {
            self.queue(cursor::MoveTo(at.col, at.row));
        }
        terminal.draw_head = Some(at);
    }

    /// Changes the terminal's style to `style`, in the shorter of changing what differs and
    /// setting all of it.
    fn set_style(&mut self, terminal: &mut Terminal, style: Style) {
        let previous = terminal.style;
        if style == previous {
            return;
        }
        self.delta.clear();
        write_delta(self.delta, previous, style);
        // Colors alone are the shortest as they are, a modifier that goes may be shorter as a reset
        if style.modifiers != previous.modifiers || style.underline != previous.underline {
            self.all.clear();
            write_style(self.all, style);
            if self.all.len() < self.delta.len() {
                self.bytes.extend_from_slice(self.all);
                terminal.style = style;
                return;
            }
        }
        self.bytes.extend_from_slice(self.delta);
        terminal.style = style;
    }

    /// Prints the glyphs of `cells` again, which are as they are on the terminal.
    fn reprint(&mut self, cells: &[Cell]) {
        for cell in cells {
            self.bytes
                .extend_from_slice(cell.grapheme.as_str_sanitize().as_bytes());
        }
    }

    /// Prints the glyph of `cell`, which is at `at` in a row of `cols` cells.
    fn print(&mut self, terminal: &mut Terminal, cell: &Cell, at: CellPosition, cols: usize) {
        self.bytes
            .extend_from_slice(cell.grapheme.as_str_sanitize().as_bytes());
        // The terminal advances the draw head by what it thinks a glyph is wide, so only plain
        // ASCII, which it can't disagree on, keeps the position. One in the last column leaves
        // the draw head waiting to wrap, which isn't a position either.
        terminal.draw_head = (is_ascii(cell) && usize::from(at.col) + 1 < cols)
            .then(|| CellPosition::new(at.col + 1, at.row));
    }

    fn queue(&mut self, command: impl Command) {
        self.bytes.queue(command).expect("a Vec takes any write");
    }
}

/// Whether `cell` prints as one printable ASCII character, which every terminal draws as one cell.
fn is_ascii(cell: &Cell) -> bool {
    !cell.covered && cell.grapheme.as_str_sanitize().len() == 1
}

/// Makes `shown` the same as `cell`, on the bottom layer, and returns whether it already looked
/// the same.
fn sync(shown: &mut Cell, cell: &Cell) -> bool {
    let was_shown = unchanged(cell, shown);
    if was_shown {
        shown.layer = Layer::BOTTOM;
    } else {
        *shown = Cell {
            layer: Layer::BOTTOM,
            ..*cell
        };
    }
    was_shown
}

/// Returns whether `cell` looks the same as the `shown` one. The layer is left out, because
/// it only decides which writes win and not what is drawn.
fn unchanged(cell: &Cell, shown: &Cell) -> bool {
    cell.grapheme == shown.grapheme && cell.style == shown.style && cell.covered == shown.covered
}

/// What the terminal shows a missing color as.
fn color_or_default(color: Option<Color>) -> CrosstermColor {
    color.map_or(CrosstermColor::Reset, Color::to_crossterm)
}

/// The attribute of the line under the text of `style`, which the modifier and the kind of line
/// both draw.
fn line(style: Style) -> Option<Attribute> {
    style.underline.map(Underline::attribute).or_else(|| {
        style
            .modifiers
            .contains(Modifiers::UNDERLINE)
            .then_some(Attribute::Underlined)
    })
}

/// Writes the whole of `style`, from a reset, so only what is set is written.
fn write_style(out: &mut Vec<u8>, style: Style) {
    queue_to(out, style::SetAttribute(Attribute::Reset));
    if style.background.is_some() {
        queue_to(
            out,
            style::SetBackgroundColor(color_or_default(style.background)),
        );
    }
    if style.foreground.is_some() {
        queue_to(
            out,
            style::SetForegroundColor(color_or_default(style.foreground)),
        );
    }
    for attribute in style.modifiers.attributes() {
        queue_to(out, style::SetAttribute(attribute));
    }
    // After the modifiers, so it takes the place of the plain underline of one
    if let Some(attribute) = style.underline.map(Underline::attribute) {
        queue_to(out, style::SetAttribute(attribute));
    }
    if style.underline_color.is_some() {
        queue_to(
            out,
            style::SetUnderlineColor(color_or_default(style.underline_color)),
        );
    }
}

/// Writes what changes the style of the terminal from `previous` to `style`, turning modifiers
/// off one by one and not by a reset.
fn write_delta(out: &mut Vec<u8>, previous: Style, style: Style) {
    let intensity = Modifiers::BOLD.union(Modifiers::DIM);
    let others = |style: Style| style.modifiers.without(Modifiers::UNDERLINE);
    // One attribute turns bold and dim off together, so what is kept of them is set again
    let intensity_off = others(previous)
        .without(others(style))
        .intersects(intensity);
    if intensity_off {
        queue_to(out, style::SetAttribute(Attribute::NormalIntensity));
    }
    for (_, modifier, on, off) in Modifiers::ALL {
        if modifier == Modifiers::UNDERLINE {
            continue;
        }
        let had = previous.modifiers.contains(modifier)
            && !(intensity_off && intensity.contains(modifier));
        let wants = style.modifiers.contains(modifier);
        if wants && !had {
            queue_to(out, style::SetAttribute(on));
        } else if had && !wants {
            queue_to(out, style::SetAttribute(off));
        }
    }
    if line(previous) != line(style) {
        queue_to(
            out,
            style::SetAttribute(line(style).unwrap_or(Attribute::NoUnderline)),
        );
    }
    if style.background != previous.background {
        queue_to(
            out,
            style::SetBackgroundColor(color_or_default(style.background)),
        );
    }
    if style.foreground != previous.foreground {
        queue_to(
            out,
            style::SetForegroundColor(color_or_default(style.foreground)),
        );
    }
    if style.underline_color != previous.underline_color {
        queue_to(
            out,
            style::SetUnderlineColor(color_or_default(style.underline_color)),
        );
    }
}

fn queue_to(out: &mut Vec<u8>, command: impl Command) {
    out.queue(command).expect("a Vec takes any write");
}

/// Puts the terminal in raw mode on the alternate screen, and restores it when dropped,
/// so an early `?` return can't leave the user's shell broken.
#[derive(Debug)]
pub struct TerminalGuard;

impl TerminalGuard {
    pub fn enter() -> io::Result<Self> {
        terminal::enable_raw_mode()?;
        // Created before anything else can fail, so a failure below still restores
        let guard = Self;
        io::stdout()
            .queue(terminal::EnterAlternateScreen)?
            .queue(cursor::Hide)?
            .flush()?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// Best effort, it runs while we are already failing so errors are ignored. Safe to
/// call more than once.
pub fn restore_terminal() {
    let mut stdout = io::stdout();
    drop(
        stdout
            .queue(cursor::Show)
            .and_then(|stdout| stdout.queue(terminal::LeaveAlternateScreen))
            .and_then(Write::flush),
    );
    drop(terminal::disable_raw_mode());
}

/// How many columns and rows the terminal has.
///
/// # Errors
///
/// If the size can't be read, as when there is no terminal.
pub fn size() -> io::Result<Area> {
    let window = terminal::window_size()?;
    Ok(Area::new(window.columns, window.rows))
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU16;

    use proptest::{collection, option, prelude::*};

    use super::*;
    use crate::frame::Grapheme;

    const RED: Option<Color> = Some(Color::rgb(255, 0, 0));
    const BLUE: Option<Color> = Some(Color::rgb(0, 0, 255));

    fn colored(foreground: Option<Color>) -> Style {
        Style {
            foreground,
            ..Style::NONE
        }
    }

    fn with(modifiers: Modifiers) -> Style {
        Style {
            modifiers,
            ..Style::NONE
        }
    }

    /// A frame of one row with `text` in it, one glyph to a cell, all in `style`.
    fn row(text: &str, style: Style) -> Frame {
        let cols = u16::try_from(text.chars().count()).unwrap();
        let mut frame = Frame::new(Area::new(cols, 1), None);
        for (col, glyph) in (0..).zip(text.chars()) {
            let cell = Cell {
                grapheme: Grapheme::from_char(glyph),
                style,
                ..Cell::default()
            };
            frame.write(CellPosition::new(col, 0), cell);
        }
        frame
    }

    fn plain(text: &str) -> Frame {
        row(text, Style::NONE)
    }

    /// What `screen` writes to show `frame`.
    fn written(screen: &mut Screen, frame: Frame) -> String {
        let mut bytes = Vec::new();
        screen.present(frame, &mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    /// What showing `frame` over `previous` writes.
    fn drawn(frame: Frame, previous: Frame) -> String {
        let mut screen = Screen::new();
        written(&mut screen, previous);
        written(&mut screen, frame)
    }

    /// The text `bytes` prints, without the escape sequences that move and color it.
    fn printed(bytes: &str) -> String {
        let mut text = String::new();
        let mut chars = bytes.chars();
        while let Some(c) = chars.next() {
            if c == '\x1b' {
                // An escape sequence ends with a letter, or a symbol like `~` or `@`
                chars
                    .by_ref()
                    .find(|&end| end.is_ascii_alphabetic() || end == '~');
            } else {
                text.push(c);
            }
        }
        text
    }

    #[test]
    fn without_a_previous_frame_every_cell_is_drawn() {
        assert_eq!(printed(&written(&mut Screen::new(), plain("abcd"))), "abcd");
    }

    #[test]
    fn a_frame_like_the_one_shown_writes_nothing() {
        assert_eq!(
            drawn(plain("abcd"), plain("abcd")),
            "",
            "not even the marks that hold a frame back"
        );
    }

    #[test]
    fn only_the_cell_that_changed_is_drawn_after_a_move_to_it() {
        let bytes = drawn(plain("abXd"), plain("abcd"));

        assert_eq!(printed(&bytes), "X", "the rest is left alone");
        assert!(
            bytes.contains("\x1b[1;3H"),
            "a move to the third column: {bytes:?}"
        );
    }

    #[test]
    fn cells_that_changed_next_to_each_other_share_one_move() {
        let bytes = drawn(plain("aXYd"), plain("abcd"));

        assert_eq!(printed(&bytes), "XY");
        assert!(bytes.contains("\x1b[1;2H"), "a move to the first of them");
        assert!(!bytes.contains("\x1b[1;3H"), "and none to the second");
    }

    #[test]
    fn a_few_unchanged_cells_between_two_changes_are_printed_not_moved_over() {
        let bytes = drawn(plain("XbcdY"), plain("abcde"));

        assert_eq!(printed(&bytes), "XbcdY", "three cells are cheaper to print");
        assert!(!bytes.contains('C'), "than a move forward: {bytes:?}");
    }

    #[test]
    fn more_unchanged_cells_than_a_move_costs_are_moved_over() {
        let bytes = drawn(plain("XbcdeY"), plain("abcdef"));

        assert_eq!(printed(&bytes), "XY");
        assert!(
            bytes.contains("\x1b[4C"),
            "a move forward by four: {bytes:?}"
        );
    }

    #[test]
    fn unchanged_cells_in_another_style_are_moved_over_not_printed() {
        let mut previous = row("abcde", colored(RED));
        previous.write(
            CellPosition::new(2, 0),
            Cell {
                grapheme: Grapheme::from_char('c'),
                style: colored(BLUE),
                ..Cell::default()
            },
        );
        let mut frame = row("XbcdY", colored(RED));
        frame.write(
            CellPosition::new(2, 0),
            Cell {
                grapheme: Grapheme::from_char('c'),
                style: colored(BLUE),
                ..Cell::default()
            },
        );

        let bytes = drawn(frame, previous);

        assert_eq!(printed(&bytes), "XY", "the blue one is not what is set");
    }

    #[test]
    fn a_cell_on_another_row_is_reached_with_an_absolute_move() {
        let mut previous = Frame::new(Area::new(3, 2), None);
        let mut frame = previous.clone();
        let cell = |glyph| Cell {
            grapheme: Grapheme::from_char(glyph),
            ..Cell::default()
        };
        previous.write(CellPosition::new(0, 0), cell('a'));
        frame.write(CellPosition::new(0, 0), cell('a'));
        frame.write(CellPosition::new(1, 1), cell('X'));

        let bytes = drawn(frame, previous);

        assert_eq!(printed(&bytes), "X");
        assert!(bytes.contains("\x1b[2;2H"), "{bytes:?}");
    }

    fn with_cursor(text: &str, col: u16) -> Frame {
        let mut frame = plain(text);
        frame.put_cursor(CellPosition::new(col, 0), Layer::BOTTOM);
        frame.set_cursor_shown(true);
        frame
    }

    #[test]
    fn the_cursor_is_moved_to_after_the_cells_and_shown() {
        let bytes = written(&mut Screen::new(), with_cursor("abcd", 1));

        assert!(
            bytes.ends_with("\x1b[1;2H\x1b[?25h\x1b[?2026l"),
            "{bytes:?}"
        );
    }

    #[test]
    fn a_cursor_that_only_moved_is_a_move_and_nothing_else() {
        let bytes = drawn(with_cursor("abcd", 2), with_cursor("abcd", 1));

        assert_eq!(bytes, "\x1b[?2026h\x1b[1;3H\x1b[?2026l");
    }

    #[test]
    fn a_cursor_that_stayed_writes_nothing() {
        assert_eq!(drawn(with_cursor("abcd", 1), with_cursor("abcd", 1)), "");
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "calls `finish_cursor`")]
    fn a_frame_whose_cursor_was_not_finished_is_a_bug() {
        let mut frame = plain("abcd");
        frame.put_cursor_over(CellPosition::new(1, 0), Layer::BOTTOM, Style::NONE, 1);

        written(&mut Screen::new(), frame);
    }

    #[test]
    fn a_cursor_that_went_away_is_hidden() {
        let bytes = drawn(plain("abcd"), with_cursor("abcd", 1));

        assert_eq!(bytes, "\x1b[?2026h\x1b[?25l\x1b[?2026l");
    }

    #[test]
    fn a_frame_of_another_size_is_drawn_whole() {
        let bytes = drawn(plain("abcd"), plain("ab"));

        assert_eq!(
            printed(&bytes),
            "abcd",
            "the old frame's cells don't line up"
        );
    }

    #[test]
    fn a_cell_that_stopped_being_covered_is_a_change() {
        let covered = Cell {
            covered: true,
            ..Cell::default()
        };

        assert!(
            !unchanged(&Cell::default(), &covered),
            "a blank and the covered half of a wide glyph look the same but aren't"
        );
    }

    #[test]
    fn the_second_frame_goes_on_in_the_style_the_first_ended_in() {
        let mut screen = Screen::new();
        written(&mut screen, row("abcd", colored(RED)));

        let bytes = written(&mut screen, row("abXd", colored(RED)));

        assert_eq!(
            bytes,
            format!("{}\x1b[1;3HX{}", "\x1b[?2026h", "\x1b[?2026l"),
            "a move and the glyph, with no reset and no color"
        );
    }

    #[test]
    fn the_first_frame_makes_the_terminals_style_certain_before_it_draws() {
        let bytes = written(&mut Screen::new(), plain("a"));

        assert!(
            bytes.starts_with("\x1b[?2026h\x1b[0m"),
            "a reset comes before everything else: {bytes:?}"
        );
        assert!(
            !bytes.contains("\x1b[49m") && !bytes.contains("\x1b[39m"),
            "and the colors it just reset aren't reset again: {bytes:?}"
        );
    }

    #[test]
    fn invalidating_draws_every_cell_again_from_a_reset() {
        let mut screen = Screen::new();
        written(&mut screen, plain("abcd"));
        screen.invalidate();

        let bytes = written(&mut screen, plain("abcd"));

        assert_eq!(printed(&bytes), "abcd");
        assert!(bytes.contains("\x1b[0m"), "{bytes:?}");
    }

    #[test]
    fn a_frame_the_writer_refused_is_drawn_again_in_whole() {
        struct Refuse;
        impl Write for Refuse {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        let mut screen = Screen::new();
        written(&mut screen, plain("abcd"));

        assert!(screen.present(plain("abXd"), &mut Refuse).is_err());

        assert!(
            screen.shown().is_none(),
            "what the terminal shows is unknown"
        );
        assert_eq!(printed(&written(&mut screen, plain("abXd"))), "abXd");
    }

    #[test]
    fn the_returned_frame_can_be_drawn_on_where_a_higher_layer_was() {
        let at = CellPosition::new(1, 0);
        let glyph = |glyph, layer| Cell {
            grapheme: Grapheme::from_char(glyph),
            layer,
            ..Cell::default()
        };
        let mut menu = plain("abc");
        menu.write(at, glyph('M', Layer::BOTTOM.lift(1)));
        let mut screen = Screen::new();
        let mut bytes = Vec::new();
        screen.present(menu.clone(), &mut bytes).unwrap();
        let mut buffer = screen.present(menu, &mut bytes).unwrap().unwrap();

        buffer.write(at, glyph('b', Layer::BOTTOM));

        assert_eq!(buffer.get(at).grapheme, Grapheme::from_char('b'));
    }

    #[test]
    fn present_returns_the_frame_that_was_shown_brought_up_to_date() {
        let mut screen = Screen::new();
        let mut bytes = Vec::new();

        assert!(screen.present(plain("ab"), &mut bytes).unwrap().is_none());
        let old = screen.present(plain("cd"), &mut bytes).unwrap().unwrap();

        assert_eq!(
            old.get(CellPosition::new(0, 0)).grapheme.as_str_sanitize(),
            "c"
        );
    }

    /// What it takes to change the terminal's style from `previous` to `style`.
    fn changed(previous: Style, style: Style) -> String {
        let mut screen = Screen::new();
        let mut bytes = Vec::new();
        // Both written as the only cell, so the terminal has the previous style
        screen.present(row("a", previous), &mut bytes).unwrap();
        bytes.clear();
        screen.present(row("b", style), &mut bytes).unwrap();
        String::from_utf8(bytes).unwrap()
    }

    #[test]
    fn a_color_change_writes_only_that_color() {
        let bytes = changed(colored(RED), colored(BLUE));

        assert!(bytes.contains("\x1b[38;2;0;0;255mb"), "{bytes:?}");
        assert!(!bytes.contains("\x1b[0m"), "no reset: {bytes:?}");
    }

    #[test]
    fn a_modifier_that_goes_is_turned_off_alone_when_that_is_shorter() {
        let bold_italic = with(Modifiers::BOLD.union(Modifiers::ITALIC));

        let bytes = changed(bold_italic, with(Modifiers::BOLD));

        assert!(bytes.contains("\x1b[23mb"), "{bytes:?}");
        assert!(!bytes.contains("\x1b[0m"), "bold stays on: {bytes:?}");
    }

    #[test]
    fn many_modifiers_that_go_are_a_reset_when_that_is_shorter() {
        let many = with(
            Modifiers::BOLD
                .union(Modifiers::ITALIC)
                .union(Modifiers::STRIKETHROUGH),
        );

        let bytes = changed(many, Style::NONE);

        assert!(bytes.contains("\x1b[0mb"), "{bytes:?}");
        assert!(!bytes.contains("\x1b[22m"), "{bytes:?}");
    }

    #[test]
    fn turning_bold_off_sets_dim_again_when_it_stays() {
        let both = with(Modifiers::BOLD.union(Modifiers::DIM));
        let colors = Style {
            foreground: RED,
            background: BLUE,
            ..both
        };
        let kept = Style {
            modifiers: Modifiers::DIM,
            ..colors
        };

        let bytes = changed(colors, kept);

        assert!(
            bytes.contains("\x1b[22m\x1b[2mb"),
            "one attribute turns both off, so dim is set again: {bytes:?}"
        );
    }

    #[test]
    fn a_line_that_goes_is_turned_off_and_its_color_reset() {
        let underlined = Style {
            underline: Some(Underline::Curly),
            underline_color: RED,
            foreground: BLUE,
            background: BLUE,
            ..Style::NONE
        };
        let kept = Style {
            underline: None,
            underline_color: None,
            ..underlined
        };

        let bytes = changed(underlined, kept);

        assert!(bytes.contains("\x1b[24m"), "{bytes:?}");
        assert!(bytes.contains("\x1b[59m"), "{bytes:?}");
    }

    #[test]
    fn the_plain_underline_modifier_and_the_line_are_one_line_to_the_terminal() {
        let modifier = with(Modifiers::UNDERLINE);
        let line = Style {
            underline: Some(Underline::Line),
            ..Style::NONE
        };

        let bytes = changed(modifier, line);

        assert!(
            !bytes.contains("\x1b[24m"),
            "the same line, so it isn't turned off: {bytes:?}"
        );
    }

    /// The cells of a frame: glyphs that are narrow, wide and combined, and a few styles.
    fn cell_strategy() -> impl Strategy<Value = (char, usize)> {
        (
            prop_oneof![
                4 => Just('a'),
                3 => Just('b'),
                3 => Just(' '),
                1 => Just('漢'),
                1 => Just('é'),
            ],
            0..6usize,
        )
    }

    /// The styles the oracle tells apart, which the parser understands.
    fn styles() -> [Style; 6] {
        [
            Style::NONE,
            colored(RED),
            Style {
                background: BLUE,
                ..Style::NONE
            },
            with(Modifiers::BOLD),
            with(Modifiers::DIM.union(Modifiers::ITALIC)),
            Style {
                foreground: BLUE,
                modifiers: Modifiers::BOLD.union(Modifiers::UNDERLINE),
                ..Style::NONE
            },
        ]
    }

    fn frame_of(cols: u16, rows: u16, cells: &[(char, usize)]) -> Frame {
        let styles = styles();
        let mut frame = Frame::new(Area::new(cols, rows), None);
        let mut cells = cells.iter().cycle();
        for row in 0..rows {
            let mut col = 0;
            while col < cols {
                let &(glyph, style) = cells.next().expect("cycled");
                col += put(
                    &mut frame,
                    CellPosition::new(col, row),
                    glyph,
                    styles[style],
                );
            }
        }
        frame
    }

    /// Writes `glyph` at `at`, and the covered half after it when it is wide and there is room.
    /// Returns how many cells it took.
    fn put(frame: &mut Frame, at: CellPosition, glyph: char, style: Style) -> u16 {
        let wide = glyph == '漢' && at.col + 1 < frame.area().cols;
        let glyph = if glyph == '漢' && !wide { 'a' } else { glyph };
        let grapheme = Grapheme::from_char(glyph);
        frame.write(
            at,
            Cell {
                grapheme,
                style,
                ..Cell::default()
            },
        );
        if !wide {
            return 1;
        }
        frame.write(
            CellPosition::new(at.col + 1, at.row),
            Cell {
                grapheme: Grapheme::blank(),
                style,
                covered: true,
                ..Cell::default()
            },
        );
        2
    }

    fn color_of(color: Option<Color>) -> vt100::Color {
        match color.map(Color::to_crossterm) {
            None => vt100::Color::Default,
            Some(CrosstermColor::Rgb {
                r: red,
                g: green,
                b: blue,
            }) => vt100::Color::Rgb(red, green, blue),
            Some(CrosstermColor::AnsiValue(index)) => vt100::Color::Idx(index),
            Some(other) => panic!("the oracle only knows rgb and indexed colors, not {other:?}"),
        }
    }

    /// Checks that the terminal `parser` has parsed shows `frame`.
    fn shows(parser: &vt100::Parser, frame: &Frame) -> Result<(), TestCaseError> {
        let Area { cols, rows } = frame.area();
        for row in 0..rows {
            for col in 0..cols {
                shows_cell(parser, frame.get(CellPosition::new(col, row)), (col, row))?;
            }
        }
        Ok(())
    }

    /// Checks that the terminal shows `cell` at `col` and `row`, in the ways the parser can tell.
    fn shows_cell(
        parser: &vt100::Parser,
        cell: &Cell,
        (col, row): (u16, u16),
    ) -> Result<(), TestCaseError> {
        let shown = parser
            .screen()
            .cell(row, col)
            .expect("the parser has the size of the frame");
        let at = format!("at {col},{row}");
        if cell.covered {
            prop_assert!(shown.is_wide_continuation(), "covered {at}");
            return Ok(());
        }
        let line =
            cell.style.underline.is_some() || cell.style.modifiers.contains(Modifiers::UNDERLINE);
        let has = |modifier| cell.style.modifiers.contains(modifier);
        prop_assert_eq!(
            shown.contents(),
            cell.grapheme.as_str_sanitize(),
            "glyph {}",
            at
        );
        prop_assert_eq!(
            shown.fgcolor(),
            color_of(cell.style.foreground),
            "foreground {}",
            at
        );
        prop_assert_eq!(
            shown.bgcolor(),
            color_of(cell.style.background),
            "background {}",
            at
        );
        prop_assert_eq!(shown.bold(), has(Modifiers::BOLD), "bold {}", at);
        prop_assert_eq!(shown.dim(), has(Modifiers::DIM), "dim {}", at);
        prop_assert_eq!(shown.italic(), has(Modifiers::ITALIC), "italic {}", at);
        prop_assert_eq!(shown.underline(), line, "underline {}", at);
        Ok(())
    }

    /// Checks that `returned` is `frame` as `present` hands it back: the same to look at, with
    /// every cell on the bottom layer.
    fn returns(returned: &Frame, frame: &Frame) -> Result<(), TestCaseError> {
        prop_assert_eq!(returned.area(), frame.area());
        prop_assert_eq!(returned.cursor(), frame.cursor());
        for ((at, cell), (_, shown)) in returned.iter().zip(frame.iter()) {
            prop_assert!(unchanged(cell, shown), "the cell at {:?}", at);
            prop_assert_eq!(cell.layer, Layer::BOTTOM, "the layer at {:?}", at);
        }
        Ok(())
    }

    proptest! {
        /// Frames shown one after the other leave the terminal showing the last, whatever the
        /// diff skipped, moved over or printed again.
        #[test]
        fn the_terminal_shows_each_frame_after_the_diffs_between_them(
            cols in 1..14u16,
            rows in 1..5u16,
            frames in collection::vec(collection::vec(cell_strategy(), 1..40), 1..8),
            forgets in collection::vec(any::<bool>(), 8),
            cursors in collection::vec(option::of((0..14u16, 0..5u16)), 8),
        ) {
            let mut screen = Screen::new();
            let size = |cells: u16| NonZeroU16::new(cells).expect("the strategy starts at one");
            let mut parser = vt100::Parser::new(size(rows), size(cols), 0);
            for ((frame, forget), cursor) in frames.iter().zip(forgets).zip(cursors) {
                let mut frame = frame_of(cols, rows, frame);
                if let Some((col, row)) = cursor {
                    frame.put_cursor(CellPosition::new(col % cols, row % rows), Layer::BOTTOM);
                    frame.set_cursor_shown(true);
                }
                if forget {
                    screen.invalidate();
                }
                let mut bytes = Vec::new();
                let returned = screen.present(frame.clone(), &mut bytes).unwrap();
                parser.process(&bytes);
                shows(&parser, &frame)?;
                prop_assert_eq!(parser.screen().hide_cursor(), cursor.is_none());
                if let Some(at) = frame.shown_cursor() {
                    prop_assert_eq!(parser.screen().cursor_position(), (at.row, at.col));
                }
                if let Some(returned) = returned {
                    returns(&returned, &frame)?;
                }
            }
        }
    }
}
