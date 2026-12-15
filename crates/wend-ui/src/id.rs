/// Names something the interface holds: a value that moves, or a box in a layout. Whoever sets it
/// picks the number and keeps it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Id(u32);

impl Id {
    #[must_use]
    pub const fn new(number: u32) -> Self {
        Self(number)
    }

    /// The number it was made from.
    #[must_use]
    pub const fn number(self) -> u32 {
        self.0
    }
}
