# wend-text

The text of [wend](../../README.md)'s text boxes, and nothing else: a rope with its clean copy and its version, a selection, motions, edits, the wrap and the viewport, and drawing the text into the cells of a frame. It takes commands, never keys, and knows no config, no key trees, no language server and no syntax.

A `Text` is in a mode (`Normal`, `Select` or `Insert`), which decides what a command does and how the cursor is drawn. A command is a `TextAction`, so a frontend or a box above this one turns its keys into them.

Everything that colours the text is a layer of `Paint`s, each a byte range and a style `Tag` of the theme: the syntax, what a language server finds wrong, the matches of a search and a preview's tint are all the same to the text, which follows them through its edits and merges them while it draws.

## Example

Typing into a text, and drawing it:

```rust
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, CellPosition, Frame, Rect},
    theme::Theme,
};
use wend_text::{
    Mode, TextAction,
    buffer::Buffer,
    text::{Direction, Motion, Text, TextSettings},
};

let rect = Rect::new(0, 0, Area::new(20, 3));
let mut text = Text::new(rect, TextSettings::default());
text.open_buffer(Buffer::from("hello"));

text.perform(TextAction::Motion(Motion::Word(Direction::Forward)));
text.perform(TextAction::Mode(Mode::Insert));
text.perform(TextAction::Insert('!'));
assert!(text.buffer().rope().to_string().contains('!'));

// Undo is a revert to the text at the last load or save
text.perform(TextAction::Revert);
assert_eq!(text.buffer().rope().to_string(), "hello");

let mut frame = Frame::new(rect.area, None);
text.render(rect, &mut Canvas::root(&mut frame, &Theme::PLAIN));
assert_eq!(frame.get(CellPosition::new(0, 0)).grapheme.as_str_sanitize(), "h");
```

## Paints

An owner sets a layer of paints, and the text keeps it in step with the text until the owner sets it again:

```rust
use wend_term::{frame::{Area, Rect}, theme::Tag};
use wend_text::{
    buffer::Buffer,
    text::{Paint, PaintSource, Text, TextSettings},
};

let mut text = Text::new(Rect::new(0, 0, Area::new(20, 3)), TextSettings::default());
text.open_buffer(Buffer::from("let x"));

let mut layer = vec![Paint { range: 0..3, tag: Tag::Keyword }];
text.set_paints(PaintSource::Words, &mut layer);
assert!(layer.is_empty(), "the text took the layer");
```

## Tests of what is built on it

The `testing` feature turns on `wend_text::text::testing`: the strategies for every call on a text, and the models that say what a text and its paints should hold, which the fuzz tests of the boxes made of a text use too. A build of wend leaves it out.
