//! Where the boxes that float next to the cursor are: the box of what is wrong there, the box of
//! docs and the menu of completions, all solved in one layout so every rect is known before
//! anything is drawn.

use wend_term::{
    frame::{Area, CellPosition, Rect},
    units,
};
use wend_ui::{Fixed, Float, Id, Layout, Size, Source, Spec};

use super::hover::HoverOverlay;

/// The text the cursor is in, which the boxes are kept inside.
const TEXT: Id = Id::new(0);
const CURSOR: Id = Id::new(1);

/// Which box a float is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Floating {
    Hover,
    Docs,
    Menu,
}

impl Floating {
    const fn id(self) -> Id {
        match self {
            Self::Hover => Id::new(2),
            Self::Docs => Id::new(3),
            Self::Menu => Id::new(4),
        }
    }
}

/// A box that may be floated, and whether it is shown.
pub(super) type Entry<'a> = (Floating, bool, &'a mut HoverOverlay);

/// The boxes that are to be floated, and where the cursor is.
struct Boxes<'a, 'b> {
    boxes: &'a mut [Entry<'b>],
    cursor: Rect,
}

impl Boxes<'_, '_> {
    fn of(&mut self, id: Id) -> Option<&mut HoverOverlay> {
        let (_, _, overlay) = self.boxes.iter_mut().find(|(which, ..)| which.id() == id)?;
        Some(&mut **overlay)
    }
}

impl Source for Boxes<'_, '_> {
    fn width(&mut self, id: Id) -> Fixed {
        self.of(id).map_or(Fixed::ZERO, |overlay| overlay.width())
    }

    fn height(&mut self, id: Id, width: Fixed) -> Fixed {
        self.of(id)
            .map_or(Fixed::ZERO, |overlay| overlay.height(width))
    }

    fn anchor(&mut self, id: Id, _owner: wend_ui::Rect) -> Option<wend_ui::Rect> {
        (id == CURSOR).then(|| units::to_units(self.cursor))
    }
}

/// Where the layout placed each cursor-anchored box, none when it was left out or had no room.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(super) struct Placed {
    pub(super) hover: Option<Rect>,
    pub(super) docs: Option<Rect>,
    pub(super) menu: Option<Rect>,
}

/// Floats each of `boxes` below the cursor `at`, or above it where there is more room, inside
/// `text`, and returns where each landed. A box is left out when there is no cursor or no room.
pub(super) fn place(
    layout: &mut Layout,
    anchor: Option<(CellPosition, Rect)>,
    boxes: &mut [Entry<'_>],
) -> Placed {
    let Some((at, text)) = anchor else {
        return Placed::default();
    };
    layout.clear();
    let area = units::to_units(text);
    layout.open(None, Spec::row().size(Size::GROW, Size::GROW));
    let text_box = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();
    let cursor = layout.anchor(CURSOR, text_box);
    for (which, is_shown, overlay) in boxes.iter_mut() {
        if !*is_shown {
            continue;
        }
        if let Some(spec) = overlay.spec(text.area) {
            layout.float(which.id(), cursor, Float::below(), spec);
        }
    }
    let cursor = Rect::new(at.col, at.row, Area::new(1, 1));
    layout.solve(area, &mut Boxes { boxes, cursor });
    let mut placed = Placed::default();
    for (which, is_shown, _) in boxes.iter() {
        let rect = layout
            .rect(which.id())
            .map(units::to_cells)
            .filter(|_| *is_shown);
        match which {
            Floating::Hover => placed.hover = rect,
            Floating::Docs => placed.docs = rect,
            Floating::Menu => placed.menu = rect,
        }
    }
    placed
}

#[cfg(test)]
mod tests {
    use wend_term::theme::Tag;

    use super::*;
    use crate::config::Config;

    fn hover(text: &str, config: &Config) -> HoverOverlay {
        let mut overlay = HoverOverlay::new(config).unwrap();
        overlay.set(text, &[], Tag::Border, None);
        overlay
    }

    fn placed(at: CellPosition, text: Rect, lines: &str) -> Option<Rect> {
        let mut overlay = hover(lines, &Config::default());
        place(
            &mut Layout::new(),
            Some((at, text)),
            &mut [(Floating::Hover, true, &mut overlay)],
        )
        .hover
    }

    #[test]
    fn a_box_at_the_edge_of_the_columns_there_are_does_not_overflow() {
        let text = Rect::new(0, 0, Area::new(20, 10));
        placed(CellPosition::new(0, u16::MAX), text, "hello");
        placed(
            CellPosition::new(u16::MAX, 2),
            Rect::new(u16::MAX, 0, Area::new(20, 10)),
            "hello",
        );
    }

    #[test]
    fn a_box_with_the_cursor_left_of_the_text_stays_inside_it() {
        let text = Rect::new(5, 0, Area::new(15, 10));

        let rect = placed(CellPosition::new(1, 2), text, "hi").expect("there is room");

        assert!(rect.col >= 5, "got {rect:?}");
    }

    #[test]
    fn a_box_is_below_the_cursor_where_there_is_room() {
        let text = Rect::new(0, 0, Area::new(40, 20));

        let rect = placed(CellPosition::new(3, 2), text, "hi").expect("there is room");

        assert_eq!(rect.row, 3, "got {rect:?}");
    }

    #[test]
    fn no_cursor_leaves_the_boxes_out() {
        let mut overlay = hover("hi", &Config::default());
        let placed = place(
            &mut Layout::new(),
            None,
            &mut [(Floating::Docs, true, &mut overlay)],
        );
        assert_eq!(placed.docs, None);
    }
}
