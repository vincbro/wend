# UI research for `wend-ui` (TODO 11a, research step)

Working notes, not part of `TODO.md`. Delete or fold into the design when `wend-ui` exists.
Written 2026-12-14. Helix was read from the local checkout. The rest came from web pages, and
the gaps are listed at the end: do not treat a point as verified unless it says so.

## What wend needs

- A terminal grid of integer cells. No sub-cell sizes, no fonts, no pixels.
- Several overlays at once (list over log, confirmation over a picker, completion over the buffer).
- Floats anchored to a cell (hover, completion), flipped or clamped to stay on screen.
- Modal keymaps: the same `Esc` can leave insert mode or close a frame.
- No per-frame allocation and no `RefCell`. Owners keep their elements and take `&mut`.
- Everything deterministic, so it can be fuzzed against invariants.

## Helix compositor (read from source)

`helix-term/src/compositor.rs`, `ui/popup.rs`, `ui/overlay.rs`.

- `Vec<Box<dyn Component>>`, drawn first to last, so the last is on top.
- Input goes from the top layer down. A layer answers `Consumed` or `Ignored`, each with an
  optional `FnOnce(&mut Compositor, &mut Context)` callback. The callbacks run after the walk,
  which is how a layer pushes or pops layers without borrowing the stack it sits in.
- Layers are found with `type_name()` strings and `Any` downcasts (`find`, `find_id`, `remove_type`).
- `required_size(viewport) -> Option<(w, h)>` lets a parent fit a child. The child may ask for
  more than the viewport so the parent can scroll.
- `Popup` keeps an anchor position and a bias (`Above` or `Below`), ignored when it doesn't fit.
  It has hard-coded `MIN_HEIGHT`, `MAX_HEIGHT` and `MAX_WIDTH`.
- The cursor comes from the topmost layer that has one.
- Focus does not exist apart from "the top layer gets the key".

