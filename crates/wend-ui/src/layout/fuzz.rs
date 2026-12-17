//! Builds random trees and solves them in random areas, and checks what has to be true of any.

use proptest::{collection, option, prelude::*};

use super::{
    testing::{Extent, Measure},
    *,
};
use crate::float::Side;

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
        (0..=120u8).prop_map(Size::Percent),
        (0..30i32, 0..60i32).prop_map(|(min, extra)| Size::Shrink {
            min: Fixed::from_units(min),
            max: Fixed::from_units(min + extra),
        }),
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

        layout.solve(area, &mut Measure(measure));

        check(&layout, &tree)?;
    }

    #[test]
    fn solving_twice_gives_the_same_layout(tree in tree(), area in area()) {
        let mut layout = Layout::new();
        build(&mut layout, &tree, &mut 0);
        layout.solve(area, &mut Measure(measure));
        let first = layout.placed().to_vec();

        layout.solve(area, &mut Measure(measure));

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
        used.solve(area, &mut Measure(measure));
        used.clear();
        build(&mut used, &tree, &mut 0);
        used.solve(area, &mut Measure(measure));
        let mut new = Layout::new();
        build(&mut new, &tree, &mut 0);
        new.solve(area, &mut Measure(measure));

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

        layout.solve(Rect::default(), &mut Measure(measure));

        let total: i64 = (0..count)
            .map(|number| i64::from(layout.rect(Id::new(number)).unwrap().width.raw()))
            .sum();
        prop_assert_eq!(total, inside);
    }

    /// Boxes that shrink take up exactly the room there is when they want more than that and
    /// their leasts allow it, keep their sizes when there is room for all, and are at their
    /// leasts when there isn't even room for those.
    #[test]
    fn boxes_that_shrink_give_up_exactly_what_is_missing(
        boxes in collection::vec((0..20i32, 0..40i32), 1..8),
        room in 0..300i32,
    ) {
        let mut layout = Layout::new();
        layout.open(None, Spec::column().size(Size::units(1), Size::units(room)));
        for (number, &(min, _)) in (0..).zip(&boxes) {
            let height = Size::Shrink { min: Fixed::from_units(min), max: Fixed::MAX };
            layout.leaf(Id::new(number), Spec::row().size(Size::units(1), height));
        }
        layout.close();
        let wanted = |id: Id| {
            let (min, extra) = boxes[usize::try_from(id.number()).unwrap()];
            Fixed::from_units(min + extra)
        };

        layout.solve(Rect::default(), &mut Measure(|id, _| Extent::new(Fixed::ONE, wanted(id))));

        let least: i32 = boxes.iter().map(|(min, _)| min).sum();
        let all: i32 = boxes.iter().map(|(min, extra)| min + extra).sum();
        let total: i64 = (0..)
            .take(boxes.len())
            .map(|number| i64::from(layout.rect(Id::new(number)).unwrap().height.raw()))
            .sum();
        let expected = room.clamp(least, all);
        prop_assert_eq!(total, i64::from(Fixed::from_units(expected).raw()));
    }
}

/// What a caller can do to a layout while building it.
#[derive(Debug, Clone, Copy)]
enum Call {
    Open,
    Leaf,
    Close,
    Float,
    Clear,
    Solve,
}

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        3 => Just(Call::Open),
        3 => Just(Call::Leaf),
        3 => Just(Call::Close),
        3 => Just(Call::Float),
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
        let mut last = None;
        for call in calls {
            let id = Id::new(next);
            let spec = Spec::row().size(Size::FIT, Size::GROW);
            match call {
                Call::Open => {
                    last = Some(layout.open(Some(id), spec));
                    ids.push(id);
                    next += 1;
                }
                Call::Leaf => {
                    last = Some(layout.leaf(id, spec));
                    ids.push(id);
                    next += 1;
                }
                Call::Close => layout.close(),
                Call::Float => {
                    // Against whatever was built last, which may be from before a clear
                    if let Some(on) = last {
                        last = Some(layout.float(id, on, Float::below(), spec));
                        next += 1;
                    }
                }
                Call::Clear => {
                    layout.clear();
                    ids.clear();
                }
                Call::Solve => {
                    layout.solve(area, &mut Measure(measure));
                    for id in &ids {
                        prop_assert!(layout.rect(*id).is_some(), "every box was placed");
                    }
                }
            }
        }
    }
}

/// Something that is built out of the flow, on whichever of the things before it `on` picks.
#[derive(Debug, Clone)]
enum Dependent {
    /// An anchor that is at this part of what it is in and this big, which can be empty or
    /// backwards, or that is nowhere.
    Anchor {
        on: usize,
        at: Option<(i32, i32, i32, i32)>,
    },
    Float {
        on: usize,
        within: Option<usize>,
        side: Option<Side>,
        width: i32,
        height: i32,
    },
}

fn dependent() -> impl Strategy<Value = Dependent> {
    let side = prop_oneof![
        Just(None),
        Just(Some(Side::Above)),
        Just(Some(Side::Below)),
        Just(Some(Side::Left)),
        Just(Some(Side::Right)),
    ];
    prop_oneof![
        (
            any::<usize>(),
            option::of((-20..120i32, -20..80i32, -6..12i32, -6..12i32))
        )
            .prop_map(|(on, at)| Dependent::Anchor { on, at }),
        (
            any::<usize>(),
            option::of(any::<usize>()),
            side,
            0..120i32,
            0..80i32
        )
            .prop_map(|(on, within, side, width, height)| Dependent::Float {
                on,
                within,
                side,
                width,
                height
            }),
    ]
}

