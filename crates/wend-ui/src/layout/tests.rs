use super::{
    testing::{Extent, Measure},
    *,
};

const FIRST: Id = Id::new(1);
const SECOND: Id = Id::new(2);
const THIRD: Id = Id::new(3);
const ROOT: Id = Id::new(100);

fn units(left: i32, top: i32, width: i32, height: i32) -> Rect {
    Rect::new(
        Fixed::from_units(left),
        Fixed::from_units(top),
        Fixed::from_units(width),
        Fixed::from_units(height),
    )
}

/// Whole units, which is how most of these are written.
fn at(layout: &Layout, id: Id) -> (i32, i32, i32, i32) {
    let rect = layout.rect(id).expect("it was built");
    (
        rect.left.round(),
        rect.top.round(),
        rect.width.round(),
        rect.height.round(),
    )
}

/// What a leaf measures as: a size of its own, or nothing.
#[test]
fn a_row_gives_what_the_others_leave_to_the_one_that_grows() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::units(10), Size::GROW));
    layout.leaf(SECOND, Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(THIRD, Spec::row().size(Size::units(5), Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 100, 20), &mut ());

    assert_eq!(at(&layout, FIRST), (0, 0, 10, 20));
    assert_eq!(at(&layout, SECOND), (10, 0, 85, 20), "all of what is left");
    assert_eq!(at(&layout, THIRD), (95, 0, 5, 20));
}

#[test]
fn boxes_that_grow_share_the_room_equally_and_use_all_of_it() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    for number in 1..=3 {
        layout.leaf(Id::new(number), Spec::row().size(Size::GROW, Size::GROW));
    }
    layout.close();

    layout.solve(
        Rect::new(Fixed::ZERO, Fixed::ZERO, Fixed::from_raw(1000), Fixed::ONE),
        &mut (),
    );

    let widths: Vec<i32> = (1..=3)
        .map(|number| layout.rect(Id::new(number)).unwrap().width.raw())
        .collect();
    assert_eq!(
        widths.iter().sum::<i32>(),
        1000,
        "no bit of the room is lost"
    );
    assert!(
        widths.iter().all(|&width| (333..=334).contains(&width)),
        "{widths:?}"
    );
    let last = layout.rect(Id::new(3)).unwrap();
    assert_eq!(
        last.right(),
        Fixed::from_raw(1000),
        "so the last ends at the edge"
    );
}

#[test]
fn a_box_that_can_take_no_more_leaves_the_rest_to_the_others() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::grow_to(10), Size::GROW));
    layout.leaf(SECOND, Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(THIRD, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 100, 1), &mut ());

    assert_eq!(at(&layout, FIRST).2, 10);
    assert_eq!(at(&layout, SECOND).2, 45);
    assert_eq!(at(&layout, THIRD).2, 45);
}

#[test]
fn a_column_has_its_padding_and_the_gap_between_its_children() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::column()
            .size(Size::GROW, Size::GROW)
            .padding(Insets::all(Fixed::from_units(2)))
            .gap(Fixed::ONE),
    );
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::units(3)));
    layout.leaf(SECOND, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 40, 20), &mut ());

    assert_eq!(at(&layout, FIRST), (2, 2, 36, 3), "inside the padding");
    assert_eq!(
        at(&layout, SECOND),
        (2, 6, 36, 12),
        "after the gap, to the padding at the bottom"
    );
}

#[test]
fn a_box_that_fits_is_as_big_as_what_is_in_it() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::row()
            .gap(Fixed::from_units(2))
            .padding(Insets::all(Fixed::ONE)),
    );
    layout.leaf(FIRST, Spec::row());
    layout.leaf(SECOND, Spec::row());
    layout.close();
    let measure = |id: Id, _: Fixed| match id {
        FIRST => Extent::new(Fixed::from_units(6), Fixed::from_units(2)),
        _ => Extent::new(Fixed::from_units(4), Fixed::from_units(3)),
    };

    layout.solve(units(0, 0, 80, 24), &mut Measure(measure));

    assert_eq!(
        at(&layout, ROOT),
        (0, 0, 14, 5),
        "6 and 4 and a gap of 2, in a padding of 1, as tall as the tallest"
    );
    assert_eq!(at(&layout, FIRST), (1, 1, 6, 2));
    assert_eq!(at(&layout, SECOND), (9, 1, 4, 3));
}

