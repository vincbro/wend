//! Ways for an overlay to come in and leave, to pick between before one is in the editor. `:`
//! opens a box the size of the command line and `f` one the size of the shell, since what feels
//! right for three rows may not for thirty. `s` is the next way, `[` and `]` change how long it
//! takes to come in, `{` and `}` how long it takes to leave, and `Esc` closes.

use std::time::Duration;

use az::SaturatingAs;
use wend_term::{
    event::{Key, KeyCode},
    frame::{Area, Rect as Cells},
    style::Style,
    units,
};
use wend_ui::{Align, Animator, Easing, Fixed, Id, Layout, Size, Spec};

use crate::{
    paint::{Border, Painter, clipped},
    palette,
    scene::Scene,
};

const WINDOW: Id = Id::new(1);
/// How far the window has come, in rows of whatever its way of coming in moves.
const TRAVEL: Id = Id::new(10);

const OPEN: Duration = Duration::from_millis(140);
const CLOSE: Duration = Duration::from_millis(90);
/// How much one press changes a length by.
const NUDGE: Duration = Duration::from_millis(20);
const LONGEST: Duration = Duration::from_millis(2000);

/// How a window comes in. It leaves the same way backwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Way {
    /// Its top edge is in place and the rest is revealed downward.
    Drop,
    /// It opens out from its middle row, up and down.
    Unfold,
    /// All of it slides up the last few rows to its place.
    Rise,
    /// All of it slides up from under the screen.
    FromBottom,
    /// It is just there, to compare the others against.
    AtOnce,
}

/// How far below its place a window that rises begins.
const RISE: u16 = 4;

impl Way {
    const fn name(self) -> &'static str {
        match self {
            Self::Drop => "drop",
            Self::Unfold => "unfold",
            Self::Rise => "rise",
            Self::FromBottom => "from the bottom",
            Self::AtOnce => "at once",
        }
    }

    const fn next(self) -> Self {
        match self {
            Self::Drop => Self::Unfold,
            Self::Unfold => Self::Rise,
            Self::Rise => Self::FromBottom,
            Self::FromBottom => Self::AtOnce,
            Self::AtOnce => Self::Drop,
        }
    }

    /// How far a window that ends up at `full` moves on its way there, in a scene of `area`.
    fn travel(self, full: Cells, area: Cells) -> u16 {
        match self {
            Self::Drop => full.area.rows,
            // Each of its two edges goes half the way
            Self::Unfold => full.area.rows.div_ceil(2),
            Self::Rise => RISE,
            Self::FromBottom => (area.row + area.area.rows).saturating_sub(full.row),
            Self::AtOnce => 0,
        }
    }

    /// The window when it has `left` rows to go to be at `full`, which may reach past the screen.
    fn at(self, full: Cells, left: u16) -> Cells {
        let rows = full.area.rows;
        match self {
            Self::Drop => full.split_top(rows.saturating_sub(left)).0,
            Self::Unfold => {
                let above = left.min(rows / 2);
                let shown = rows.saturating_sub(above + left);
                Cells::new(full.col, full.row + above, Area::new(full.area.cols, shown))
            }
            Self::Rise | Self::FromBottom | Self::AtOnce => {
                Cells::new(full.col, full.row.saturating_add(left), full.area)
            }
        }
    }

    /// Whether what is in the window moves with it, and isn't uncovered where it stands.
    const fn carries(self) -> bool {
        matches!(self, Self::Rise | Self::FromBottom)
    }
}

/// Which of the two windows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Command,
    Shell,
}

const COMMAND: &[&str] = &["> w"];
const SHELL: &[&str] = &[
    "   Compiling wend-term v0.1.0",
    "   Compiling wend-ui v0.1.0",
    "   Compiling wend-core v0.1.0",
    "   Compiling wend v0.1.0",
    "    Finished `test` profile in 4.21s",
    "     Running unittests src/lib.rs",
    "",
    "running 6 tests",
    "test editor::a_file_opens ... ok",
    "test editor::a_key_moves_the_cursor ... ok",
    "test editor::a_save_writes_the_text ... ok",
    "test overlay::esc_closes_the_top ... ok",
    "test overlay::the_search_opens ... ok",
    "test scratch::the_gutter_fits ... ok",
    "",
    "test result: ok. 6 passed; 0 failed",
];

const FILE: &[&str] = &[
    "use std::io;",
    "",
    "fn main() -> io::Result<()> {",
    "    let mut editor = Editor::new();",
    "    loop {",
    "        let input = events.next()?;",
    "        for output in editor.apply(input) {",
    "            frontend.handle(output)?;",
    "        }",
    "        if editor.is_done() {",
    "            return Ok(());",
    "        }",
    "    }",
    "}",
];

