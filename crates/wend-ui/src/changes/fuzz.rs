//! Marks random frames of boxes, draws only what `Changes` says needs it onto a grid that is kept,
//! and checks the grid is what drawing every box would give.

use proptest::{collection, prelude::*};

use super::*;

const COLS: i32 = 30;
const ROWS: i32 = 8;
const BOXES: usize = 5;

/// A box in a frame, in raw units so that its edges fall between cells too, with its revision.
#[derive(Debug, Clone, Copy)]
struct Shown {
    left: i32,
    top: i32,
    width: i32,
    height: i32,
    revision: u64,
}

/// One frame: which of the boxes are there, and whether what is on screen was lost before it.
#[derive(Debug, Clone)]
struct Frame {
    boxes: [Option<Shown>; BOXES],
    lost: bool,
}

fn shown() -> impl Strategy<Value = Option<Shown>> {
    let cells = |most: i32| -3 * 256..(most + 3) * 256;
    prop::option::weighted(
        0.8,
        (
            cells(COLS),
            cells(ROWS),
            0..12 * 256i32,
            0..5 * 256i32,
            0..3u64,
        )
            .prop_map(|(left, top, width, height, revision)| Shown {
                left,
                top,
                width,
                height,
                revision,
            }),
    )
}

fn frame() -> impl Strategy<Value = Frame> {
    (
        [shown(), shown(), shown(), shown(), shown()],
        prop::bool::weighted(0.1),
    )
        .prop_map(|(boxes, lost)| Frame { boxes, lost })
}

fn rect(shown: Shown) -> Rect {
    Rect::new(
        Fixed::from_raw(shown.left),
        Fixed::from_raw(shown.top),
        Fixed::from_raw(shown.width),
        Fixed::from_raw(shown.height),
    )
}

/// The cells of a grid, each with what was drawn last on it: the box and its revision.
type Grid = Vec<Option<(usize, u64)>>;

fn blank() -> Grid {
    vec![None; usize::try_from(COLS * ROWS).unwrap_or(0)]
}

/// The cells of the grid that `cells` covers.
fn covered(cells: Snapped) -> impl Iterator<Item = usize> {
    let end = |start: i32, length: u32| start.saturating_add_unsigned(length);
    (cells.top.max(0)..end(cells.top, cells.height).min(ROWS)).flat_map(move |row| {
        (cells.left.max(0)..end(cells.left, cells.width).min(COLS))
            .filter_map(move |col| usize::try_from(row * COLS + col).ok())
    })
}

fn paint(grid: &mut Grid, at: usize, shown: Shown) {
    for cell in covered(snap(rect(shown), Fixed::ONE)) {
        grid[cell] = Some((at, shown.revision));
    }
}

/// Checks that the grid that is kept is, after each of `frames`, what a blank one with every box
/// drawn on it would be.
fn check(frames: &[Frame]) -> Result<(), TestCaseError> {
    let mut changes = Changes::new(Fixed::ONE);
    let mut kept = blank();
    let mut before: [Option<Shown>; BOXES] = [None; BOXES];
    for frame in frames {
        if frame.lost {
            kept = blank();
            changes.invalidate();
        }
        changes.begin();
        for (at, shown) in frame.boxes.iter().enumerate() {
            let Some(shown) = shown else {
                continue;
            };
            // Only what the box shows: that it moved is for `Changes` to see
            let is_dirty = before[at].is_some_and(|before| before.revision != shown.revision);
            changes.mark(id(at), rect(*shown), is_dirty);
        }
        changes.finish();

        for left in changes.uncovered() {
            for cell in covered(*left) {
                kept[cell] = None;
            }
        }
        for (at, shown) in frame.boxes.iter().enumerate() {
            if let Some(shown) = shown
                && changes.needs_drawing(id(at))
            {
                paint(&mut kept, at, *shown);
            }
        }

        let mut whole = blank();
        for (at, shown) in frame.boxes.iter().enumerate() {
            if let Some(shown) = shown {
                paint(&mut whole, at, *shown);
            }
        }
        prop_assert_eq!(&kept, &whole);
        before = frame.boxes;
    }
    Ok(())
}

fn id(at: usize) -> Id {
    Id::new(u32::try_from(at).unwrap_or(0))
}

/// A start, and then one box changed at a time, so most of the boxes stay where they are, under
/// and over the one that changes.
fn evolving() -> impl Strategy<Value = Vec<Frame>> {
    (frame(), collection::vec((0..BOXES, shown()), 0..30)).prop_map(|(first, edits)| {
        let mut frames = vec![first];
        for (at, edit) in edits {
            let mut next = frames[frames.len() - 1].clone();
            next.boxes[at] = edit;
            next.lost = false;
            frames.push(next);
        }
        frames
    })
}

proptest! {
    /// Drawing the boxes that need it onto the frame before is the same as drawing all of them on
    /// a blank one, including after the frame before was lost.
    #[test]
    fn drawing_only_what_needs_it_gives_what_drawing_everything_does(
        frames in collection::vec(frame(), 0..30),
    ) {
        check(&frames)?;
    }

    /// The same when one box changes at a time, which leaves boxes that overlap and don't change.
    #[test]
    fn drawing_only_what_needs_it_is_right_when_one_box_changes_at_a_time(
        frames in evolving(),
    ) {
        check(&frames)?;
    }
}
