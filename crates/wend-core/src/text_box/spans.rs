use std::{iter::Peekable, ops};

/// Finds what one byte after another is marked with, from stretches in the order they start,
/// such as the highlights that `Syntax::highlights` gives.
pub(super) struct Spans<'a, T: Copy, I: Iterator<Item = (ops::Range<usize>, T)>> {
    ahead: Peekable<I>,
    /// The stretches the last byte is inside, with where each ends. The most specific one
    /// is last.
    open: &'a mut Vec<(usize, T)>,
}

impl<'a, T: Copy, I: Iterator<Item = (ops::Range<usize>, T)>> Spans<'a, T, I> {
    /// `open` is only borrowed so its memory outlives the highlighter and gets reused.
    pub(super) fn new(spans: I, open: &'a mut Vec<(usize, T)>) -> Self {
        open.clear();
        Self {
            ahead: spans.peekable(),
            open,
        }
    }

    /// The mark of `byte` from the stretch that started last. The bytes asked for must never
    /// go down, because the stretches are used up as they are passed.
    pub(super) fn at(&mut self, byte: usize) -> Option<T> {
        self.pass_to(byte);
        self.open.last().map(|(_, mark)| *mark)
    }

    /// The mark of `byte` that is ordered first of every stretch it is inside, for bytes asked
    /// for the same way as `at`.
    pub(super) fn first_in_order_at(&mut self, byte: usize) -> Option<T>
    where
        T: Ord,
    {
        self.pass_to(byte);
        self.open.iter().map(|(_, mark)| *mark).min()
    }

    fn pass_to(&mut self, byte: usize) {
        while let Some((span, highlight)) = self.ahead.next_if(|(span, _)| span.start <= byte) {
            self.open.push((span.end, highlight));
        }
        self.open.retain(|(end, _)| *end > byte);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{diagnostics::Severity, syntax::Highlight};

    #[test]
    fn the_worst_severity_wins_where_they_overlap() {
        let spans = [(0..4, Severity::Error), (2..6, Severity::Hint)];
        let mut open = vec![];
        let mut marks = Spans::new(spans.into_iter(), &mut open);

        let found: Vec<_> = (0..7).map(|byte| marks.first_in_order_at(byte)).collect();

        let error = Some(Severity::Error);
        let hint = Some(Severity::Hint);
        assert_eq!(found, [error, error, error, error, hint, hint, None]);
    }

    #[test]
    fn the_later_stretch_wins_where_they_overlap() {
        // A string from 2 to 10 with an escape inside it from 4 to 6
        let spans = [(2..10, Highlight::String), (4..6, Highlight::Escape)];
        let mut open = vec![];
        let mut highlights = Spans::new(spans.into_iter(), &mut open);

        let found: Vec<_> = (0..11).map(|byte| highlights.at(byte)).collect();

        let string = Some(Highlight::String);
        let escape = Some(Highlight::Escape);
        assert_eq!(
            found,
            [
                None, None, string, string, escape, escape, string, string, string, string, None
            ],
            "the string is 2..10 and the escape 4..6 wins inside it"
        );
    }
}
