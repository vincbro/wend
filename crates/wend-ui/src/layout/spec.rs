use super::Axis;
use crate::fixed::Fixed;

/// The way a box lays out what is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Direction {
    /// Side by side, from the left.
    Row,
    /// One under the other, from the top.
    Column,
}

impl Direction {
    /// The way along the screen its children go.
    pub(super) const fn axis(self) -> Axis {
        match self {
            Self::Row => Axis::Horizontal,
            Self::Column => Axis::Vertical,
        }
    }
}

/// Where what is smaller than the room it has sits in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Start,
    Center,
    End,
}

impl Align {
    /// How far in something of `size` sits when there are `room` units for it, none when there
    /// aren't enough.
    pub(super) fn offset(self, room: Fixed, size: Fixed) -> Fixed {
        let spare = (room - size).max(Fixed::ZERO);
        match self {
            Self::Start => Fixed::ZERO,
            Self::Center => Fixed::from_raw(spare.raw() / 2),
            Self::End => spare,
        }
    }
}

/// How big a box is along one of its sides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Size {
    /// So many units.
    Fixed(Fixed),
    /// As big as what is in it, at least `min` and at most `max`.
    Fit { min: Fixed, max: Fixed },
    /// As much of what is left as it can have once the boxes that aren't `Grow` have theirs,
    /// shared with the others that grow, at least `min` and at most `max`.
    Grow { min: Fixed, max: Fixed },
}

impl Size {
    /// As big as what is in it.
    pub const FIT: Self = Self::Fit {
        min: Fixed::ZERO,
        max: Fixed::MAX,
    };
    /// All that is left.
    pub const GROW: Self = Self::Grow {
        min: Fixed::ZERO,
        max: Fixed::MAX,
    };

    /// A whole number of units.
    #[must_use]
    pub const fn units(units: i32) -> Self {
        Self::Fixed(Fixed::from_units(units))
    }

    /// All that is left, up to `max` units.
    #[must_use]
    pub const fn grow_to(max: i32) -> Self {
        Self::Grow {
            min: Fixed::ZERO,
            max: Fixed::from_units(max),
        }
    }

    /// The smallest and the largest it can be.
    pub(super) fn limits(self) -> (Fixed, Fixed) {
        match self {
            Self::Fixed(size) => (size, size),
            Self::Fit { min, max } | Self::Grow { min, max } => (min, max),
        }
    }

    /// `size` kept between the limits, which a minimum that is above the maximum wins over.
    pub(super) fn clamp(self, size: Fixed) -> Fixed {
        let (min, max) = self.limits();
        size.min(max).max(min)
    }
}

/// Room kept free inside the edges of a box.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Insets {
    pub left: Fixed,
    pub top: Fixed,
    pub right: Fixed,
    pub bottom: Fixed,
}

impl Insets {
    pub const NONE: Self = Self::all(Fixed::ZERO);

    /// The same on every side.
    #[must_use]
    pub const fn all(size: Fixed) -> Self {
        Self {
            left: size,
            top: size,
            right: size,
            bottom: size,
        }
    }

    /// `across` on the left and right, `down` above and below.
    #[must_use]
    pub const fn symmetric(across: Fixed, down: Fixed) -> Self {
        Self {
            left: across,
            top: down,
            right: across,
            bottom: down,
        }
    }
}

/// How a box is sized and how it lays out what is in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spec {
    /// The way its children go.
    pub direction: Direction,
    pub width: Size,
    pub height: Size,
    /// Room kept free inside its edges.
    pub padding: Insets,
    /// Room between its children.
    pub gap: Fixed,
    /// Where its children sit along the way they go, when there is room left over.
    pub main: Align,
    /// Where each sits across it.
    pub cross: Align,
}

impl Spec {
    /// A box whose children go side by side, as big as they are.
    #[must_use]
    pub const fn row() -> Self {
        Self::new(Direction::Row)
    }

    /// A box whose children go one under the other, as big as they are.
    #[must_use]
    pub const fn column() -> Self {
        Self::new(Direction::Column)
    }

    const fn new(direction: Direction) -> Self {
        Self {
            direction,
            width: Size::FIT,
            height: Size::FIT,
            padding: Insets::NONE,
            gap: Fixed::ZERO,
            main: Align::Start,
            cross: Align::Start,
        }
    }

    /// How big it is along `axis`.
    pub(super) const fn size_on(&self, axis: Axis) -> Size {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }

    /// The room kept free at the start and at the end of `axis`.
    pub(super) const fn padding_on(&self, axis: Axis) -> (Fixed, Fixed) {
        match axis {
            Axis::Horizontal => (self.padding.left, self.padding.right),
            Axis::Vertical => (self.padding.top, self.padding.bottom),
        }
    }

    #[must_use]
    pub const fn width(self, width: Size) -> Self {
        Self { width, ..self }
    }

    #[must_use]
    pub const fn height(self, height: Size) -> Self {
        Self { height, ..self }
    }

    #[must_use]
    pub const fn size(self, width: Size, height: Size) -> Self {
        Self {
            width,
            height,
            ..self
        }
    }

    #[must_use]
    pub const fn padding(self, padding: Insets) -> Self {
        Self { padding, ..self }
    }

    #[must_use]
    pub const fn gap(self, gap: Fixed) -> Self {
        Self { gap, ..self }
    }

    #[must_use]
    pub const fn main(self, main: Align) -> Self {
        Self { main, ..self }
    }

    #[must_use]
    pub const fn cross(self, cross: Align) -> Self {
        Self { cross, ..self }
    }
}

/// How big something that is measured is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Extent {
    pub width: Fixed,
    pub height: Fixed,
}

impl Extent {
    #[must_use]
    pub const fn new(width: Fixed, height: Fixed) -> Self {
        Self { width, height }
    }
}