Take: the `Consumed` / `Ignored` outcome, the walk from the top, the anchor with a preferred
side that flips, `required_size` as a measure step, and the cursor from the top layer.
Leave: owning the elements in the stack (the editor then can't hold its own search box), finding
layers by type name, and callbacks that mutate the stack (a returned outcome does the same job
when the owner reads it).

## Clay (README read; the algorithm pages were not reachable)

- Immediate mode: the tree is declared again each frame, layout runs in `EndLayout`, and the
  output is a flat array of render commands (rect, text, border, clip start/end).
- Static arena, no `malloc` per frame (about 3.5 MB for 8192 elements, from the README).
- Sizing per axis: `FIXED`, `FIT` (children plus padding and gaps, up to a max), `GROW` (fill
  what is left, up to a max), `PERCENT` (of the parent minus padding and gaps), with min and max.
- Elements have string ids, with an index form for loops. Duplicate ids misbehave.
- Scroll offsets are kept by the library between frames. Hover uses the previous frame's bounds.
- Floating elements don't affect their parent or siblings, and have a z-index. They attach to
  the parent, the root, or an element by id, with an attach point on each side plus an offset.
  A pointer capture mode says whether clicks pass through. Clipping to the parent is optional.
- Weak spots: no multi-threading, the text measure callback is hot, and last-frame hit tests.

From memory, not from the pages: the layout runs in passes, sizing along X, wrapping text,
sizing along Y, then positions. This should be confirmed in `clay.h` before copying it.

Take: the four sizes with min/max, the flat arena, floats that don't disturb their siblings,
attach points, z-order, and commands that come out bottom to top.
Leave: string ids and hashing (wend's ids are small integers handed out by the owner), pixel
floats, and transitions.

## Taffy (docs.rs read, taffy 0.16)

- CSS flexbox, grid and block. A high-level `TaffyTree` that owns storage and cache, and a
  low-level API of traits (`LayoutPartialTree`, `CacheTree`) for a tree of your own.
- Every node has a per-node cache keyed by the layout inputs (known size, available space, run mode).
- Not read: whether the algorithms allocate inside. Assume they might until measured.

Take: only the idea of a measure pass apart from a place pass.
Leave: the CSS style model, `calc`, grid and out-of-flow handling. A cell grid doesn't need
them, and the generality costs more than the whole layout in wend is worth.

## egui (README and `Memory` docs read; the `Order` page was a 404)

- Focus is an `Id`: `request_focus`, `surrender_focus`, `had_focus_last_frame`, and Tab order
  through `interested_in_focus`. `set_focus_lock_filter` says which keys (Tab, arrows, Escape)
  a focused widget keeps instead of losing focus. That is the same question as wend's
  insert-mode `Esc`.
- `set_modal_layer` limits focus to that layer and the ones above it. `layer_id_at(pos)` is
  the topmost layer at a point.
- The sizing paradox: a window needs its content's size, the content needs the window's place.
  egui reuses last frame's size (one frame of jitter) or runs a second pass.

Take: ids for focus, a modal layer that limits focus, and "which keys does this element keep".
Leave: the second pass and the jitter. wend can measure first because `Element::rows(cols, max)`
already is a measure step. egui itself is pixel and mesh based, so nothing else carries over.

## Ratatui (docs read)

- Rect math per call: `Layout::split` with `Length`, `Percentage`, `Ratio`, `Min`, `Max`, `Fill`
  and a `Flex` mode. A Cassowary solver underneath. When constraints conflict the answer is an
  arbitrary near solution. Nesting is the way to get complex layouts.
- Popups: render `Clear` over the area, then the popup. There is no focus and no layer stack;
  the app keeps its own focus enum.

Take: `Fill` and `Min`/`Max` as the vocabulary, and clearing the cells under a float.
Leave: a constraint solver. A conflict that has no defined answer breaks "deterministic and fuzzable".

## GPUI (not read)

Every GPUI source page was a 404, so nothing here is verified. From a search result only: an
element goes through three phases, layout (asks Taffy), prepaint (records its bounds as a hitbox
for the event router) and paint. The part worth checking is the prepaint phase, since a place
where hit areas are registered is what `wend-ui` would need once the mouse comes in.
`deferred` and `anchored` and the focus handle code still have to be read in the Zed repo.

## What this points to for `wend-ui`

1. **Layout is not a solver.** Two axes, one direction per container, `Fixed` / `Fit` / `Grow` /
   `Percent` with min and max, and a measure step for text (`rows(cols, max)` as today). The
   integer split of leftover cells needs one written rule for the remainder, so the result is
   the same every time. Invariant to fuzz: children never overflow the parent.
2. **Flat arena.** Nodes in one `Vec`, parent and child as indices, cleared and reused each
   frame. Ids are small and given by the owner, so no hashing.
3. **Floats are separate from the tree.** An attach point on the anchor, an attach point on the
   float, an offset, a preferred side that flips when it doesn't fit, then a clamp to the screen.
   They come out above the base tree by z-order.
4. **The stack decides who gets the key.** The top frame first, then the element in it by `&mut`.
   The outcome is `Consumed`, `PassThrough` or `Close`, as already decided. A modal frame stops
   the walk, a pass-through one lets it continue to the layer below.
5. **Focus is an id inside the top frame.** Add egui's "keys this element keeps" idea so that an
   insert-mode box keeps `Esc` and a normal-mode box lets the frame close.
6. **The output stays small.** Commands say "this element, in this rect, clipped to that" and
   core draws the element into the `Frame`. `wend-ui` never sees text or styles.
7. **Hit testing waits.** The mouse is "left for later" in 11a, so the hit-test output can be a
   second step after the layout works, using the previous frame's boxes as Clay does.

## Gaps to close before the design is final

- Clay's pass order, from `clay.h`.
- GPUI's `anchored`, `deferred` and focus handle, from the Zed repo.
- Whether to keep Helix's "cursor comes from the top layer" rule, or put the cursor in the stack
  frame's outcome.
