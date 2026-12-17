use crate::{fixed::Fixed, float::Float, id::Id, rect::Rect};

mod floating;
mod solve;
mod spec;

pub use solve::Source;
pub use spec::{Align, Direction, Insets, Size, Spec};

/// A box, float or anchor in a layout, as what another can depend on. It is only had by building
/// the thing, so nothing can depend on what comes after it. It is good until the layout is
/// cleared.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Target {
    index: usize,
    generation: u32,
}

/// Where a box with an id ended up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Placed {
    pub id: Id,
    pub rect: Rect,
}

/// One of the two ways along the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Axis {
    Horizontal,
    Vertical,
}

impl Axis {
    const fn index(self) -> usize {
        match self {
            Self::Horizontal => 0,
            Self::Vertical => 1,
        }
    }

    const fn across(self) -> Self {
        match self {
            Self::Horizontal => Self::Vertical,
            Self::Vertical => Self::Horizontal,
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Kind {
    /// A box that others can be in.
    Open,
    /// A box that is measured, and has nothing in it.
    Leaf,
    Anchor {
        of: Target,
    },
    Float {
        on: Target,
        within: Option<Target>,
        float: Float,
    },
}

impl Kind {
    /// Whether it is laid out with the boxes around it, and isn't placed against another.
    const fn is_in_flow(self) -> bool {
        matches!(self, Self::Open | Self::Leaf)
    }
}

/// A box in the tree, which is kept with the others in one list in the order they were opened,
/// so a box comes before what is in it and before what depends on it.
#[derive(Debug, Clone, Copy)]
struct Node {
    id: Option<Id>,
    spec: Spec,
    kind: Kind,
    /// Whether the last solve found a place for it, which it does for every box in the flow.
    is_placed: bool,
    parent: Option<usize>,
    first_child: Option<usize>,
    last_child: Option<usize>,
    next_sibling: Option<usize>,
    /// How big it is, and where, as width and height, and left and top.
    size: [Fixed; 2],
    position: [Fixed; 2],
    /// Set while the room that is left is being shared, for a box that has had all it can.
    frozen: bool,
}

impl Node {
    fn rect(&self) -> Rect {
        Rect::new(
            self.position[0],
            self.position[1],
            self.size[0],
            self.size[1],
        )
    }

    fn place(&mut self, rect: Option<Rect>) {
        self.is_placed = rect.is_some();
        let rect = rect.unwrap_or_default();
        self.position = [rect.left, rect.top];
        self.size = [rect.width, rect.height];
    }
}

/// The most boxes whose links `check_invariants` goes over, which it skips past, since it costs
/// as much as the tree is long on every call.
const CHECKED_BOXES: usize = 2048;

/// A tree of boxes that is put in a rect.
///
/// It is built each time something is shown, with `open`, `leaf` and `close`, and then `solve`d.
/// Building starts over with `clear`, which keeps the memory, so a layout that is built again
/// and again allocates only until it has been as big as it gets.
///
/// Sizes are worked out in passes: the widths from the inside out, and the room that is left
/// shared among what grows, and then the heights the same way, which need the widths since
/// what is measured can be taller when it is narrower, and then where everything is. What is
/// out of the flow comes after all of that: each float and anchor in the order it was built.
///
/// What holds after every call: a box comes after the one it is in, its children are chained from
/// its first to its last in the order they were opened, a box with nothing in it has no
/// children, what is out of the flow is in no box and depends only on what was built before it,
/// the boxes that are open are nested, and no more boxes are placed than there are.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    nodes: Vec<Node>,
    /// The boxes that are open, innermost last.
    open: Vec<usize>,
    placed: Vec<Placed>,
    /// How many times the layout has been cleared, which tells a target of this tree from one of
    /// a tree before it.
    generation: u32,
}

impl Layout {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Empties the tree to build another, and keeps the memory.
    pub fn clear(&mut self) {
        self.nodes.clear();
        self.open.clear();
        self.placed.clear();
        self.generation = self.generation.wrapping_add(1);
        self.check_invariants();
    }

    /// Starts a box that what comes next is in, until `close`. A box with an id has its rect told
    /// to whoever asks for it.
    pub fn open(&mut self, id: Option<Id>, spec: Spec) -> Target {
        let target = self.push(id, spec, Kind::Open);
        self.open.push(target.index);
        self.check_invariants();
        target
    }

    /// A box with nothing in it that is as big as `measure` says when it is `Size::Fit`.
    pub fn leaf(&mut self, id: Id, spec: Spec) -> Target {
        let target = self.push(Some(id), spec, Kind::Leaf);
        self.check_invariants();
        target
    }

    /// Ends the box that was opened last.
    pub fn close(&mut self) {
        self.open.pop();
        self.check_invariants();
    }

    fn push(&mut self, id: Option<Id>, spec: Spec, kind: Kind) -> Target {
        let index = self.nodes.len();
        let parent = self.open.last().copied().filter(|_| kind.is_in_flow());
        self.nodes.push(Node {
            id,
            spec,
            kind,
            is_placed: false,
            parent,
            first_child: None,
            last_child: None,
            next_sibling: None,
            size: [Fixed::ZERO; 2],
            position: [Fixed::ZERO; 2],
            frozen: false,
        });
        if let Some(parent) = parent {
            match self.nodes[parent].last_child {
                Some(last) => self.nodes[last].next_sibling = Some(index),
                None => self.nodes[parent].first_child = Some(index),
            }
            self.nodes[parent].last_child = Some(index);
        }
        Target {
            index,
            generation: self.generation,
        }
    }

    /// Panics in a debug build when the tree is broken.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) || self.nodes.len() > CHECKED_BOXES {
            return;
        }
        for (index, node) in self.nodes.iter().enumerate() {
            assert!(
                node.parent.is_none_or(|parent| parent < index),
                "a box comes after the box it is in"
            );
            assert_eq!(
                node.first_child.is_some(),
                node.last_child.is_some(),
                "a box has a first child exactly when it has a last"
            );
            assert!(
                matches!(node.kind, Kind::Open) || node.first_child.is_none(),
                "a box with nothing in it has no children"
            );
            assert!(
                node.kind.is_in_flow() || node.parent.is_none(),
                "what is out of the flow is in no box"
            );
            let depends_on = match node.kind {
                Kind::Open | Kind::Leaf => [None, None],
                Kind::Anchor { of } => [Some(of), None],
                Kind::Float { on, within, .. } => [Some(on), within],
            };
            assert!(
                depends_on
                    .into_iter()
                    .flatten()
                    .filter(|target| target.generation == self.generation)
                    .all(|target| target.index < index),
                "what is out of the flow depends on what was built before it"
            );
            if let Some(next) = node.next_sibling {
                assert!(
                    next > index && self.nodes[next].parent == node.parent,
                    "a box is followed by one that was opened later in the same box"
                );
            }
            let mut last = None;
            let mut child = node.first_child;
            while let Some(at) = child {
                assert_eq!(
                    self.nodes[at].parent,
                    Some(index),
                    "the children of a box are in it"
                );
                last = Some(at);
                child = self.nodes[at].next_sibling;
            }
            assert_eq!(
                last, node.last_child,
                "the children of a box are chained to its last"
            );
        }
        for pair in self.open.windows(2) {
            assert_eq!(
                self.nodes[pair[1]].parent,
                Some(pair[0]),
                "the boxes that are open are nested"
            );
        }
        assert!(
            self.open.iter().all(|&at| at < self.nodes.len()),
            "a box that is open was built"
        );
        assert!(
            self.placed.len() <= self.nodes.len(),
            "no more boxes are placed than there are"
        );
    }

    /// Every box and float with an id that was placed, with where it is, in the order to draw
    /// them: the boxes in the order they were opened, and then the floats in the order they were
    /// built.
    #[must_use]
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    /// Where the box, float or anchor called `id` is, none for one that wasn't built or isn't
    /// placed.
    #[must_use]
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.nodes
            .iter()
            .find(|node| node.id == Some(id) && node.is_placed)
            .map(Node::rect)
    }

    /// How many boxes there are.
    #[must_use]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

#[cfg(test)]
mod testing;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod fuzz;