#[test]
fn a_box_that_fits_stays_between_its_least_and_its_most() {
    let mut layout = Layout::new();
    let wide = Size::Fit {
        min: Fixed::from_units(10),
        max: Fixed::from_units(12),
    };
    layout.open(Some(ROOT), Spec::row().size(wide, Size::FIT));
    layout.leaf(FIRST, Spec::row());
    layout.close();
    let small = |_: Id, _: Fixed| Extent::new(Fixed::from_units(3), Fixed::ONE);
    layout.solve(units(0, 0, 80, 24), &mut Measure(small));
    assert_eq!(at(&layout, ROOT).2, 10, "no smaller than its least");

    layout.clear();
    layout.open(Some(ROOT), Spec::row().size(wide, Size::FIT));
    layout.leaf(FIRST, Spec::row());
    layout.close();
    let big = |_: Id, _: Fixed| Extent::new(Fixed::from_units(30), Fixed::ONE);
    layout.solve(units(0, 0, 80, 24), &mut Measure(big));
    assert_eq!(at(&layout, ROOT).2, 12, "and no bigger than its most");
}

#[test]
fn text_that_wraps_is_taller_when_it_is_narrower() {
    // Forty units of text: one row in forty or more, and as many rows as it takes in less
    let measure = |_: Id, width: Fixed| {
        let rows =
            40 / width.floor().clamp(1, 40) + i32::from(40 % width.floor().clamp(1, 40) != 0);
        Extent::new(Fixed::from_units(40), Fixed::from_units(rows))
    };
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::column().size(Size::units(10), Size::FIT));
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::FIT));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut Measure(measure));

    assert_eq!(at(&layout, FIRST), (0, 0, 10, 4), "40 in 10 is 4 rows");
    assert_eq!(at(&layout, ROOT).3, 4, "and what it is in is as tall");
}

#[test]
fn children_sit_where_the_box_says_when_there_is_room_left() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::row()
            .size(Size::units(50), Size::units(10))
            .main(Align::Center)
            .cross(Align::End),
    );
    layout.leaf(FIRST, Spec::row().size(Size::units(10), Size::units(4)));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(
        at(&layout, FIRST),
        (20, 6, 10, 4),
        "in the middle along it, at the bottom across it"
    );
}

#[test]
fn more_than_fits_overflows_and_every_box_keeps_its_size() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::row().size(Size::units(10), Size::units(1)),
    );
    layout.leaf(FIRST, Spec::row().size(Size::units(8), Size::units(1)));
    layout.leaf(SECOND, Spec::row().size(Size::units(8), Size::units(1)));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(at(&layout, FIRST), (0, 0, 8, 1));
    assert_eq!(
        at(&layout, SECOND),
        (8, 0, 8, 1),
        "past the end of the box, for whoever draws to cut"
    );
}

#[test]
fn an_editor_shaped_layout_follows_the_size_of_its_area() {
    let build = |layout: &mut Layout| {
        layout.clear();
        layout.open(Some(ROOT), Spec::column().size(Size::GROW, Size::GROW));
        layout.open(None, Spec::row().size(Size::GROW, Size::GROW));
        layout.leaf(FIRST, Spec::row().size(Size::units(5), Size::GROW));
        layout.leaf(SECOND, Spec::row().size(Size::GROW, Size::GROW));
        layout.close();
        layout.leaf(THIRD, Spec::row().size(Size::GROW, Size::units(1)));
        layout.close();
    };
    let mut layout = Layout::new();

    build(&mut layout);
    layout.solve(units(0, 0, 80, 24), &mut ());
    assert_eq!(at(&layout, FIRST), (0, 0, 5, 23), "the gutter");
    assert_eq!(at(&layout, SECOND), (5, 0, 75, 23), "the text");
    assert_eq!(
        at(&layout, THIRD),
        (0, 23, 80, 1),
        "the status bar under both"
    );

    build(&mut layout);
    layout.solve(units(0, 0, 120, 40), &mut ());
    assert_eq!(at(&layout, SECOND), (5, 0, 115, 39));
    assert_eq!(at(&layout, THIRD), (0, 39, 120, 1));
}

#[test]
fn the_area_is_where_the_root_begins() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(7, 3, 30, 10), &mut ());

    assert_eq!(at(&layout, FIRST), (7, 3, 30, 10));
}

