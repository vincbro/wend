use std::iter;

use super::{Axis, Kind, Layout, Placed, Size};
use crate::{fixed::Fixed, id::Id, rect::Rect};

/// What a layout asks about while it is solved.
///
/// How wide and how tall are asked apart, since for something like text only the second means
/// wrapping it.
pub trait Source {
    /// How wide what is in the box or float `id` is, with all the room there is.
    fn width(&mut self, id: Id) -> Fixed;

    /// How tall what is in the box or float `id` is, when it is `width` wide.
    fn height(&mut self, id: Id, width: Fixed) -> Fixed;

    /// Where the anchor `id` is, now that what it is part of has been solved and is at `owner`.
    /// None when it is nowhere to be seen, which leaves what depends on it unplaced.
    fn anchor(&mut self, _id: Id, _owner: Rect) -> Option<Rect> {
        None
    }
}

/// The source of a layout where nothing is sized by what is in it, and there are no anchors.
impl Source for () {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::ZERO
    }
}

impl Layout {
    /// Works out how big every box is and where, in `area`. `source` is asked how big what is in
    /// a box is when that box is `Size::Fit` and has nothing in it, and where each anchor is.
    ///
    /// A box with more in it than it has room for lets it overflow, so every box has the size it
    /// asked for, and what is past the edge is for whoever draws to cut.
    pub fn solve(&mut self, area: Rect, source: &mut impl Source) {
        self.open.clear();
        for axis in [Axis::Horizontal, Axis::Vertical] {
            self.fit(axis, source);
            self.grow(axis, area);
        }
        self.position(area);
        self.place_dependents(area, source);
        self.collect();
        self.check_invariants();
    }

