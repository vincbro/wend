//! What the tests of a layout measure with.

use super::Source;
use crate::{fixed::Fixed, id::Id};

#[derive(Debug, Clone, Copy)]
pub(super) struct Extent {
    width: Fixed,
    height: Fixed,
}

impl Extent {
    pub(super) const fn new(width: Fixed, height: Fixed) -> Self {
        Self { width, height }
    }
}

/// A source that asks a function for both sizes, with all the room there is for the width.
pub(super) struct Measure<F>(pub(super) F);

impl<F: FnMut(Id, Fixed) -> Extent> Source for Measure<F> {
    fn width(&mut self, id: Id) -> Fixed {
        (self.0)(id, Fixed::MAX).width
    }

    fn height(&mut self, id: Id, width: Fixed) -> Fixed {
        (self.0)(id, width).height
    }
}