#[test]
fn building_again_does_not_allocate_once_it_has_been_as_big_as_it_gets() {
    let mut layout = Layout::new();
    let build = |layout: &mut Layout| {
        layout.clear();
        layout.open(Some(ROOT), Spec::column().size(Size::GROW, Size::GROW));
        for number in 1..=20 {
            layout.leaf(
                Id::new(number),
                Spec::row().size(Size::GROW, Size::units(1)),
            );
        }
        layout.close();
        layout.solve(units(0, 0, 80, 24), &mut ());
    };
    build(&mut layout);
    let (nodes, placed) = (layout.nodes.capacity(), layout.placed.capacity());

    build(&mut layout);

    assert_eq!(
        (layout.nodes.capacity(), layout.placed.capacity()),
        (nodes, placed)
    );
    assert_eq!(layout.len(), 21);
}

#[test]
fn a_box_with_no_id_is_not_listed_and_an_unknown_id_has_no_rect() {
    let mut layout = Layout::new();
    layout.open(None, Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 10, 10), &mut ());

    assert_eq!(layout.placed().len(), 1);
    assert_eq!(layout.rect(SECOND), None);
}

#[test]
fn an_empty_layout_solves_to_nothing() {
    let mut layout = Layout::new();

    layout.solve(units(0, 0, 10, 10), &mut ());

    assert!(layout.is_empty() && layout.placed().is_empty());
}

/// A text that fills the screen, with a cursor in it, where `cursor` says.
struct Text {
    cursor: Option<Rect>,
    /// Where the text was when its cursor was asked for.
    asked_at: Option<Rect>,
}

impl Source for Text {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::ZERO
    }

    fn anchor(&mut self, _id: Id, owner: Rect) -> Option<Rect> {
        self.asked_at = Some(owner);
        self.cursor
    }
}

const TEXT: Id = Id::new(1);
const CURSOR: Id = Id::new(2);
const HOVER: Id = Id::new(3);
const FIND: Id = Id::new(4);

/// A hover box under the cursor of a text, and a search inside the bottom of the hover box.
fn hover_with_a_search(cursor: Option<Rect>) -> (Layout, Text) {
    let mut layout = Layout::new();
    let text = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    let cursor_in_it = layout.anchor(CURSOR, text);
    let size = Spec::row().size(Size::units(40), Size::units(15));
    let hover = layout.float(HOVER, cursor_in_it, Float::below(), size);
    let inside = Float::inside(Align::Start, Align::End, Insets::all(Fixed::ONE));
    let size = Spec::row().size(Size::GROW, Size::units(1));
    layout.float(FIND, hover, inside, size);
    let mut source = Text {
        cursor,
        asked_at: None,
    };
    layout.solve(units(0, 0, 80, 24), &mut source);
    (layout, source)
}

#[test]
fn an_anchor_is_asked_for_once_what_it_is_part_of_is_solved() {
    let (_, source) = hover_with_a_search(None);

    assert_eq!(source.asked_at, Some(units(0, 0, 80, 24)));
}

#[test]
fn a_float_is_placed_against_the_anchor_it_depends_on() {
    let (layout, _) = hover_with_a_search(Some(units(12, 10, 1, 1)));

    assert_eq!(at(&layout, HOVER), (12, 11, 40, 13));
}

#[test]
fn a_float_is_placed_against_the_float_it_depends_on() {
    let (layout, _) = hover_with_a_search(Some(units(12, 10, 1, 1)));

    assert_eq!(at(&layout, FIND), (13, 22, 38, 1));
}

#[test]
fn an_anchor_that_is_nowhere_leaves_everything_that_depends_on_it_unplaced() {
    let (layout, _) = hover_with_a_search(None);

    assert_eq!(layout.rect(HOVER), None);
    assert_eq!(
        layout.rect(FIND),
        None,
        "it depends on it through the hover box"
    );
}

#[test]
fn an_anchor_is_not_listed_with_the_boxes() {
    let (layout, _) = hover_with_a_search(Some(units(12, 10, 1, 1)));

    let listed: Vec<Id> = layout.placed().iter().map(|placed| placed.id).collect();
    assert_eq!(listed, [TEXT, HOVER, FIND]);
}

#[test]
fn a_float_built_inside_an_open_box_takes_no_room_in_it() {
    let mut layout = Layout::new();
    let row = layout.open(None, Spec::row().size(Size::units(10), Size::units(1)));
    layout.float(
        HOVER,
        row,
        Float::below(),
        Spec::row().size(Size::units(5), Size::units(3)),
    );
    layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(at(&layout, TEXT), (0, 0, 10, 1));
}