/// Answers for the anchors of a random tree, whose ids are their place in the list.
struct Anchors<'a>(&'a [Dependent]);

impl Source for Anchors<'_> {
    fn width(&mut self, id: Id) -> Fixed {
        Measure(measure).width(id)
    }

    fn height(&mut self, id: Id, width: Fixed) -> Fixed {
        Measure(measure).height(id, width)
    }

    fn anchor(&mut self, id: Id, owner: Rect) -> Option<Rect> {
        let at = usize::try_from(id.number() - FIRST_DEPENDENT).unwrap();
        let Dependent::Anchor { at: offset, .. } = self.0[at] else {
            panic!("only an anchor is asked where it is");
        };
        offset.map(|(left, top, width, height)| {
            Rect::new(
                owner.left + Fixed::from_units(left),
                owner.top + Fixed::from_units(top),
                Fixed::from_units(width),
                Fixed::from_units(height),
            )
        })
    }
}

const FIRST_DEPENDENT: u32 = 1000;

/// The room a rect has, which is none along a side that is backwards.
fn room_of(rect: Rect) -> Rect {
    Rect::new(
        rect.left,
        rect.top,
        rect.width.max(Fixed::ZERO),
        rect.height.max(Fixed::ZERO),
    )
}

fn float_of(side: Option<Side>) -> Float {
    match side {
        Some(side) => Float::beside(side, Align::Start),
        None => Float::inside(Align::End, Align::Center, Insets::all(Fixed::ONE)),
    }
}

fn is_inside(inner: Rect, outer: Rect) -> bool {
    inner.left >= outer.left
        && inner.top >= outer.top
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

/// Whether the two share any room, which one with no width or height doesn't.
fn overlaps(one: Rect, two: Rect) -> bool {
    let is_empty = |rect: Rect| rect.width == Fixed::ZERO || rect.height == Fixed::ZERO;
    if is_empty(one) || is_empty(two) {
        return false;
    }
    one.left < two.right()
        && two.left < one.right()
        && one.top < two.bottom()
        && two.top < one.bottom()
}

proptest! {
    /// Over random dependency trees: a float is placed exactly when everything it depends on is,
    /// it is inside what it is kept within and no bigger than it asked to be, one that goes
    /// beside something covers none of it, and none of it moves a box that is in the flow.
    #[test]
    fn floats_are_placed_by_what_they_depend_on(
        tree in tree(),
        area in area(),
        dependents in collection::vec(dependent(), 0..24),
    ) {
        let mut layout = Layout::new();
        layout.leaf(Id::new(999), Spec::row().size(Size::GROW, Size::GROW));
        build(&mut layout, &tree, &mut 0);
        layout.solve(area, &mut Measure(measure));
        let flow = layout.placed().to_vec();

        layout.clear();
        let root = layout.leaf(Id::new(999), Spec::row().size(Size::GROW, Size::GROW));
        build(&mut layout, &tree, &mut 0);
        let mut targets = vec![root];
        for (number, dependent) in (FIRST_DEPENDENT..).zip(&dependents) {
            let id = Id::new(number);
            let pick = |at: usize| targets[at % targets.len()];
            let target = match *dependent {
                Dependent::Anchor { on, .. } => layout.anchor(id, pick(on)),
                Dependent::Float { on, within, side, width, height } => {
                    let spec = Spec::row().size(Size::units(width), Size::units(height));
                    match within {
                        Some(within) => {
                            layout.float_within(id, pick(on), pick(within), float_of(side), spec)
                        }
                        None => layout.float(id, pick(on), float_of(side), spec),
                    }
                }
            };
            targets.push(target);
        }

        layout.solve(area, &mut Anchors(&dependents));

        // Where each target is by the rules, worked out from the ones before it
        let mut rects: Vec<Option<Rect>> = vec![Some(area)];
        for (number, dependent) in (FIRST_DEPENDENT..).zip(&dependents) {
            let id = Id::new(number);
            let pick = |at: usize| rects[at % rects.len()];
            let rect = match *dependent {
                Dependent::Anchor { on, .. } => {
                    let owner = pick(on);
                    let listed = layout.placed().iter().any(|placed| placed.id == id);
                    prop_assert!(!listed, "an anchor is not listed");
                    let rect = owner.and_then(|owner| Anchors(&dependents).anchor(id, owner));
                    prop_assert_eq!(layout.rect(id), rect);
                    rect.map(room_of)
                }
                Dependent::Float { on, within, side, width, height } => {
                    let bounds = within.map_or(Some(area), pick);
                    let rect = layout.rect(id);
                    prop_assert_eq!(rect.is_some(), pick(on).is_some() && bounds.is_some());
                    if let (Some(rect), Some(on), Some(bounds)) = (rect, pick(on), bounds) {
                        prop_assert!(is_inside(rect, bounds), "{rect:?} is outside {bounds:?}");
                        prop_assert!(rect.width <= Fixed::from_units(width));
                        prop_assert!(rect.height <= Fixed::from_units(height));
                        prop_assert!(
                            side.is_none() || !overlaps(rect, on),
                            "{rect:?} covers {on:?}, which it is beside"
                        );
                    }
                    rect
                }
            };
            rects.push(rect);
        }
        let in_flow: Vec<Placed> = layout
            .placed()
            .iter()
            .filter(|placed| placed.id.number() < FIRST_DEPENDENT)
            .copied()
            .collect();
        prop_assert_eq!(in_flow, flow);
    }
}
