# wend-widgets

The components wend's interface is built from. Each takes the data it shows and settings of its
own, draws into a `wend_term` canvas, and knows nothing of documents, language servers or the
config files.

- `keys`: the trees of key combos, the `Keymap` that walks them and the commands at their leaves.
  A component is given its trees ready-made and hands back the id of what isn't its own to do.
- `text_box`: what a text box is asked to do.
- `notifications`: the messages that slide in at the top right, and their history.
- `window`: where a bordered window is on the screen.
- `outline`, `divider`, `text`: what a component too small for a text box draws with.

A key tree binds combos to commands, and a keymap walks it a key at a time:

```rust
use wend_term::event::{Key, KeyCode};
use wend_text::Mode;
use wend_widgets::keys::{Binding, Command, CommandId, KeyPattern, KeyTrees, Keymap};

let quit = Command::Owner(CommandId::new(0));
let g = Key::new(KeyCode::Char('g'));
let q = Key::new(KeyCode::Char('q'));

let mut trees = KeyTrees::default();
let binding = Binding {
    commands: Box::new([quit]),
    description: "quit",
};
assert!(trees.normal.insert(&[KeyPattern::Key(g), KeyPattern::Key(q)], binding));

let mut keymap = Keymap::new(trees);
assert!(keymap.press(Mode::Normal, g).is_empty(), "g waits for the next key");
assert_eq!(keymap.press(Mode::Normal, q), [quit]);
```