#[test]
fn a_float_is_kept_within_the_box_it_names() {
    let mut layout = Layout::new();
    let text = layout.leaf(TEXT, Spec::row().size(Size::units(30), Size::units(8)));
    let size = Spec::row().size(Size::units(50), Size::units(20));
    let inside = Float::inside(Align::Start, Align::Start, Insets::NONE);
    layout.float_within(HOVER, text, text, inside, size);

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(at(&layout, HOVER), (0, 0, 30, 8));
}

#[test]
fn a_float_that_fits_what_is_in_it_is_measured_at_the_width_it_got() {
    let mut layout = Layout::new();
    let screen = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    let narrow = Spec::row().size(
        Size::Fit {
            min: Fixed::ZERO,
            max: Fixed::from_units(10),
        },
        Size::FIT,
    );
    layout.float(
        HOVER,
        screen,
        Float::inside(Align::Start, Align::Start, Insets::NONE),
        narrow,
    );

    let measure = |_id, width: Fixed| {
        let rows = if width > Fixed::from_units(10) { 1 } else { 4 };
        Extent::new(Fixed::from_units(40), Fixed::from_units(rows))
    };
    layout.solve(units(0, 0, 80, 24), &mut Measure(measure));

    assert_eq!(at(&layout, HOVER), (0, 0, 10, 4));
}

#[test]
fn a_target_from_before_a_clear_places_nothing() {
    let mut layout = Layout::new();
    let stale = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    layout.clear();
    layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    layout.float(
        HOVER,
        stale,
        Float::below(),
        Spec::row().size(Size::units(5), Size::units(3)),
    );

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(layout.rect(HOVER), None);
}

#[test]
fn a_float_kept_within_a_backwards_anchor_has_no_size() {
    let mut layout = Layout::new();
    let text = layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    let cursor = layout.anchor(CURSOR, text);
    let size = Spec::row().size(Size::units(5), Size::units(3));
    layout.float_within(HOVER, cursor, cursor, Float::below(), size);
    let mut source = Text {
        cursor: Some(units(10, 10, -4, 1)),
        asked_at: None,
    };

    layout.solve(units(0, 0, 80, 24), &mut source);

    assert_eq!(at(&layout, HOVER).2, 0);
}

#[test]
fn a_float_is_listed_after_a_box_that_was_built_after_it() {
    let mut layout = Layout::new();
    let row = layout.open(None, Spec::row().size(Size::units(10), Size::units(1)));
    let size = Spec::row().size(Size::units(5), Size::units(3));
    layout.float(HOVER, row, Float::below(), size);
    layout.leaf(TEXT, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut ());

    let listed: Vec<Id> = layout.placed().iter().map(|placed| placed.id).collect();
    assert_eq!(listed, [TEXT, HOVER], "what floats is drawn over the boxes");
}

#[test]
fn an_anchor_can_be_asked_where_it_is() {
    let (layout, _) = hover_with_a_search(Some(units(12, 10, 1, 1)));

    assert_eq!(layout.rect(CURSOR), Some(units(12, 10, 1, 1)));
}

/// Writes down what it is asked.
#[derive(Default)]
struct Asked(Vec<String>);

impl Source for Asked {
    fn width(&mut self, _id: Id) -> Fixed {
        self.0.push("width".into());
        Fixed::from_units(30)
    }

    fn height(&mut self, _id: Id, width: Fixed) -> Fixed {
        self.0.push(format!("height at {width}"));
        Fixed::ONE
    }
}

#[test]
fn how_tall_is_only_asked_at_the_width_a_float_got() {
    let mut asked = Asked::default();

    let _ = Float::below().place(
        HOVER,
        units(0, 5, 1, 1),
        units(0, 0, 20, 24),
        &Spec::row(),
        &mut asked,
    );

    assert_eq!(asked.0, ["width", "height at 20.00"]);
}

