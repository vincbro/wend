# wend-ui

The layout, layers and animation of [wend](../../README.md)'s interface, with no idea of a terminal. It works in units, and `snap` turns units into cells or pixels. It draws nothing: it says where things are, who gets a key and what has to be drawn again.

## Layout

A box is sized fixed, to fit what is in it, to grow into what is left, or as below.

```rust
use wend_ui::{Fixed, Id, Layout, Rect, Size, Spec};

const TEXT: Id = Id::new(1);
const STATUS: Id = Id::new(2);
let units = Fixed::from_units;

let mut layout = Layout::new();
layout.open(None, Spec { width: Size::GROW, height: Size::GROW, ..Spec::column() });
layout.leaf(TEXT, Spec { width: Size::GROW, height: Size::GROW, ..Spec::row() });
layout.leaf(STATUS, Spec { width: Size::GROW, height: Size::units(1), ..Spec::row() });
layout.close();

let screen = Rect::new(units(0), units(0), units(80), units(24));
// Nothing here is sized by what is in it, so there is nothing to measure
layout.solve(screen, &mut ());

assert_eq!(layout.rect(TEXT), Some(Rect::new(units(0), units(0), units(80), units(23))));
assert_eq!(layout.rect(STATUS), Some(Rect::new(units(0), units(23), units(80), units(1))));
```

A box can also be a percent of the box it is in, or fit what is in it and shrink when there isn't room.

```rust
use wend_ui::{Fixed, Id, Layout, Rect, Size, Source, Spec};

const QUERY: Id = Id::new(1);
const RESULTS: Id = Id::new(2);
let units = Fixed::from_units;

/// Ten results were found.
struct Found;

impl Source for Found {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::from_units(10)
    }
}

let shrink = Size::Shrink { min: Fixed::ZERO, max: Fixed::MAX };
let mut layout = Layout::new();
layout.open(None, Spec::column().size(Size::Percent(60), Size::GROW));
layout.leaf(QUERY, Spec::row().size(Size::GROW, Size::units(1)));
layout.leaf(RESULTS, Spec::row().size(Size::GROW, shrink));
layout.close();

layout.solve(Rect::new(units(0), units(0), units(80), units(8)), &mut Found);

// The query keeps its row, and the results get the seven that are left
assert_eq!(layout.rect(QUERY), Some(Rect::new(units(0), units(0), units(48), units(1))));
assert_eq!(layout.rect(RESULTS), Some(Rect::new(units(0), units(1), units(48), units(7))));
```

## Floating

A float is out of the flow and placed against something it depends on: a box, another float, or an anchor, which is a rect only you know and are asked for once the box it is part of has been solved. It flips to the side with more room and shrinks to what fits. If an anchor is nowhere, what depends on it isn't placed.

```rust
use wend_ui::{Align, Fixed, Float, Id, Insets, Layout, Rect, Size, Source, Spec};

const TEXT: Id = Id::new(1);
const CURSOR: Id = Id::new(2);
const HOVER: Id = Id::new(3);
const FIND: Id = Id::new(4);
let units = Fixed::from_units;

struct App {
    cursor: Option<Rect>,
}

impl Source for App {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::ZERO
    }

    fn anchor(&mut self, _id: Id, _text: Rect) -> Option<Rect> {
        self.cursor
    }
}

let mut layout = Layout::new();
let text = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
let cursor = layout.anchor(CURSOR, text);
let hover = layout.float(HOVER, cursor, Float::below(), Spec::row().size(Size::units(40), Size::units(15)));
let bottom = Float::inside(Align::Start, Align::End, Insets::all(Fixed::ONE));
layout.float(FIND, hover, bottom, Spec::row().size(Size::GROW, Size::units(1)));

let screen = Rect::new(units(0), units(0), units(80), units(24));
let mut app = App { cursor: Some(Rect::new(units(12), units(10), units(1), units(1))) };
layout.solve(screen, &mut app);
// It wanted 15 rows and there are 13 under the cursor
assert_eq!(layout.rect(HOVER), Some(Rect::new(units(12), units(11), units(40), units(13))));
assert_eq!(layout.rect(FIND), Some(Rect::new(units(13), units(22), units(38), units(1))));

// The cursor scrolled away, so the hover box goes, and the search in it with it
app.cursor = None;
layout.solve(screen, &mut app);
assert_eq!(layout.rect(HOVER), None);
assert_eq!(layout.rect(FIND), None);
```

