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

proptest! {
    /// Drawing the boxes that need it over a grid that is kept is the same as drawing all of them
    /// on a blank one, after every frame, including one that follows the screen being lost.
    #[test]
    fn drawing_only_what_changed_gives_what_drawing_everything_does(
        frames in collection::vec(frame(), 0..30),
    ) {
        let mut changes = Changes::new(Fixed::ONE);
        let mut kept = blank();
        for frame in frames {
            if frame.lost {
                kept = blank();
                changes.invalidate();
            }
            changes.begin();
            for (at, shown) in frame.boxes.iter().enumerate() {
                if let Some(shown) = shown {
                    changes.mark(Id::new(u32::try_from(at).unwrap_or(0)), rect(*shown), shown.revision);
                }
            }
            changes.finish();

            for damage in changes.damage() {
                for cell in covered(*damage) {
                    kept[cell] = None;
                }
            }
            for (at, shown) in frame.boxes.iter().enumerate() {
                if let Some(shown) = shown && changes.needs_drawing(rect(*shown)) {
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
        }
    }
}
