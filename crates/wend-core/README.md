# wend-core

The editor behind [wend](../../README.md), with no terminal attached.

It takes in an `Input`, updates its state, and leaves what it wants from the outside as `Output`s: a frame to draw, a file to read, a search to run. It never blocks and never touches the disk, so a frontend does those and answers with another `Input`.

## Example

Typing into the editor and reading the text back:

```rust
use wend_core::{
    config::Config,
    editor::Editor,
    input::{
        Input,
        key::{Key, KeyCode},
    },
};
use wend_term::frame::Area;
use wend_text::Mode;

let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
let press = |editor: &mut Editor, code| editor.apply(Input::Key(Key::new(code)));

press(&mut editor, KeyCode::Char('i'));
assert_eq!(editor.mode(), Mode::Insert);

for letter in "hello".chars() {
    press(&mut editor, KeyCode::Char(letter));
}
press(&mut editor, KeyCode::Esc);

assert_eq!(editor.mode(), Mode::Normal);
assert_eq!(editor.scratch().buffer().rope().to_string(), "hello");
```

## A frontend

The loop of a frontend is: apply what happened, do what the editor asks, draw.

```rust
use wend_core::{config::Config, editor::Editor, input::Input, output::Output};
use wend_term::frame::Area;

let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
editor.apply(Input::Resize(Area::new(120, 40)));

for output in editor.drain_outputs() {
    match output {
        Output::Read { path, .. } => println!("read {path:?}, answer with Input::File"),
        Output::Save { .. } => println!("write the text, answer with Input::Saved"),
        _ => {}
    }
}

let frame = editor.frame();
assert_eq!(frame.area(), Area::new(120, 40));
```

[`wend-cli`](../wend-cli/README.md) is the real one.