/// A column of `room` rows with a box of one row, and under it one that would be `wanted` rows
/// and shrinks to no less than `least`.
fn shrinking(room: i32, wanted: i32, least: i32) -> Layout {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::column().size(Size::units(40), Size::units(room)),
    );
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::units(1)));
    let height = Size::Shrink {
        min: Fixed::from_units(least),
        max: Fixed::MAX,
    };
    layout.leaf(SECOND, Spec::row().size(Size::GROW, height));
    layout.close();
    let measure = move |_: Id, _: Fixed| Extent::new(Fixed::ZERO, Fixed::from_units(wanted));
    layout.solve(units(0, 0, 40, room), &mut Measure(measure));
    layout
}

#[test]
fn a_box_that_shrinks_is_as_big_as_what_is_in_it_when_there_is_room() {
    let layout = shrinking(20, 10, 0);

    assert_eq!(at(&layout, SECOND), (0, 1, 40, 10));
}

#[test]
fn a_box_that_shrinks_gives_up_what_there_is_no_room_for() {
    let layout = shrinking(8, 10, 0);

    assert_eq!(
        at(&layout, FIRST).3,
        1,
        "the box that doesn't shrink keeps its row"
    );
    assert_eq!(at(&layout, SECOND), (0, 1, 40, 7));
}

#[test]
fn a_box_that_shrinks_stops_at_its_least() {
    let layout = shrinking(3, 10, 5);

    assert_eq!(at(&layout, SECOND).3, 5);
}

#[test]
fn boxes_that_shrink_share_what_is_missing() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::row().size(Size::units(30), Size::units(1)),
    );
    for id in [FIRST, SECOND] {
        let width = Size::Shrink {
            min: Fixed::ZERO,
            max: Fixed::MAX,
        };
        layout.leaf(id, Spec::row().size(width, Size::units(1)));
    }
    layout.close();
    let measure = |_: Id, _: Fixed| Extent::new(Fixed::from_units(20), Fixed::ONE);

    layout.solve(units(0, 0, 30, 1), &mut Measure(measure));

    assert_eq!(at(&layout, FIRST).2, 15);
    assert_eq!(at(&layout, SECOND).2, 15);
}

#[test]
fn a_box_that_shrinks_is_no_bigger_across_than_the_box_it_is_in() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::column().size(Size::units(30), Size::units(5)),
    );
    let width = Size::Shrink {
        min: Fixed::ZERO,
        max: Fixed::MAX,
    };
    layout.leaf(FIRST, Spec::row().size(width, Size::units(1)));
    layout.close();
    let measure = |_: Id, _: Fixed| Extent::new(Fixed::from_units(50), Fixed::ONE);

    layout.solve(units(0, 0, 30, 5), &mut Measure(measure));

    assert_eq!(at(&layout, FIRST).2, 30);
}

#[test]
fn a_percent_is_of_the_inside_of_the_box_it_is_in_in_whole_units() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::column()
            .size(Size::units(83), Size::units(25))
            .padding(Insets::all(Fixed::ONE)),
    );
    layout.leaf(
        FIRST,
        Spec::row().size(Size::Percent(50), Size::Percent(70)),
    );
    layout.close();

    layout.solve(units(0, 0, 83, 25), &mut ());

    let rect = layout.rect(FIRST).unwrap();
    assert_eq!(
        rect.width,
        Fixed::from_units(40),
        "half of 81, rounded down"
    );
    assert_eq!(
        rect.height,
        Fixed::from_units(16),
        "70% of 23, rounded down"
    );
}

#[test]
fn a_percent_of_the_outermost_box_is_of_the_area() {
    let mut layout = Layout::new();
    layout.leaf(
        FIRST,
        Spec::row().size(Size::Percent(60), Size::Percent(200)),
    );

    layout.solve(units(0, 0, 80, 24), &mut ());

    assert_eq!(at(&layout, FIRST), (0, 0, 48, 24), "more than all is all");
}

#[test]
fn what_is_centered_with_an_odd_room_left_is_on_a_whole_unit() {
    let mut layout = Layout::new();
    layout.open(
        Some(ROOT),
        Spec::column()
            .size(Size::units(81), Size::units(24))
            .main(Align::Center)
            .cross(Align::Center),
    );
    layout.leaf(FIRST, Spec::row().size(Size::units(40), Size::units(3)));
    layout.close();

    layout.solve(units(0, 0, 81, 24), &mut ());

    let rect = layout.rect(FIRST).unwrap();
    assert_eq!(
        rect.left,
        Fixed::from_units(20),
        "the spare column is on the right"
    );
    assert_eq!(rect.top, Fixed::from_units(10), "the spare row is below");
}
