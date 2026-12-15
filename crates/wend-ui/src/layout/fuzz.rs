//! Builds random trees and solves them in random areas, and checks what has to be true of any.

use proptest::{collection, prelude::*};

use super::*;

/// A box in a random tree: how it is sized and set out, and what is in it.
#[derive(Debug, Clone)]
struct Tree {
    spec: Spec,
    children: Vec<Self>,
}

fn size() -> impl Strategy<Value = Size> {
    prop_oneof![
        (0..40i32).prop_map(Size::units),
        Just(Size::FIT),
        Just(Size::GROW),
        (0..30i32, 0..60i32).prop_map(|(min, extra)| Size::Grow {
            min: Fixed::from_units(min),
            max: Fixed::from_units(min + extra),
        }),
        (0..30i32, 0..60i32).prop_map(|(min, extra)| Size::Fit {
            min: Fixed::from_units(min),
            max: Fixed::from_units(min + extra),
        }),
    ]
}

fn align() -> impl Strategy<Value = Align> {
    prop_oneof![Just(Align::Start), Just(Align::Center), Just(Align::End)]
}

fn spec() -> impl Strategy<Value = Spec> {
    (
        any::<bool>(),
        size(),
        size(),
        0..300i32,
        0..300i32,
        (align(), align()),
    )
        .prop_map(|(row, width, height, padding, gap, (main, cross))| {
            let base = if row { Spec::row() } else { Spec::column() };
            base.size(width, height)
                .padding(Insets::all(Fixed::from_raw(padding)))
                .gap(Fixed::from_raw(gap))
                .main(main)
                .cross(cross)
        })
}

fn tree() -> impl Strategy<Value = Tree> {
    let leaf = spec().prop_map(|spec| Tree {
        spec,
        children: Vec::new(),
    });
    leaf.prop_recursive(3, 24, 4, |inner| {
        (spec(), collection::vec(inner, 0..5)).prop_map(|(spec, children)| Tree { spec, children })
    })
}

/// Builds `tree` with every box numbered in the order it is opened.
fn build(layout: &mut Layout, tree: &Tree, next: &mut u32) {
    let id = Id::new(*next);
    *next += 1;
    if tree.children.is_empty() {
        layout.leaf(id, tree.spec);
        return;
    }
    layout.open(Some(id), tree.spec);
    for child in &tree.children {
        build(layout, child, next);
    }
    layout.close();
}

fn measure(id: Id, width: Fixed) -> Extent {
    // Something that has a size of its own, and is taller when it is narrower
    let number = i32::try_from(id.number()).unwrap_or(0);
    let text = 100 + number * 13;
    let wide = width.floor().clamp(1, 400);
    Extent::new(
        Fixed::from_units(text.min(400)),
        Fixed::from_units(1 + text / wide),
    )
}

fn area() -> impl Strategy<Value = Rect> {
    (-30..30i32, -30..30i32, 0..400i32, 0..200i32).prop_map(|(left, top, width, height)| {
        Rect::new(
            Fixed::from_units(left),
            Fixed::from_units(top),
            Fixed::from_units(width),
            Fixed::from_units(height),
        )
    })
}

/// Checks the rules that hold of every layout, whatever it is made of.
fn check(layout: &Layout, tree: &Tree) -> Result<(), TestCaseError> {
    let mut next = 0;
    check_box(layout, tree, &mut next)
}

fn check_box(layout: &Layout, tree: &Tree, next: &mut u32) -> Result<(), TestCaseError> {
    let id = Id::new(*next);
    *next += 1;
    let rect = layout.rect(id).expect("every box was listed");
    for (size, side) in [
        (rect.width, tree.spec.width),
        (rect.height, tree.spec.height),
    ] {
        let (min, max) = side.limits();
        prop_assert!(size >= min, "{size} is under its least {min}");
        prop_assert!(size <= max || min > max, "{size} is over its most {max}");
        prop_assert!(size >= Fixed::ZERO);
    }
    let main_is_row = tree.spec.direction == Direction::Row;
    let mut previous_end: Option<Fixed> = None;
    for child in &tree.children {
        let child_rect = layout.rect(Id::new(*next)).expect("every box was listed");
        let (start, end) = if main_is_row {
            (child_rect.left, child_rect.right())
        } else {
            (child_rect.top, child_rect.bottom())
        };
        if let Some(previous) = previous_end {
            prop_assert!(
                start >= previous + tree.spec.gap,
                "children overlap or are too close"
            );
        }
        previous_end = Some(end);
        check_box(layout, child, next)?;
    }
    Ok(())
}

