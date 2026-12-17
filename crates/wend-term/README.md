# wend-term

The terminal side of [wend](../../README.md): a `Frame` of cells to draw into, and a `Screen` that writes to the terminal only the cells that changed since the last frame. It knows nothing of the editor.

## Example

A `Screen` writes to anything that is `io::Write`, so this one draws into a `Vec`:

```rust
use wend_term::{
    frame::{Area, Cell, CellPosition, Frame, Grapheme},
    screen::Screen,
    style::{Color, Style},
};

let mut frame = Frame::new(Area::new(10, 1), None);
for (col, letter) in (0..).zip("hi".chars()) {
    let cell = Cell {
        grapheme: Grapheme::from_char(letter),
        style: Style {
            foreground: Some(Color::rgb(255, 160, 0)),
            ..Style::default()
        },
        ..Cell::default()
    };
    frame.write(CellPosition::new(col, 0), cell);
}

let mut screen = Screen::new();
let mut first = Vec::new();
screen.present(frame.clone(), &mut first).unwrap();
assert!(!first.is_empty());

// Nothing changed, so there are no cells to write
let mut second = Vec::new();
screen.present(frame, &mut second).unwrap();
assert!(second.len() < first.len());
```

## On a real terminal

The terminal's cursor is hidden unless a frame asks for it: give the frame a cursor with `put_cursor`, and `set_cursor_shown(true)`.

`TerminalGuard` puts the terminal in raw mode on the alternate screen, and restores it when dropped.

```rust,no_run
use std::io;

use wend_term::{
    event,
    frame::Frame,
    screen::{Screen, TerminalGuard, size},
};

fn main() -> io::Result<()> {
    let _guard = TerminalGuard::enter()?;
    let mut screen = Screen::new();
    screen.present(Frame::new(size()?, None), &mut io::stdout().lock())?;
    // Waits for a key or a resize, with no time limit
    event::read_timeout(None)?;
    Ok(())
}
```