    fn children(&self, parent: usize) -> impl Iterator<Item = usize> + '_ {
        iter::successors(self.nodes[parent].first_child, |&child| {
            self.nodes[child].next_sibling
        })
    }

    /// Sizes every box along `axis` to what is in it, from the innermost out. A box that grows
    /// starts at its least, and a box that is a size is that.
    fn fit(&mut self, axis: Axis, source: &mut impl Source) {
        for index in (0..self.nodes.len()).rev() {
            if !self.nodes[index].kind.is_in_flow() {
                continue;
            }
            let spec = self.nodes[index].spec.size_on(axis);
            let size = match spec {
                Size::Fixed(size) => size,
                Size::Grow { min, .. } => min,
                Size::Fit { .. } | Size::Shrink { .. } => {
                    spec.clamp(self.content(index, axis, source))
                }
                Size::Percent(_) => Fixed::ZERO,
            };
            self.nodes[index].size[axis.index()] = size;
        }
    }

    /// How big what is in the box at `index` is along `axis`, with its padding.
    fn content(&self, index: usize, axis: Axis, source: &mut impl Source) -> Fixed {
        let node = &self.nodes[index];
        let (start, end) = node.spec.padding_on(axis);
        if let (Kind::Leaf, Some(id)) = (node.kind, node.id) {
            let measured = match axis {
                // As wide as it is, which is what it would be with all the room there is
                Axis::Horizontal => source.width(id),
                // As tall as it is when it is as wide as it has been made
                Axis::Vertical => source.height(id, node.size[Axis::Horizontal.index()]),
            };
            return measured + start + end;
        }
        let along = node.spec.direction.axis() == axis;
        let mut count = 0;
        let mut total = Fixed::ZERO;
        for child in self.children(index) {
            let size = self.nodes[child].size[axis.index()];
            total = if along { total + size } else { total.max(size) };
            count += 1;
        }
        if along && count > 1 {
            total = total + node.spec.gap.times(count - 1);
        }
        total + start + end
    }

    /// Gives what grows along `axis` the room that is left, from the outermost in.
    fn grow(&mut self, axis: Axis, area: Rect) {
        for index in 0..self.nodes.len() {
            let node = self.nodes[index];
            if !node.kind.is_in_flow() {
                continue;
            }
            if node.parent.is_none() {
                self.size_outermost(index, axis, area);
            }
            if matches!(node.kind, Kind::Leaf) {
                continue;
            }
            let (start, end) = node.spec.padding_on(axis);
            let inside = (self.nodes[index].size[axis.index()] - start - end).max(Fixed::ZERO);
            self.size_percents(index, axis, inside);
            if node.spec.direction.axis() == axis {
                self.share(index, axis, inside);
            } else {
                self.fill_across(index, axis, inside);
            }
        }
    }

    /// Gives the box at `index`, which is in no other, its size along `axis` when that comes from
    /// the area.
    fn size_outermost(&mut self, index: usize, axis: Axis, area: Rect) {
        let room = match axis {
            Axis::Horizontal => area.width,
            Axis::Vertical => area.height,
        };
        let node = &mut self.nodes[index];
        let spec = node.spec.size_on(axis);
        let size = &mut node.size[axis.index()];
        *size = match spec {
            Size::Fixed(_) | Size::Fit { .. } => *size,
            Size::Grow { .. } => spec.clamp(room),
            Size::Shrink { .. } => spec.clamp((*size).min(room)),
            Size::Percent(_) => spec.percent_of(room).unwrap_or_default(),
        };
    }

    fn size_percents(&mut self, parent: usize, axis: Axis, inside: Fixed) {
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            let node = &mut self.nodes[index];
            if let Some(size) = node.spec.size_on(axis).percent_of(inside) {
                node.size[axis.index()] = size;
            }
            child = node.next_sibling;
        }
    }

    /// Across the way the children go, each that grows is as big as the box allows, and each that
    /// shrinks is no bigger.
    fn fill_across(&mut self, parent: usize, axis: Axis, inside: Fixed) {
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            let node = &mut self.nodes[index];
            let spec = node.spec.size_on(axis);
            let size = &mut node.size[axis.index()];
            *size = match spec {
                Size::Fixed(_) | Size::Fit { .. } | Size::Percent(_) => *size,
                Size::Grow { .. } => spec.clamp(inside),
                Size::Shrink { .. } => spec.clamp((*size).min(inside)),
            };
            child = node.next_sibling;
        }
    }

    /// Along the way the children go, shares what is left of `inside` equally among those that
    /// grow, up to what each can take. A child that can take no more is given what it can and
    /// what it leaves goes to the others, and what doesn't divide goes a little at a time to the
    /// first of them, so the room is used to the last bit.
    fn share(&mut self, parent: usize, axis: Axis, inside: Fixed) {
        let slot = axis.index();
        let mut used = Fixed::ZERO;
        let mut count = 0;
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            let node = &mut self.nodes[index];
            used = used + node.size[slot];
            count += 1;
            node.frozen = !matches!(node.spec.size_on(axis), Size::Grow { .. });
            child = node.next_sibling;
        }
        used = used + self.nodes[parent].spec.gap.times(count - 1);
        let mut pool = inside - used;
        if pool < Fixed::ZERO {
            self.shrink(parent, axis, Fixed::ZERO - pool);
            return;
        }
        while pool > Fixed::ZERO {
            let open = self.count_open(parent);
            if open == 0 {
                return;
            }
            let each = Fixed::from_raw(pool.raw() / open);
            if self.freeze_full(parent, axis, each, &mut pool) {
                continue;
            }
            let remainder = pool.raw() - each.raw() * open;
            self.give_equally(parent, axis, each, remainder);
            return;
        }
    }

    /// Takes `missing` from the children that shrink, equally from those that are over their
    /// least, until it is all taken or none of them can give more.
    fn shrink(&mut self, parent: usize, axis: Axis, mut missing: Fixed) {
        while missing > Fixed::ZERO {
            let open = self
                .children(parent)
                .filter(|&index| self.can_give(index, axis))
                .count();
            let Ok(open @ 1..) = i32::try_from(open) else {
                return;
            };
            // Rounded up, so that every turn takes something
            let each = Fixed::from_raw((missing.raw() - 1) / open + 1);
            self.take_from_each(parent, axis, each, &mut missing);
        }
    }

    fn can_give(&self, index: usize, axis: Axis) -> bool {
        let node = &self.nodes[index];
        let spec = node.spec.size_on(axis);
        matches!(spec, Size::Shrink { min, .. } if node.size[axis.index()] > min)
    }

    /// Takes up to `each` from every child that can give, and no more than `missing` in all.
    fn take_from_each(&mut self, parent: usize, axis: Axis, each: Fixed, missing: &mut Fixed) {
        let slot = axis.index();
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            if self.can_give(index, axis) {
                let node = &mut self.nodes[index];
                let (min, _) = node.spec.size_on(axis).limits();
                let taken = each.min(*missing).min(node.size[slot] - min);
                node.size[slot] = node.size[slot] - taken;
                *missing = *missing - taken;
            }
            child = self.nodes[index].next_sibling;
        }
    }

    /// Adds `each` to every child that grows and isn't full, and one more bit to the first
    /// `remainder` of them.
    fn give_equally(&mut self, parent: usize, axis: Axis, each: Fixed, remainder: i32) {
        let slot = axis.index();
        let mut given = 0;
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            let node = &mut self.nodes[index];
            if !node.frozen {
                let extra = i32::from(given < remainder);
                node.size[slot] = node.size[slot] + each + Fixed::from_raw(extra);
                given += 1;
            }
            child = node.next_sibling;
        }
    }

    fn count_open(&self, parent: usize) -> i32 {
        let open = self
            .children(parent)
            .filter(|&index| !self.nodes[index].frozen)
            .count();
        i32::try_from(open).unwrap_or(i32::MAX)
    }

    /// Gives the children that would be full with `each` more all they can take, and takes it
    /// from `pool`. Returns whether any was, since the others then have more to share.
    fn freeze_full(&mut self, parent: usize, axis: Axis, each: Fixed, pool: &mut Fixed) -> bool {
        let slot = axis.index();
        let mut froze = false;
        let mut child = self.nodes[parent].first_child;
        while let Some(index) = child {
            let node = &mut self.nodes[index];
            let (_, max) = node.spec.size_on(axis).limits();
            let room = (max - node.size[slot]).max(Fixed::ZERO);
            if !node.frozen && room <= each {
                *pool = *pool - room;
                node.size[slot] = node.size[slot] + room;
                node.frozen = true;
                froze = true;
            }
            child = node.next_sibling;
        }
        froze
    }

    /// Puts every box where it is: the ones that nothing is in at the corner of `area`, and the
    /// children of a box one after another along the way they go, and each where its box says
    /// across it.
    fn position(&mut self, area: Rect) {
        for index in 0..self.nodes.len() {
            if !self.nodes[index].kind.is_in_flow() {
                continue;
            }
            self.nodes[index].is_placed = true;
            if self.nodes[index].parent.is_none() {
                self.nodes[index].position = [area.left, area.top];
            }
            let node = self.nodes[index];
            if matches!(node.kind, Kind::Leaf) {
                continue;
            }
            let main = node.spec.direction.axis();
            let across = main.across();
            let (main_start, main_end) = node.spec.padding_on(main);
            let (across_start, across_end) = node.spec.padding_on(across);
            let room_main = (node.size[main.index()] - main_start - main_end).max(Fixed::ZERO);
            let room_across =
                (node.size[across.index()] - across_start - across_end).max(Fixed::ZERO);
            let mut taken = Fixed::ZERO;
            let mut count = 0;
            for child in self.children(index) {
                taken = taken + self.nodes[child].size[main.index()];
                count += 1;
            }
            taken = taken + node.spec.gap.times(count - 1);
            let mut cursor = main_start + node.spec.main.offset(room_main, taken);
            let mut child = node.first_child;
            while let Some(at) = child {
                let size = self.nodes[at].size;
                let across_offset =
                    across_start + node.spec.cross.offset(room_across, size[across.index()]);
                self.nodes[at].position[main.index()] = node.position[main.index()] + cursor;
                self.nodes[at].position[across.index()] =
                    node.position[across.index()] + across_offset;
                cursor = cursor + size[main.index()] + node.spec.gap;
                child = self.nodes[at].next_sibling;
            }
        }
    }

    /// Lists the rects of the boxes that have an id.
    fn collect(&mut self) {
        self.placed.clear();
        let boxes = self.nodes.iter().filter(|node| node.kind.is_in_flow());
        // After every box, so that what floats is drawn over them
        let floats = self
            .nodes
            .iter()
            .filter(|node| matches!(node.kind, Kind::Float { .. }) && node.is_placed);
        self.placed.extend(boxes.chain(floats).filter_map(|node| {
            Some(Placed {
                id: node.id?,
                rect: node.rect(),
            })
        }));
    }
}
