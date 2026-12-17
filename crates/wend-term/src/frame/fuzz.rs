//! Drives a frame with random calls and checks its invariants after each one (S-INVARIANTS).

use proptest::{collection, prelude::*};

use super::{Cell, CellPosition, Frame, Grapheme, Layer};
use crate::{frame::Area, style::Style};

/// One public call on a frame, with its arguments. Positions are taken modulo the area, since a
/// position outside it is a panic the docs promise.
#[derive(Debug, Clone)]
enum Call {
    Write {
        col: u16,
        row: u16,
        character: char,
        layer: u8,
        covered: bool,
    },
    PutCursor {
        col: u16,
        row: u16,
        layer: u8,
    },
    PutCursorOver {
        col: u16,
        row: u16,
        layer: u8,
        cols: u16,
    },
    SetCursorShown(bool),
    FinishCursor,
    Clear,
    Resize(Area),
}

/// Any size a terminal reports, from no cells at all to a big one.
fn area() -> impl Strategy<Value = Area> {
    (0..=150u16, 0..=40u16).prop_map(|(cols, rows)| Area::new(cols, rows))
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        6 => (any::<u16>(), any::<u16>(), prop_oneof![Just('a'), Just('漢'), Just(' '), any::<char>()], 0..3u8, any::<bool>())
            .prop_map(|(col, row, character, layer, covered)| Call::Write { col, row, character, layer, covered }),
        2 => (any::<u16>(), any::<u16>(), 0..3u8).prop_map(|(col, row, layer)| Call::PutCursor { col, row, layer }),
        2 => (any::<u16>(), any::<u16>(), 0..3u8, any::<u16>())
            .prop_map(|(col, row, layer, cols)| Call::PutCursorOver { col, row, layer, cols }),
        1 => any::<bool>().prop_map(Call::SetCursorShown),
        2 => Just(Call::FinishCursor),
        1 => Just(Call::Clear),
        2 => area().prop_map(Call::Resize),
    ]
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(
        start in area(),
        calls in collection::vec(call(), 0..60),
    ) {
        let mut frame = Frame::new(start, None);
        frame.check_invariants();
        for call in calls {
            match call {
                Call::Write { col, row, character, layer, covered } => {
                    let area = frame.area();
                    if area.is_empty() {
                        continue;
                    }
                    let pos = CellPosition::new(col % area.cols, row % area.rows);
                    let cell = Cell {
                        grapheme: Grapheme::from_char(character),
                        layer: Layer::BOTTOM.lift(layer),
                        covered,
                        ..Cell::default()
                    };
                    let before = frame.get(pos).layer;
                    frame.write(pos, cell);
                    prop_assert!(
                        frame.get(pos).layer >= before,
                        "a write never lowers the layer of a cell"
                    );
                    prop_assert!(
                        before > cell.layer || frame.get(pos).layer == cell.layer,
                        "a write on the same layer or a higher one lands"
                    );
                }
                Call::PutCursor { col, row, layer } => {
                    let area = frame.area();
                    if area.is_empty() {
                        continue;
                    }
                    frame.put_cursor(CellPosition::new(col % area.cols, row % area.rows), Layer::BOTTOM.lift(layer));
                }
                Call::PutCursorOver { col, row, layer, cols } => {
                    let area = frame.area();
                    if area.is_empty() {
                        continue;
                    }
                    let pos = CellPosition::new(col % area.cols, row % area.rows);
                    frame.put_cursor_over(pos, Layer::BOTTOM.lift(layer), Style::NONE, cols);
                }
                Call::SetCursorShown(is_shown) => frame.set_cursor_shown(is_shown),
                Call::FinishCursor => {
                    frame.finish_cursor();
                    prop_assert!(frame.is_cursor_finished(), "nothing is left to do");
                }
                Call::Clear => frame.clear(),
                Call::Resize(area) => frame.resize(area),
            }
            frame.check_invariants();
            prop_assert_eq!(
                frame.iter().count(),
                frame.area().len(),
                "iter walks every cell of the area once"
            );
        }
    }
}
