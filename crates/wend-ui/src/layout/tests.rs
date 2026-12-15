use super::*;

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
fn nothing(_: Id, _: Fixed) -> Extent {
    Extent::default()
}

#[test]
fn a_row_gives_what_the_others_leave_to_the_one_that_grows() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::units(10), Size::GROW));
    layout.leaf(SECOND, Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(THIRD, Spec::row().size(Size::units(5), Size::GROW));
    layout.close();

    layout.solve(units(0, 0, 100, 20), &mut nothing);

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
        &mut nothing,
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

    layout.solve(units(0, 0, 100, 1), &mut nothing);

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

    layout.solve(units(0, 0, 40, 20), &mut nothing);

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
    let mut measure = |id: Id, _: Fixed| match id {
        FIRST => Extent::new(Fixed::from_units(6), Fixed::from_units(2)),
        _ => Extent::new(Fixed::from_units(4), Fixed::from_units(3)),
    };

    layout.solve(units(0, 0, 80, 24), &mut measure);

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
    let mut small = |_: Id, _: Fixed| Extent::new(Fixed::from_units(3), Fixed::ONE);
    layout.solve(units(0, 0, 80, 24), &mut small);
    assert_eq!(at(&layout, ROOT).2, 10, "no smaller than its least");

    layout.clear();
    layout.open(Some(ROOT), Spec::row().size(wide, Size::FIT));
    layout.leaf(FIRST, Spec::row());
    layout.close();
    let mut big = |_: Id, _: Fixed| Extent::new(Fixed::from_units(30), Fixed::ONE);
    layout.solve(units(0, 0, 80, 24), &mut big);
    assert_eq!(at(&layout, ROOT).2, 12, "and no bigger than its most");
}

#[test]
fn text_that_wraps_is_taller_when_it_is_narrower() {
    // Forty units of text: one row in forty or more, and as many rows as it takes in less
    let mut measure = |_: Id, width: Fixed| {
        let rows =
            40 / width.floor().clamp(1, 40) + i32::from(40 % width.floor().clamp(1, 40) != 0);
        Extent::new(Fixed::from_units(40), Fixed::from_units(rows))
    };
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::column().size(Size::units(10), Size::FIT));
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::FIT));
    layout.close();

    layout.solve(units(0, 0, 80, 24), &mut measure);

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

    layout.solve(units(0, 0, 80, 24), &mut nothing);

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

    layout.solve(units(0, 0, 80, 24), &mut nothing);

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
    layout.solve(units(0, 0, 80, 24), &mut nothing);
    assert_eq!(at(&layout, FIRST), (0, 0, 5, 23), "the gutter");
    assert_eq!(at(&layout, SECOND), (5, 0, 75, 23), "the text");
    assert_eq!(
        at(&layout, THIRD),
        (0, 23, 80, 1),
        "the status bar under both"
    );

    build(&mut layout);
    layout.solve(units(0, 0, 120, 40), &mut nothing);
    assert_eq!(at(&layout, SECOND), (5, 0, 115, 39));
    assert_eq!(at(&layout, THIRD), (0, 39, 120, 1));
}

#[test]
fn the_area_is_where_the_root_begins() {
    let mut layout = Layout::new();
    layout.open(Some(ROOT), Spec::row().size(Size::GROW, Size::GROW));
    layout.leaf(FIRST, Spec::row().size(Size::GROW, Size::GROW));
    layout.close();

    layout.solve(units(7, 3, 30, 10), &mut nothing);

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
        layout.solve(units(0, 0, 80, 24), &mut nothing);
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

    layout.solve(units(0, 0, 10, 10), &mut nothing);

    assert_eq!(layout.placed().len(), 1);
    assert_eq!(layout.rect(SECOND), None);
}

#[test]
fn an_empty_layout_solves_to_nothing() {
    let mut layout = Layout::new();

    layout.solve(units(0, 0, 10, 10), &mut nothing);

    assert!(layout.is_empty() && layout.placed().is_empty());
}