/// What there is of a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Window {
    None,
    /// It is open, on its way in or there already.
    Up(Kind),
    /// It was closed, and is on its way out or gone.
    Leaving(Kind),
}

pub(crate) struct Open {
    layout: Layout,
    animator: Animator,
    way: Way,
    opening: Duration,
    closing: Duration,
    window: Window,
    area: Cells,
}

impl Open {
    pub(crate) fn new() -> Self {
        Self {
            layout: Layout::new(),
            animator: Animator::new(),
            way: Way::Drop,
            opening: OPEN,
            closing: CLOSE,
            window: Window::None,
            area: Cells::new(0, 0, Area::new(0, 0)),
        }
    }

    /// Where a window of `kind` is once nothing moves.
    fn full(&mut self, kind: Kind) -> Cells {
        let size = match kind {
            Kind::Command => (Size::Percent(50), Size::units(3)),
            Kind::Shell => (Size::Percent(80), Size::Percent(70)),
        };
        let layout = &mut self.layout;
        layout.clear();
        let screen = Spec::column().size(Size::GROW, Size::GROW);
        layout.open(None, screen.main(Align::Center).cross(Align::Center));
        layout.leaf(WINDOW, Spec::row().size(size.0, size.1));
        layout.close();
        layout.solve(units::to_units(self.area), &mut ());
        layout.rect(WINDOW).map_or(self.area, units::to_cells)
    }

    fn open(&mut self, kind: Kind, now: Duration) {
        let travel = self.way.travel(self.full(kind), self.area);
        // One that is on its way out turns around where it is
        if self.window != Window::Up(kind) && self.window != Window::Leaving(kind) {
            self.animator.set(TRAVEL, units::of(travel));
        }
        self.window = Window::Up(kind);
        self.animator
            .animate(now, TRAVEL, Fixed::ZERO, self.opening, Easing::EaseOut);
    }

    fn close(&mut self, now: Duration) {
        let Window::Up(kind) = self.window else {
            return;
        };
        let travel = self.way.travel(self.full(kind), self.area);
        self.window = Window::Leaving(kind);
        self.animator.animate(
            now,
            TRAVEL,
            units::of(travel),
            self.closing,
            Easing::EaseOut,
        );
    }

    fn toggle(&mut self, kind: Kind, now: Duration) {
        if self.window == Window::Up(kind) {
            self.close(now);
        } else {
            self.open(kind, now);
        }
    }

    /// The window as it is now and as it ends up, none while there is nothing of it to see.
    fn shown(&mut self) -> Option<(Kind, Cells, Cells)> {
        let kind = match self.window {
            Window::Up(kind) => kind,
            Window::Leaving(kind) if self.animator.is_moving() => kind,
            Window::None | Window::Leaving(_) => return None,
        };
        let full = self.full(kind);
        let left = self.animator.value(TRAVEL).round().max(0).saturating_as();
        Some((kind, self.way.at(full, left), full))
    }
}

impl Scene for Open {
    fn name(&self) -> &'static str {
        "open"
    }

    fn enter(&mut self, _now: Duration) {
        *self = Self::new();
    }

    fn key(&mut self, key: Key, now: Duration) {
        let shorter = |length: Duration| length.saturating_sub(NUDGE);
        let longer = |length: Duration| (length + NUDGE).min(LONGEST);
        match key.code {
            KeyCode::Char(':') => self.toggle(Kind::Command, now),
            KeyCode::Char('f') => self.toggle(Kind::Shell, now),
            KeyCode::Esc => self.close(now),
            KeyCode::Char('s') => {
                self.way = self.way.next();
                // How far there is to go is another number for another way, so it starts closed
                self.window = Window::None;
            }
            KeyCode::Char('[') => self.opening = shorter(self.opening),
            KeyCode::Char(']') => self.opening = longer(self.opening),
            KeyCode::Char('{') => self.closing = shorter(self.closing),
            KeyCode::Char('}') => self.closing = longer(self.closing),
            _ => {}
        }
    }

    fn wants_escape(&self) -> bool {
        matches!(self.window, Window::Up(_))
    }

    fn step(&mut self, now: Duration, area: Cells) -> Option<Duration> {
        self.area = Cells::new(
            area.col,
            area.row,
            Area::new(area.area.cols, area.area.rows.saturating_sub(1)),
        );
        self.animator.step(now, units::CELL)
    }

    fn draw(&mut self, painter: &mut Painter<'_>, area: Cells) {
        let text = self.area;
        for (row, line) in (text.row..text.row + text.area.rows).zip(FILE) {
            painter.text(
                2,
                row,
                &clipped(line, text.area.cols.saturating_sub(2)),
                palette::DIM,
            );
        }
        if let Some((kind, window, full)) = self.shown() {
            let top = if self.way.carries() {
                window.row
            } else {
                full.row
            };
            draw_window(painter, kind, window, window.intersection(text), top);
        }
        let status = area.split_top(text.area.rows).1;
        painter.fill(status, Style::NONE);
        let line = format!(
            " {}   in {} ms  out {} ms   : small  f large  s next way  [ ] in  {{ }} out",
            self.way.name(),
            self.opening.as_millis(),
            self.closing.as_millis(),
        );
        painter.text(
            status.col,
            status.row,
            &clipped(&line, status.area.cols),
            palette::TITLE,
        );
    }
}

