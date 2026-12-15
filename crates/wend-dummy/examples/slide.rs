//! The smallest program that animates and draws with `wend-ui` and `wend-term`: a box that
//! slides between the two sides of the window. Space sends it the other way, `q` ends it.
//!
//! Run it with `cargo run -p wend-dummy --example slide`.

use std::{
    io,
    time::{Duration, Instant},
};

use wend_term::{
    event::{self, Event, KeyCode},
    frame::{Cell, CellPosition, Frame, Grapheme},
    screen::{Screen, TerminalGuard, size},
    style::{Color, Style},
};
use wend_ui::{Animator, Easing, Fixed, Id, Rect, Snapped, snap};

/// The value that moves: where the box's left edge is, in units. A unit is a cell here.
const LEFT: Id = Id::new(0);
const BOX_WIDTH: i32 = 12;
const SLIDE: Duration = Duration::from_millis(600);

fn main() -> io::Result<()> {
    let _guard = TerminalGuard::enter()?; // raw mode and the alternate screen, put back on drop
    let mut screen = Screen::new(); // remembers what the terminal shows, and writes the difference
    let mut out = io::stdout().lock();
    let mut area = size()?;

    // wend-ui: time is a step. It is told the time since the run began, nothing else.
    let began = Instant::now();
    let mut animator = Animator::new();
    animator.set(LEFT, Fixed::ZERO);
    let mut at_right = false;

    loop {
        // 1. Step: take the animation to now, and learn when it next wants to be looked at.
        let wake = animator.step(began.elapsed(), Fixed::ONE); // 1 unit per grid step = a cell

        // 2. Layout: wend-ui gives rects of units, snap puts them on the grid of cells.
        let left = animator.value(LEFT);
        let rect = Rect::new(
            left,
            Fixed::from_units(2),
            Fixed::from_units(BOX_WIDTH),
            Fixed::from_units(3),
        );
        let cells = snap(rect, Fixed::ONE);

        // 3. Draw: a frame of cells, written to a position. Nothing is sent to the terminal yet.
        let mut frame = Frame::new(area, None);
        let style = Style {
            background: Some(Color::rgb(90, 120, 200)),
            ..Style::NONE
        };
        fill(&mut frame, cells, style);

        // 4. Present: wend-term diffs against what is on screen and writes only the change.
        //    A frame like the last one writes nothing at all.
        screen.present(frame, &mut out)?;

        // 5. Wait until the animation asked for, or for ever when nothing moves.
        let wait = wake.map(|wake| wake.saturating_sub(began.elapsed()));
        match event::read_timeout(wait)? {
            None => {} // the time came: step again
            Some(Event::Resize(resized)) => area = resized,
            Some(Event::Key(key)) => match key.code {
                KeyCode::Char('q') => return Ok(()),
                KeyCode::Char(' ') => {
                    // Retarget from where it is now: a box in the middle of a slide turns round
                    at_right = !at_right;
                    let far = i32::from(area.cols) - BOX_WIDTH;
                    let to = Fixed::from_units(if at_right { far } else { 0 });
                    animator.animate(began.elapsed(), LEFT, to, SLIDE, Easing::EaseInOut);
                }
                _ => {}
            },
        }
    }
}

/// Fills the cells `cells` covers with blanks in `style`, and leaves out what is off the frame.
fn fill(frame: &mut Frame, cells: Snapped, style: Style) {
    let area = frame.area();
    let cols = cells.left..cells.left.saturating_add_unsigned(cells.width);
    let rows = cells.top..cells.top.saturating_add_unsigned(cells.height);
    for row in rows.filter_map(|row| u16::try_from(row).ok()) {
        for col in cols.clone().filter_map(|col| u16::try_from(col).ok()) {
            let cell = Cell {
                grapheme: Grapheme::from_char(' '),
                style,
                ..Cell::default()
            };
            if col < area.cols && row < area.rows {
                frame.write(CellPosition::new(col, row), cell);
            }
        }
    }
}