A box that goes against a rect you already have needs no layout:

```rust
use wend_ui::{Fixed, Float, Id, Rect, Size, Spec};

let units = Fixed::from_units;
let screen = Rect::new(units(0), units(0), units(80), units(24));
let cursor = Rect::new(units(12), units(10), units(1), units(1));
let menu = Spec::row().size(Size::units(20), Size::units(6));
let at = Float::below().place(Id::new(1), cursor, screen, &menu, &mut ());
assert_eq!(at, Rect::new(units(12), units(11), units(20), units(6)));
```

## Layers

A key goes down the stack from the top until a layer consumes it. A modal layer lets nothing past it. A layer closes when it answers `Handled::Close`, when it has no use for an escape it closes on, or when it is told to with `close`, `close_top` or `close_all`.

```rust
use wend_ui::{Handled, Layer, Press, Stack};

let mut stack = Stack::new();
stack.push(Layer::new("editor"));
stack.push(Layer::new("search").modal().closing_on_escape());

let mut got_it = Vec::new();
let press = stack.press('x', false, |layer, _key| {
    got_it.push(*layer);
    Handled::Ignored
});
assert_eq!(press, Press::Ignored);
assert_eq!(got_it, ["search"], "the editor is under a modal layer");

let press = stack.press('\u{1b}', true, |_layer, _key| Handled::Ignored);
assert_eq!(press, Press::Closed);

// However it closed, it is handed over here, so cleaning up after it is written once
let mut closed = Vec::new();
stack.finish_closing(|layer| closed.push(layer));
assert_eq!(closed, ["search"]);

// A layer can say it is done itself, such as a picker on Enter
stack.push(Layer::new("picker").modal());
let press = stack.press('\n', false, |_layer, _key| Handled::Close);
assert_eq!(press, Press::Closed);

// To animate a layer out, start its exit and take it away once that is over
stack.begin_exits(|_layer| {});
stack.sweep(|_layer| true);
assert_eq!(stack.len(), 1);

// A layer on top stays over the ones pushed after it, and closing the rest leaves it
stack.push(Layer::new("notifications").on_top());
stack.push(Layer::new("search").modal());
assert_eq!(stack.layers().last().unwrap().content(), &"notifications");
stack.close_all();
stack.finish_closing(|_layer| {});
assert_eq!(stack.len(), 1);
```

## Focus

A layer with more than one box that takes keys owns a `Focus`: the boxes in the order Tab goes through them, and which has the keys. It says who, and the layer sends the key there.

```rust
use wend_ui::{Focus, Id};

const QUERY: Id = Id::new(1);
const RESULTS: Id = Id::new(2);
const PREVIEW: Id = Id::new(3);

let mut focus = Focus::new();
focus.set_order(&[QUERY, RESULTS, PREVIEW]);
assert_eq!(focus.current(), None);

// Tab goes round the order, and Shift-Tab goes back
assert_eq!(focus.focus_next(), Some(QUERY));
assert_eq!(focus.focus_next(), Some(RESULTS));
assert_eq!(focus.focus_previous(), Some(QUERY));
assert_eq!(focus.focus_previous(), Some(PREVIEW));

// A box that can't have the keys is refused, and a box that leaves takes the focus with it
assert!(!focus.focus(Id::new(9)));
focus.set_order(&[QUERY, RESULTS]);
assert_eq!(focus.current(), None);
```

## Drawing only what changed

Mark every box from the bottom up with whether it is dirty, and `Changes` says which to draw. A box that moved, appeared or was under one that closed is worked out for you.