/// Draws what is `visible` of a window of `kind` that is at `window`, with what is in it laid
/// out from the row `top`.
fn draw_window(painter: &mut Painter<'_>, kind: Kind, window: Cells, visible: Cells, top: u16) {
    if visible.area.rows == 0 {
        return;
    }
    let (title, lines) = match kind {
        Kind::Command => ("command", COMMAND),
        Kind::Shell => ("shell", SHELL),
    };
    painter.fill(visible, Style::NONE);
    // One that the bottom of the screen cuts keeps its shape, with its last line under the screen
    let is_cut = visible != window;
    let rows = visible.area.rows + u16::from(is_cut);
    let outline = Cells::new(window.col, window.row, Area::new(window.area.cols, rows));
    painter.boxed(outline, Border::Rounded, palette::BORDER, title);
    let inside = outline.inset(1);
    let shown = inside.row..inside.row + inside.area.rows;
    let placed = (top + 1..)
        .zip(lines)
        .filter(|(row, _)| shown.contains(row));
    for (row, line) in placed {
        painter.text(
            inside.col,
            row,
            &clipped(line, inside.area.cols),
            Style::NONE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn area() -> Cells {
        Cells::new(0, 0, Area::new(100, 41))
    }

    fn scene(way: Way) -> Open {
        let mut scene = Open::new();
        scene.way = way;
        scene.step(Duration::ZERO, area());
        scene
    }

    /// Where the window is at `now`.
    fn window_at(scene: &mut Open, now: Duration) -> Option<Cells> {
        scene.step(now, area());
        scene.shown().map(|(_, window, _)| window)
    }

    #[test]
    fn every_way_ends_at_the_same_place() {
        let ways = [
            Way::Drop,
            Way::Unfold,
            Way::Rise,
            Way::FromBottom,
            Way::AtOnce,
        ];
        for way in ways {
            let mut scene = scene(way);
            scene.open(Kind::Shell, Duration::ZERO);

            let window = window_at(&mut scene, OPEN);

            assert_eq!(
                window,
                Some(Cells::new(10, 6, Area::new(80, 28))),
                "{way:?}"
            );
        }
    }

    #[test]
    fn a_drop_keeps_its_top_and_grows() {
        let mut scene = scene(Way::Drop);
        scene.open(Kind::Shell, Duration::ZERO);

        let window = window_at(&mut scene, OPEN / 3).unwrap();

        assert_eq!(window.row, 6);
        assert!((1..28).contains(&window.area.rows), "{window:?}");
    }

    #[test]
    fn an_unfold_has_as_much_over_its_middle_as_under() {
        let full = Cells::new(10, 6, Area::new(80, 28));

        assert_eq!(
            Way::Unfold.at(full, 10),
            Cells::new(10, 16, Area::new(80, 8))
        );
    }

    #[test]
    fn a_closed_window_is_gone_once_it_has_left() {
        let mut scene = scene(Way::Rise);
        scene.open(Kind::Command, Duration::ZERO);
        window_at(&mut scene, OPEN);

        scene.close(OPEN);

        assert!(
            window_at(&mut scene, OPEN + CLOSE / 3).is_some(),
            "it is seen leaving"
        );
        assert_eq!(window_at(&mut scene, OPEN + CLOSE), None);
    }

    #[test]
    fn nothing_is_asked_for_once_it_is_in() {
        let mut scene = scene(Way::Drop);
        scene.open(Kind::Shell, Duration::ZERO);

        assert_eq!(scene.step(OPEN, area()), None);
    }
}
