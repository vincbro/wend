use crate::{fixed::Fixed, id::Id, rect::Rect};

mod solve;
mod spec;

pub use spec::{Align, Direction, Extent, Insets, Size, Spec};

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

/// A box in the tree, which is kept with the others in one list in the order they were opened,
/// so a box comes before what is in it.
#[derive(Debug, Clone, Copy)]
struct Node {
    id: Option<Id>,
    spec: Spec,
    /// Whether it is measured, and has nothing in it.
    is_leaf: bool,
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
/// what is measured can be taller when it is narrower, and last where everything is.
///
/// What holds after every call: a box comes after the one it is in, its children are chained from
/// its first to its last in the order they were opened, a box with nothing in it has no
/// children, the boxes that are open are nested, and no more boxes are placed than there are.
#[derive(Debug, Clone, Default)]
pub struct Layout {
    nodes: Vec<Node>,
    /// The boxes that are open, innermost last.
    open: Vec<usize>,
    placed: Vec<Placed>,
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
        self.check_invariants();
    }

    /// Starts a box that what comes next is in, until `close`. A box with an id has its rect told
    /// to whoever asks for it.
    pub fn open(&mut self, id: Option<Id>, spec: Spec) {
        let index = self.push(id, spec, false);
        self.open.push(index);
        self.check_invariants();
    }

    /// A box with nothing in it that is as big as `measure` says when it is `Size::Fit`.
    pub fn leaf(&mut self, id: Id, spec: Spec) {
        self.push(Some(id), spec, true);
        self.check_invariants();
    }

    /// Ends the box that was opened last.
    pub fn close(&mut self) {
        self.open.pop();
        self.check_invariants();
    }

    fn push(&mut self, id: Option<Id>, spec: Spec, is_leaf: bool) -> usize {
        let index = self.nodes.len();
        let parent = self.open.last().copied();
        self.nodes.push(Node {
            id,
            spec,
            is_leaf,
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
        index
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
                !node.is_leaf || node.first_child.is_none(),
                "a box with nothing in it has no children"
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

    /// Everything with an id, with where it is, in the order the boxes were opened.
    #[must_use]
    pub fn placed(&self) -> &[Placed] {
        &self.placed
    }

    /// Where the box called `id` is, none for one that wasn't built.
    #[must_use]
    pub fn rect(&self, id: Id) -> Option<Rect> {
        self.placed
            .iter()
            .find(|placed| placed.id == id)
            .map(|placed| placed.rect)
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
mod tests;

#[cfg(test)]
mod fuzz;