```rust
use wend_ui::{Changes, Fixed, Id, Rect};

const TEXT: Id = Id::new(1);
const POPUP: Id = Id::new(2);
let units = Fixed::from_units;
let text = Rect::new(units(0), units(0), units(80), units(24));
let popup = Rect::new(units(10), units(5), units(20), units(3));

let mut changes = Changes::new(units(1));
changes.begin();
changes.mark(TEXT, text, true);
changes.mark(POPUP, popup, true);
changes.finish();

// Nothing happened
changes.begin();
changes.mark(TEXT, text, false);
changes.mark(POPUP, popup, false);
changes.finish();
assert!(!changes.needs_drawing(TEXT));

// The popup closed, so what was under it has to be drawn
changes.begin();
changes.mark(TEXT, text, false);
changes.finish();
assert!(changes.needs_drawing(TEXT));
```

## Animation

There is no clock in here. You tell the `Animator` what time it is, and it tells you when it wants to be called next, or `None` when nothing is moving.

```rust
use std::time::Duration;

use wend_ui::{Animator, Easing, Fixed, Id};

const WIDTH: Id = Id::new(1);
let cell = Fixed::from_units(1);

let mut animator = Animator::new();
animator.set(WIDTH, Fixed::ZERO);
animator.animate(Duration::ZERO, WIDTH, Fixed::from_units(40), Duration::from_millis(200), Easing::Linear);

assert!(animator.step(Duration::from_millis(100), cell).is_some());
assert_eq!(animator.value(WIDTH), Fixed::from_units(20));

assert!(animator.step(Duration::from_millis(200), cell).is_none());
assert_eq!(animator.value(WIDTH), Fixed::from_units(40));
```

A motion can wait before it starts, such as a box that slides in once the others have moved out of its way. A value is held until it is removed.

```rust
use std::time::Duration;

use wend_ui::{Animator, Easing, Fixed, Id};

const SLIDE: Id = Id::new(1);
let ms = Duration::from_millis;

let mut animator = Animator::new();
animator.set(SLIDE, Fixed::from_units(40));
animator.animate_after(ms(0), ms(180), SLIDE, Fixed::ZERO, ms(200), Easing::Linear);

animator.step(ms(180), Fixed::ONE);
assert_eq!(animator.value(SLIDE), Fixed::from_units(40), "it hasn't started");
animator.step(ms(280), Fixed::ONE);
assert_eq!(animator.value(SLIDE), Fixed::from_units(20));

animator.remove(SLIDE);
assert_eq!(animator.value(SLIDE), Fixed::ZERO);
assert_eq!(animator.step(ms(300), Fixed::ONE), None);
// The same answer without stepping, for after something was started
assert_eq!(animator.next_wake(), None);
```

A value can also spin, such as the frame of a spinner. It counts through its frames until it is stopped, and frames are counted from the start of the run, so everything that spins at one speed changes in the same step.

```rust
use std::{num::NonZeroU16, time::Duration};

use wend_ui::{Animator, Fixed, Id};

const SPINNER: Id = Id::new(1);
const FRAMES: [char; 4] = ['|', '/', '-', '\\'];
let ms = Duration::from_millis;

let mut animator = Animator::new();
animator.spin(ms(0), SPINNER, NonZeroU16::new(4).unwrap(), ms(100));

// Woken late, at 230, and the next frame is still at 300
assert_eq!(animator.step(ms(230), Fixed::ONE), Some(ms(300)));
assert_eq!(FRAMES[usize::try_from(animator.value(SPINNER).floor()).unwrap()], '-');

animator.stop(SPINNER);
assert_eq!(animator.step(ms(900), Fixed::ONE), None);
```

## Waiting

A `Loading` is for something that is waited for, a file that is read or an answer that is on its way. It shows a cover once the wait is long enough to notice, so a file that comes at once flashes nothing, and then spins it. It draws nothing: the consumer covers an element with it, or the whole screen, since the wait is the same.

```rust
use std::{num::NonZeroU16, time::Duration};

use wend_ui::Loading;

let ms = Duration::from_millis;
let mut loading = Loading::new(ms(150), ms(80), NonZeroU16::new(4).unwrap());

loading.start(ms(1000));
// It tells when it first looks different: when the cover is due
assert_eq!(loading.step(ms(1000)), Some(ms(1150)));
assert_eq!(loading.frame(), None);

assert_eq!(loading.step(ms(1150)), Some(ms(1230)));
assert_eq!(loading.frame(), Some(0));
assert!(loading.is_dirty());

// The answer came, and the cover goes
loading.stop();
assert_eq!(loading.frame(), None);
```
