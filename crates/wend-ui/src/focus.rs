//! Which box of a layer has its keys, and the order Tab goes through them in.

use crate::id::Id;

/// The boxes of one layer that can have its keys, in the order Tab visits them, and which of
/// them has them, if any.
///
/// It knows nothing of what the boxes are or of how a key reaches one: the consumer says which
/// can take keys, asks who has them and sends the key there. A layer owns its own `Focus`, so the
/// keys of the layers under it are not affected by it.
///
/// What holds after every call: no `Id` is in the order twice, and whoever has the focus is in
/// the order.
#[derive(Debug, Clone, Default)]
pub struct Focus {
    order: Vec<Id>,
    /// The place in `order` of the box that has the keys.
    current: Option<usize>,
}

impl Focus {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Sets the boxes that can have the keys, in the order Tab goes through them. A box that
    /// is in it twice is kept where it first is. Whoever had the focus keeps it if it is still
    /// in the order, and nobody has it if not.
    pub fn set_order(&mut self, ids: &[Id]) {
        let had = self.current();
        self.order.clear();
        for &id in ids {
            if !self.order.contains(&id) {
                self.order.push(id);
            }
        }
        self.current = had.and_then(|id| self.position(id));
        self.check_invariants();
    }

    /// The boxes that can have the keys, in order.
    #[must_use]
    pub fn order(&self) -> &[Id] {
        &self.order
    }

    /// The box that has the keys, none when none does.
    #[must_use]
    pub fn current(&self) -> Option<Id> {
        self.order.get(self.current?).copied()
    }

    #[must_use]
    pub fn is_focused(&self, id: Id) -> bool {
        self.current() == Some(id)
    }

    /// Gives the keys to `id` and says whether it could be: it can't if it isn't in the order,
    /// and nothing changes then.
    pub fn focus(&mut self, id: Id) -> bool {
        let Some(position) = self.position(id) else {
            return false;
        };
        self.current = Some(position);
        self.check_invariants();
        true
    }

    /// Takes the keys from whoever has them.
    pub fn blur(&mut self) {
        self.current = None;
    }

    /// Gives the keys to the box after the one that has them, and to the first when the last
    /// has them or nobody does. It gives who has them, none when there is no box.
    pub fn focus_next(&mut self) -> Option<Id> {
        let last = self.order.len().checked_sub(1)?;
        self.current = Some(match self.current {
            Some(position) if position < last => position + 1,
            _ => 0,
        });
        self.check_invariants();
        self.current()
    }

    /// Gives the keys to the box before the one that has them, and to the last when the first
    /// has them or nobody does. It gives who has them, none when there is no box.
    pub fn focus_previous(&mut self) -> Option<Id> {
        let last = self.order.len().checked_sub(1)?;
        self.current = Some(match self.current {
            Some(position) if position > 0 => position - 1,
            _ => last,
        });
        self.check_invariants();
        self.current()
    }

    fn position(&self, id: Id) -> Option<usize> {
        self.order.iter().position(|&other| other == id)
    }

    /// Panics in a debug build when the order or the focus is broken.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (position, id) in self.order.iter().enumerate() {
            assert!(
                !self.order[..position].contains(id),
                "a box is in the order once"
            );
        }
        assert!(
            self.current
                .is_none_or(|position| position < self.order.len()),
            "the box that has the focus is in the order"
        );
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    const QUERY: Id = Id::new(1);
    const RESULTS: Id = Id::new(2);
    const PREVIEW: Id = Id::new(3);

    fn search() -> Focus {
        let mut focus = Focus::new();
        focus.set_order(&[QUERY, RESULTS, PREVIEW]);
        focus
    }

    #[test]
    fn nobody_has_the_focus_until_it_is_given() {
        let focus = search();

        assert_eq!(focus.current(), None);
        assert!(!focus.is_focused(QUERY));
    }

    #[test]
    fn next_goes_through_the_order_and_wraps() {
        let mut focus = search();

        assert_eq!(
            focus.focus_next(),
            Some(QUERY),
            "from nobody it is the first"
        );
        assert_eq!(focus.focus_next(), Some(RESULTS));
        assert_eq!(focus.focus_next(), Some(PREVIEW));
        assert_eq!(
            focus.focus_next(),
            Some(QUERY),
            "after the last it is the first"
        );
    }

    #[test]
    fn previous_goes_back_through_the_order_and_wraps() {
        let mut focus = search();

        assert_eq!(
            focus.focus_previous(),
            Some(PREVIEW),
            "from nobody it is the last"
        );
        assert_eq!(focus.focus_previous(), Some(RESULTS));
        assert!(focus.focus(QUERY));
        assert_eq!(
            focus.focus_previous(),
            Some(PREVIEW),
            "before the first it is the last"
        );
    }

    #[test]
    fn a_box_that_cannot_have_the_keys_is_refused() {
        let mut focus = search();
        assert!(focus.focus(RESULTS));

        assert!(!focus.focus(Id::new(9)));

        assert_eq!(focus.current(), Some(RESULTS), "nothing changed");
    }

    #[test]
    fn nothing_is_given_when_there_is_no_box() {
        let mut focus = Focus::new();

        assert_eq!(focus.focus_next(), None);
        assert_eq!(focus.focus_previous(), None);
        assert!(!focus.focus(QUERY));
    }

    #[test]
    fn a_new_order_keeps_the_focus_where_it_still_fits() {
        let mut focus = search();
        assert!(focus.focus(RESULTS));

        focus.set_order(&[PREVIEW, RESULTS]);
        assert_eq!(focus.current(), Some(RESULTS), "it moved with its box");
        assert_eq!(
            focus.focus_next(),
            Some(PREVIEW),
            "and the order is the new one"
        );

        focus.set_order(&[QUERY]);
        assert_eq!(focus.current(), None, "its box left");
    }

    #[test]
    fn a_box_named_twice_is_in_the_order_once() {
        let mut focus = Focus::new();

        focus.set_order(&[QUERY, RESULTS, QUERY]);

        assert_eq!(focus.order(), [QUERY, RESULTS]);
    }

    #[test]
    fn blur_takes_the_focus_away() {
        let mut focus = search();
        assert!(focus.focus(QUERY));

        focus.blur();

        assert_eq!(focus.current(), None);
        assert_eq!(focus.focus_next(), Some(QUERY));
    }
}