proptest! {
    #[test]
    fn a_layout_keeps_every_size_to_its_limits_and_keeps_children_apart(
        tree in tree(),
        area in area(),
    ) {
        let mut layout = Layout::new();
        build(&mut layout, &tree, &mut 0);

        layout.solve(area, &mut measure);

        check(&layout, &tree)?;
    }

    #[test]
    fn solving_twice_gives_the_same_layout(tree in tree(), area in area()) {
        let mut layout = Layout::new();
        build(&mut layout, &tree, &mut 0);
        layout.solve(area, &mut measure);
        let first = layout.placed().to_vec();

        layout.solve(area, &mut measure);

        prop_assert_eq!(first, layout.placed());
    }

    /// Building into a layout that was used is the same as building into a new one.
    #[test]
    fn a_layout_that_is_cleared_is_as_good_as_new(
        before in tree(),
        tree in tree(),
        area in area(),
    ) {
        let mut used = Layout::new();
        build(&mut used, &before, &mut 0);
        used.solve(area, &mut measure);
        used.clear();
        build(&mut used, &tree, &mut 0);
        used.solve(area, &mut measure);
        let mut new = Layout::new();
        build(&mut new, &tree, &mut 0);
        new.solve(area, &mut measure);

        prop_assert_eq!(used.placed(), new.placed());
    }

    /// Boxes that all grow share a row to the last bit, whatever the padding, the gaps and the
    /// number of them.
    #[test]
    fn boxes_that_grow_fill_the_row_exactly(
        count in 1..8u32,
        width in 0..100_000i32,
        padding in 0..500i32,
        gap in 0..500i32,
    ) {
        let mut layout = Layout::new();
        layout.open(
            Some(Id::new(1000)),
            Spec::row()
                .size(Size::Fixed(Fixed::from_raw(width)), Size::units(1))
                .padding(Insets::all(Fixed::from_raw(padding)))
                .gap(Fixed::from_raw(gap)),
        );
        for number in 0..count {
            layout.leaf(Id::new(number), Spec::row().size(Size::GROW, Size::units(1)));
        }
        layout.close();
        let inside = i64::from(width) - 2 * i64::from(padding)
            - i64::from(gap) * i64::from(count - 1);
        prop_assume!(inside >= 0);

        layout.solve(Rect::default(), &mut measure);

        let total: i64 = (0..count)
            .map(|number| i64::from(layout.rect(Id::new(number)).unwrap().width.raw()))
            .sum();
        prop_assert_eq!(total, inside);
    }
}

/// What a caller can do to a layout while building it.
#[derive(Debug, Clone, Copy)]
enum Call {
    Open,
    Leaf,
    Close,
    Clear,
    Solve,
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        3 => Just(Call::Open),
        3 => Just(Call::Leaf),
        3 => Just(Call::Close),
        1 => Just(Call::Clear),
        2 => Just(Call::Solve),
    ]
}

proptest! {
    /// Any order of calls, including a close with nothing open and a solve with boxes still open,
    /// leaves a tree whose invariants hold, which each call checks, and a box that is solved is
    /// placed.
    #[test]
    fn a_layout_stays_a_whole_tree_after_any_calls(
        calls in collection::vec(call(), 0..60),
        area in area(),
    ) {
        let mut layout = Layout::new();
        let mut next = 0;
        let mut ids = Vec::new();
        for call in calls {
            let id = Id::new(next);
            let spec = Spec::row().size(Size::FIT, Size::GROW);
            match call {
                Call::Open => {
                    layout.open(Some(id), spec);
                    ids.push(id);
                    next += 1;
                }
                Call::Leaf => {
                    layout.leaf(id, spec);
                    ids.push(id);
                    next += 1;
                }
                Call::Close => layout.close(),
                Call::Clear => {
                    layout.clear();
                    ids.clear();
                }
                Call::Solve => {
                    layout.solve(area, &mut measure);
                    for id in &ids {
                        prop_assert!(layout.rect(*id).is_some(), "every box was placed");
                    }
                }
            }
        }
    }
}
