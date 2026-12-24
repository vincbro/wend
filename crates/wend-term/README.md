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

## A window drawn apart

A window can be drawn on a frame of its own and laid over the screen afterwards, only the rows of it that are shown so far, which is how it unfolds from its middle. Only what is above the bottom layer goes, and the cursor goes with it.

```rust
use wend_term::frame::{Area, Cell, CellPosition, Frame, Grapheme, Layer};

let window_layer = Layer::BOTTOM.lift(1);
let mut window = Frame::new(Area::new(4, 3), None);
let cell = Cell {
    grapheme: Grapheme::from_char('w'),
    layer: window_layer,
    ..Cell::default()
};
window.write(CellPosition::new(0, 0), cell);
window.put_cursor(CellPosition::new(0, 0), window_layer);

let mut screen = Frame::new(Area::new(4, 3), None);
screen.lay_over(&window, 0..2);

assert_eq!(screen.get(CellPosition::new(0, 0)).grapheme.as_str_sanitize(), "w");
assert_eq!(screen.cursor(), Some(CellPosition::new(0, 0)));

// What is in the rows left out is cut, and takes the cursor with it
let mut cut = Frame::new(Area::new(4, 3), None);
cut.lay_over(&window, 1..3);
assert_eq!(cut.cursor(), None);
```

## What an element says

An element doesn't pick colors. It says what a cell is, with a `Look` of `Tag`s, one for each layer a cell can have (the content, what is wrong with it, the current line, the selection, the cursor), and the `Canvas` it draws through asks the `Theme` how each tag is drawn. A theme change repaints nothing, and a cell stays small.

```rust
use wend_term::{
    canvas::{Canvas, Sketch},
    frame::{Area, CellPosition, Frame, Grapheme},
    style::{Color, Style},
    theme::{Look, Tag, Theme},
};

let red = Color::rgb(255, 0, 0);
let theme = Theme {
    keyword: Style {
        foreground: Some(red),
        ..Style::NONE
    },
    ..Theme::PLAIN
};

let mut frame = Frame::new(Area::new(4, 1), None);
let mut canvas = Canvas::root(&mut frame, &theme);
canvas.write(
    CellPosition::new(0, 0),
    Sketch {
        grapheme: Grapheme::from_char('f'),
        look: Look::from(Tag::Keyword),
        ..Sketch::default()
    },
);

assert_eq!(frame.get(CellPosition::new(0, 0)).style.foreground, Some(red));
```

## What covers a wait

Something that is waited for is covered with a spinner and a word. `cover` says what to write and where in the rect, and the consumer blanks the rect and writes it its own way, so every surface and overlay looks the same.

```rust
use wend_term::{cover, frame::Area};

let words = cover::cover(Area::new(21, 5), 0);

assert_eq!(words.text, "⠋ Loading");
assert_eq!((words.col, words.row), (6, 2));
```

## With wend-ui

[wend-ui](../wend-ui/README.md) lays out in units and knows of no cells. `units` goes between the two, one unit to a cell.

```rust
use wend_term::{
    frame::{Area, Rect},
    units,
};
use wend_ui::{Id, Layout, Size, Spec};

const ROW: Id = Id::new(1);

let screen = Rect::new(0, 0, Area::new(80, 24));
let mut layout = Layout::new();
layout.leaf(ROW, Spec::row().size(Size::GROW, Size::units(1)));
layout.solve(units::to_units(screen), &mut ());

let row = layout.rect(ROW).map(units::to_cells);
assert_eq!(row, Some(Rect::new(0, 0, Area::new(80, 1))));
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
