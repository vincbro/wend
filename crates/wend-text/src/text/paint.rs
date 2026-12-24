//! A text keeps a layer of paints for each of its owners. This is where the layers are kept
//! apart, mapped through the text's edits, merged with the cells while drawing, and where the
//! owners' overlapping stretches are made apart for them.

use std::{mem, ops::Range};

use wend_term::theme::{Tag, Tier};

use super::Text;
use crate::buffer::Change;

/// A stretch of bytes drawn as a style tag of the theme.
///
/// The end may run past the text: a paint is its owner's, and the owner's ranges do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paint {
    pub range: Range<usize>,
    pub tag: Tag,
}

/// Who a layer of paints belongs to. A text keeps one layer for each, which its owner replaces
/// as a whole with [`Text::set_paints`], and the order of the variants is the order of
/// precedence between the layers: the one declared last is drawn over the ones before it.
///
/// The paints of every layer are apart, which `Sweep` and `Paints::tag_at` rely on: an owner
/// whose stretches overlap makes them apart first, with `flatten_worst` or `flatten_latest`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PaintSource {
    /// The words of the text as a language reads it, such as the keywords and the strings of
    /// code, with tags of the content tier, drawn under every other source that has the content
    /// tier. Where the language's own stretches nest, the one that starts last is the more
    /// specific and is the one drawn (see `flatten_latest`).
    ///
    /// The owner of the syntax sets this layer for the bytes in view, between `Text::lay_out` and
    /// `Text::draw`, and keeps it while the text and the syntax are what it was made from.
    Words,
    /// Stretches an owner colours as it says, for text that has no syntax to colour it: a
    /// preview, a menu, a box that says what is wrong. They are apart, and the tags are of the
    /// content tier.
    Tint,
    /// What a search found, drawn as a match: stretches that are apart, with tags of the
    /// selected tier, which take the `selected` layer of a cell, but only when the text's own
    /// selection left it empty. The owner sets them again for what is in view at every frame, so
    /// they hold what is drawn and no more.
    Matches,
    /// What is wrong with the text, drawn under it as the underline of its severity: stretches
    /// that are apart, with tags of the diagnostic tier, which take the `diagnostic` layer of a
    /// glyph and carry on over its tails. Where problems overlap the owner has made them apart
    /// already, the worst severity over the stretch (see `flatten_worst`), so a sweep never has
    /// two to choose from.
    Problems,
}

impl PaintSource {
    /// Every source, in the order of precedence.
    const ALL: [Self; 4] = [Self::Words, Self::Tint, Self::Matches, Self::Problems];

    /// How many layers a text has.
    const COUNT: usize = Self::ALL.len();

    /// The layer of a cell that the tags of the source are for, which `draw` writes them to
    /// without asking the tag. Every paint of the source is of this tier.
    fn tier(self) -> Tier {
        match self {
            Self::Words | Self::Tint => Tier::Content,
            Self::Matches => Tier::Selected,
            Self::Problems => Tier::Diagnostic,
        }
    }
}

/// Which of the paints that cover a byte is the one drawn there.
#[derive(Debug, Clone, Copy)]
enum Winner {
    /// The smallest tag, which for the diagnostic tags is the worst severity.
    Smallest,
    /// The one that starts last, which is the most specific where paints nest. Of paints that
    /// start together, the one that comes later in the order given.
    Latest,
}

/// Makes `paints` apart and puts them in `flat`, replacing what it held: where some overlap, the
/// stretch they share is painted as the smallest of their tags, which for the diagnostic tags is
/// the worst severity, and stretches that touch with the same tag are one paint. `paints` are in
/// the order they start and none is empty. `open` is scratch space, so its memory is reused.
pub fn flatten_worst(
    paints: impl Iterator<Item = Paint>,
    flat: &mut Vec<Paint>,
    open: &mut Vec<(usize, Tag)>,
) {
    flatten(Winner::Smallest, paints, flat, open);
}

/// Makes `paints` apart and puts them in `flat`, replacing what it held: where some overlap, the
/// stretch they share is painted as the one that starts last, so a string with an escape inside
/// it is the string, then the escape, then the string again. Paints that start together are told
/// apart by their order, the later winning. Stretches that touch with the same tag are one
/// paint. `paints` are in the order they start, and `open` is scratch space.
///
/// An empty paint covers no byte and is left out.
pub fn flatten_latest(
    paints: impl Iterator<Item = Paint>,
    flat: &mut Vec<Paint>,
    open: &mut Vec<(usize, Tag)>,
) {
    flatten(Winner::Latest, paints, flat, open);
}

/// The loop of both flatteners, which needs `paints` in the order they start: an owner that has
/// them in another order sorts them first, and a debug build says so when it didn't.
fn flatten(
    winner: Winner,
    paints: impl Iterator<Item = Paint>,
    flat: &mut Vec<Paint>,
    open: &mut Vec<(usize, Tag)>,
) {
    flat.clear();
    open.clear();
    let mut flattener = Flattener {
        winner,
        flat,
        open,
        at: 0,
    };
    for paint in paints {
        debug_assert!(
            paint.range.start >= flattener.at,
            "the paints are given in the order they start, got one at {} after one at {}",
            paint.range.start,
            flattener.at
        );
        flattener.advance(Some(paint.range.start));
        flattener.open.push((paint.range.end, paint.tag));
    }
    flattener.advance(None);
}

/// What `flatten` is in the middle of: everything before `at` is in `flat`, and `open` holds the
/// end and the tag of each paint that covers the byte `at`, in the order they were given.
struct Flattener<'a> {
    winner: Winner,
    flat: &'a mut Vec<Paint>,
    open: &'a mut Vec<(usize, Tag)>,
    at: usize,
}

impl Flattener<'_> {
    /// Paints the bytes up to `to`, or up to the end of the last paint for none, as each stretch
    /// between the ends of the paints that are open is the winner of them.
    fn advance(&mut self, to: Option<usize>) {
        while let Some(end) = self.open.iter().map(|&(end, _)| end).min()
            && to.is_none_or(|to| end < to)
        {
            self.paint_to(end);
            self.open.retain(|&(open_end, _)| open_end > end);
        }
        if let Some(to) = to {
            self.paint_to(to);
            self.at = to;
        }
    }

    /// Paints the bytes from `at` to `end` as the winner of the paints that are open, if there is
    /// one.
    fn paint_to(&mut self, end: usize) {
        let tag = match self.winner {
            Winner::Smallest => self.open.iter().map(|&(_, tag)| tag).min(),
            Winner::Latest => self.open.last().map(|&(_, tag)| tag),
        };
        let Some(tag) = tag else {
            return;
        };
        if end <= self.at {
            return;
        }
        match self.flat.last_mut() {
            Some(last) if last.range.end == self.at && last.tag == tag => last.range.end = end,
            _ => self.flat.push(Paint {
                range: self.at..end,
                tag,
            }),
        }
        self.at = end;
    }
}

/// What a text is drawn over with, a layer of paints for each [`PaintSource`].
///
/// After every public call each layer is in the order its paints start, none of them is empty,
/// and no two overlap. Every tag of a layer is of the tier of its source, so `draw` writes it to
/// the layer of the cell without asking the tag. A mapped layer keeps all of them, since the map
/// never turns the order of two bytes around. `check_invariants` checks them.
#[derive(Debug, Clone, Default)]
pub(super) struct Paints {
    layers: [Vec<Paint>; PaintSource::COUNT],
}

impl Paints {
    pub(super) fn layer(&self, source: PaintSource) -> &[Paint] {
        &self.layers[source as usize]
    }

    /// Takes `paints` as the layer of `source` and gives back, in `paints`, the empty vec of the
    /// layer it had, with its memory. Returns whether the layer changed, which it doesn't when
    /// `paints` says what it already did.
    pub(super) fn swap(&mut self, source: PaintSource, paints: &mut Vec<Paint>) -> bool {
        let layer = &mut self.layers[source as usize];
        let changed = *layer != *paints;
        if changed {
            mem::swap(layer, paints);
        }
        paints.clear();
        changed
    }

    /// Empties every layer, for a text that is replaced and has no edit to follow.
    pub(super) fn clear(&mut self) {
        for layer in &mut self.layers {
            layer.clear();
        }
    }

    /// Moves every paint to where its bytes are after `change`, so a layer follows the text
    /// between an edit and the next time its owner sets it. A paint that is left with no bytes is
    /// dropped.
    ///
    /// The start of a paint goes where `Change::map_pos` takes a position, and so does the end:
    /// text typed at the end of a paint or inside it is taken by it, so a paint runs on until its
    /// owner overwrites it. For a paint `3..6`, what an edit does to it:
    ///
    /// | Edit | Paint after it |
    /// |---|---|
    /// | Insert 2 bytes before it, at 2 | `5..8`, it moves |
    /// | Insert 2 bytes at its start, at 3 | `5..8`, it moves and the text is not in it |
    /// | Insert 2 bytes inside it, at 4 | `3..8`, it takes the text |
    /// | Insert 2 bytes at its end, at 6 | `3..8`, it takes the text |
    /// | Insert 2 bytes after it, at 7 | `3..6`, nothing |
    /// | Delete across its start, `2..4` | `2..4`, what is left of it |
    /// | Delete across its end, `5..8` | `3..5`, what is left of it |
    /// | Delete inside it, `4..5` | `3..5` |
    /// | Delete all of it or more, `2..8` | dropped |
    /// | Replace across its start, `2..4` by 1 byte | `3..5`, the new byte is in front of it |
    /// | Replace across its end, `5..8` by 2 bytes | `3..7`, it takes the new bytes |
    /// | Replace all of it, `3..6` by 2 bytes | dropped, the new bytes are not painted |
    ///
    /// One loop over each layer, which compacts it as it goes.
    pub(super) fn map(&mut self, change: &Change) {
        for layer in &mut self.layers {
            layer.retain_mut(|paint| {
                paint.range.start = change.map_pos(paint.range.start);
                paint.range.end = change.map_pos(paint.range.end);
                !paint.range.is_empty()
            });
        }
    }

    /// Finds what each byte of `source` is painted as, for bytes asked for in order.
    pub(super) fn sweep(&self, source: PaintSource) -> Sweep<'_> {
        Sweep {
            paints: self.layer(source),
            next: 0,
        }
    }

    /// The tag `byte` is painted as in `source`, found by a search of the layer, for a byte that
    /// is asked for alone. A `Sweep` is the way for bytes asked for in order.
    pub(super) fn tag_at(&self, source: PaintSource, byte: usize) -> Option<Tag> {
        let layer = self.layer(source);
        let after = layer.partition_point(|paint| paint.range.end <= byte);
        let paint = layer.get(after)?;
        paint.range.contains(&byte).then_some(paint.tag)
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for source in PaintSource::ALL {
            let layer = self.layer(source);
            assert!(
                layer.iter().all(|paint| !paint.range.is_empty())
                    && layer
                        .windows(2)
                        .all(|pair| pair[0].range.start <= pair[1].range.start),
                "{source:?} paints are in the order they start and none of them empty"
            );
            assert!(
                layer.iter().all(|paint| paint.tag.tier() == source.tier()),
                "{source:?} paints are of the {:?} tier",
                source.tier()
            );
            assert!(
                layer
                    .windows(2)
                    .all(|pair| pair[0].range.end <= pair[1].range.start),
                "{source:?} paints are apart"
            );
        }
    }
}

/// Walks a layer whose paints are apart, once, from its start to its end.
#[derive(Debug)]
pub(super) struct Sweep<'a> {
    paints: &'a [Paint],
    /// The first paint that doesn't end before the last byte asked for.
    next: usize,
}

impl Sweep<'_> {
    /// The tag `byte` is painted as, if it is. The bytes asked for must never go down, because
    /// the paints are passed as they are used up. A layer with no paint answers at its first
    /// compare.
    pub(super) fn tag_at(&mut self, byte: usize) -> Option<Tag> {
        while self
            .paints
            .get(self.next)
            .is_some_and(|paint| paint.range.end <= byte)
        {
            self.next += 1;
        }
        let paint = self.paints.get(self.next)?;
        paint.range.contains(&byte).then_some(paint.tag)
    }
}

impl Text {
    /// Replaces `range` of the text with `text` and moves every paint to where its bytes are
    /// after it, see `Paints::map`. The only way the text changes under the paints, but for the
    /// calls that replace all of it, which clear them.
    ///
    /// # Panics
    ///
    /// Where `Buffer::edit` does.
    pub(super) fn edit_buffer(&mut self, range: Range<usize>, text: &str) -> Change {
        let change = self.buffer.edit(range, text);
        self.paints.map(&change);
        change
    }

    /// Draws `paints` as the layer of `source`, in place of the one it had. They are in the order
    /// they start, apart, none of them is empty, and they have the tier `PaintSource::tier` says.
    /// They are of the text as it is, and follow its edits until they are set again.
    ///
    /// It leaves `paints` empty, with the memory of the layer it had, for the caller to fill
    /// again. A layer that is the one it has already changes nothing, so what is drawn stays
    /// clean.
    pub fn set_paints(&mut self, source: PaintSource, paints: &mut Vec<Paint>) {
        if self.paints.swap(source, paints) {
            self.mark_dirty();
            self.check_invariants();
        }
    }

    /// Drops every paint if the text was replaced since the buffer had `version`, which leaves no
    /// edit for them to follow.
    pub(super) fn forget_paints_if_replaced(&mut self, version: u64) {
        if self.buffer.version() != version {
            self.paints.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{
        canvas::{Canvas, Element},
        frame::{CellPosition, Frame},
        testing::probe,
    };

    use super::*;
    use crate::{
        buffer::Buffer,
        text::{ColumnPolicy, Selection, testing},
    };

    /// The layer `paints` say, each as a start, an end and a tag.
    fn layer(paints: &[(usize, usize, Tag)]) -> Vec<Paint> {
        paints
            .iter()
            .map(|&(start, end, tag)| Paint {
                range: start..end,
                tag,
            })
            .collect()
    }

    /// What the edit of `removed` bytes at `at`, which become `inserted` bytes, does to a paint
    /// of `3..6`: it ends up as `expected`, or is gone.
    #[track_caller]
    fn check(at: usize, removed: usize, inserted: usize, expected: Option<Range<usize>>) {
        let mut paints = Paints::default();
        paints.swap(PaintSource::Tint, &mut layer(&[(3, 6, Tag::Keyword)]));

        paints.map(&Change::new(at, removed, inserted));

        let found: Vec<_> = paints
            .layer(PaintSource::Tint)
            .iter()
            .map(|paint| paint.range.clone())
            .collect();
        assert_eq!(
            found,
            expected.into_iter().collect::<Vec<_>>(),
            "a paint of 3..6 after {removed} bytes at {at} become {inserted}"
        );
        paints.check_invariants();
    }

    #[test]
    fn text_inserted_before_a_paint_moves_it() {
        check(2, 0, 2, Some(5..8));
        check(0, 0, 3, Some(6..9));
    }

    #[test]
    fn text_inserted_at_the_start_of_a_paint_moves_it_and_is_not_in_it() {
        check(3, 0, 2, Some(5..8));
    }

    #[test]
    fn text_inserted_inside_a_paint_is_taken_by_it() {
        check(4, 0, 2, Some(3..8));
        check(5, 0, 1, Some(3..7));
    }

    #[test]
    fn text_inserted_at_the_end_of_a_paint_is_taken_by_it() {
        check(6, 0, 2, Some(3..8));
    }

    #[test]
    fn text_inserted_after_a_paint_leaves_it() {
        check(7, 0, 2, Some(3..6));
        check(100, 0, 2, Some(3..6));
    }

    #[test]
    fn deleting_across_the_start_of_a_paint_leaves_what_is_after_it() {
        check(2, 2, 0, Some(2..4));
        check(1, 3, 0, Some(1..3));
    }

    #[test]
    fn deleting_across_the_end_of_a_paint_leaves_what_is_before_it() {
        check(5, 3, 0, Some(3..5));
        check(6, 3, 0, Some(3..6));
    }

    #[test]
    fn deleting_inside_a_paint_shrinks_it() {
        check(4, 1, 0, Some(3..5));
    }

    #[test]
    fn deleting_all_of_a_paint_drops_it() {
        check(2, 6, 0, None);
        check(3, 3, 0, None);
    }

    #[test]
    fn replacing_across_the_start_of_a_paint_puts_the_new_text_in_front_of_it() {
        check(2, 2, 1, Some(3..5));
    }

    #[test]
    fn replacing_across_the_end_of_a_paint_is_taken_by_it() {
        check(5, 3, 2, Some(3..7));
    }

    #[test]
    fn replacing_all_of_a_paint_drops_it() {
        check(3, 3, 2, None);
        check(2, 5, 4, None);
    }

    #[test]
    fn replacing_text_that_starts_at_the_end_of_a_paint_is_taken_by_it() {
        check(6, 2, 4, Some(3..10));
        check(7, 2, 4, Some(3..6));
    }

    #[test]
    fn a_layer_keeps_its_order_and_loses_only_the_paints_that_are_gone() {
        let mut paints = Paints::default();
        let mut given = layer(&[
            (0, 2, Tag::Keyword),
            (4, 6, Tag::String),
            (8, 10, Tag::Comment),
        ]);
        paints.swap(PaintSource::Tint, &mut given);

        // The middle paint is deleted, and the one after it moves
        paints.map(&Change::new(3, 4, 0));

        assert_eq!(
            paints.layer(PaintSource::Tint),
            layer(&[(0, 2, Tag::Keyword), (4, 6, Tag::Comment)])
        );
        paints.check_invariants();
    }

    #[test]
    fn the_sources_are_numbered_in_the_order_they_are_declared() {
        for (index, source) in PaintSource::ALL.into_iter().enumerate() {
            assert_eq!(
                source as usize, index,
                "{source:?} is not where it is declared"
            );
        }
    }

    #[test]
    fn a_sweep_finds_the_paint_of_each_byte_including_the_gaps() {
        let mut paints = Paints::default();
        let mut given = layer(&[(0, 2, Tag::Border), (4, 6, Tag::Plain), (6, 8, Tag::Border)]);
        paints.swap(PaintSource::Tint, &mut given);
        let mut sweep = paints.sweep(PaintSource::Tint);

        let found: Vec<_> = (0..10).map(|byte| sweep.tag_at(byte)).collect();

        let border = Some(Tag::Border);
        let plain = Some(Tag::Plain);
        assert_eq!(
            found,
            [
                border, border, None, None, plain, plain, border, border, None, None
            ]
        );
    }

    #[test]
    fn a_search_finds_the_paint_of_a_byte_in_ordered_paints() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Matches,
            &mut layer(&[(2, 4, Tag::SearchMatch), (6, 7, Tag::SearchMatch)]),
        );

        let found: Vec<bool> = (0..9)
            .map(|byte| paints.tag_at(PaintSource::Matches, byte).is_some())
            .collect();

        assert_eq!(
            found,
            [false, false, true, true, false, false, true, false, false]
        );
    }

    #[test]
    fn a_search_in_no_paints_finds_nothing() {
        let paints = Paints::default();

        assert_eq!(paints.tag_at(PaintSource::Matches, 0), None);
    }

    #[test]
    #[should_panic(expected = "Matches paints are in the order they start and none of them empty")]
    fn a_layer_of_matches_with_an_empty_match_is_refused() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Matches,
            &mut layer(&[(1, 3, Tag::SearchMatch), (5, 5, Tag::SearchMatch)]),
        );

        paints.check_invariants();
    }

    #[test]
    #[should_panic(expected = "Matches paints are of the Selected tier")]
    fn a_layer_of_matches_that_is_not_of_the_tier_it_is_drawn_in_is_refused() {
        let mut paints = Paints::default();
        paints.swap(PaintSource::Matches, &mut layer(&[(1, 3, Tag::Keyword)]));

        paints.check_invariants();
    }

    #[test]
    #[should_panic(expected = "Tint paints are of the Content tier")]
    fn a_layer_of_tints_that_is_not_content_is_refused() {
        let mut paints = Paints::default();
        paints.swap(PaintSource::Tint, &mut layer(&[(1, 3, Tag::SearchMatch)]));

        paints.check_invariants();
    }

    #[test]
    #[should_panic(expected = "Matches paints are apart")]
    fn a_layer_of_matches_that_overlap_is_refused() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Matches,
            &mut layer(&[(1, 4, Tag::SearchMatch), (3, 6, Tag::SearchMatch)]),
        );

        paints.check_invariants();
    }

    /// What `flatten_worst` makes of `paints`, each as a start, an end and a tag.
    #[track_caller]
    fn check_flat(paints: &[(usize, usize, Tag)], expected: &[(usize, usize, Tag)]) {
        // What the vecs held before is gone
        let mut flat = layer(&[(90, 99, Tag::Keyword)]);
        let mut open = vec![(99, Tag::Keyword)];

        flatten_worst(layer(paints).into_iter(), &mut flat, &mut open);

        assert_eq!(flat, layer(expected), "{paints:?} made apart");
    }

    const ERROR: Tag = Tag::DiagnosticError;
    const WARNING: Tag = Tag::DiagnosticWarning;
    const HINT: Tag = Tag::DiagnosticHint;

    #[test]
    fn the_worst_tag_wins_where_paints_overlap() {
        check_flat(
            &[(0, 4, ERROR), (2, 6, HINT)],
            &[(0, 4, ERROR), (4, 6, HINT)],
        );
        check_flat(
            &[(0, 4, HINT), (2, 6, ERROR)],
            &[(0, 2, HINT), (2, 6, ERROR)],
        );
    }

    #[test]
    fn a_worse_paint_inside_a_milder_one_splits_it() {
        check_flat(
            &[(0, 10, HINT), (2, 4, ERROR)],
            &[(0, 2, HINT), (2, 4, ERROR), (4, 10, HINT)],
        );
    }

    #[test]
    fn a_chain_of_overlaps_takes_the_worst_of_each_stretch() {
        check_flat(
            &[(0, 5, HINT), (3, 8, WARNING), (6, 10, ERROR)],
            &[(0, 3, HINT), (3, 6, WARNING), (6, 10, ERROR)],
        );
    }

    #[test]
    fn paints_that_start_together_are_one_of_the_worst() {
        check_flat(&[(0, 3, HINT), (0, 5, WARNING)], &[(0, 5, WARNING)]);
    }

    #[test]
    fn paints_that_are_apart_stay_as_they_are() {
        check_flat(
            &[(0, 2, ERROR), (2, 4, HINT), (6, 8, ERROR)],
            &[(0, 2, ERROR), (2, 4, HINT), (6, 8, ERROR)],
        );
    }

    #[test]
    fn paints_that_touch_with_one_tag_are_one_paint() {
        check_flat(&[(0, 2, ERROR), (2, 4, ERROR)], &[(0, 4, ERROR)]);
    }

    #[test]
    fn no_paints_make_no_paints() {
        check_flat(&[], &[]);
    }

    /// What `flatten_latest` makes of `paints`, each as a start, an end and a tag.
    #[track_caller]
    fn check_latest(paints: &[(usize, usize, Tag)], expected: &[(usize, usize, Tag)]) {
        // What the vecs held before is gone
        let mut flat = layer(&[(90, 99, Tag::Keyword)]);
        let mut open = vec![(99, Tag::Keyword)];

        flatten_latest(layer(paints).into_iter(), &mut flat, &mut open);

        assert_eq!(flat, layer(expected), "{paints:?} made apart");
    }

    const STRING: Tag = Tag::String;
    const ESCAPE: Tag = Tag::Escape;
    const KEYWORD: Tag = Tag::Keyword;

    #[test]
    fn the_later_paint_wins_where_paints_nest() {
        // A string from 2 to 10 with an escape inside it from 4 to 6, which the string comes
        // back after
        check_latest(
            &[(2, 10, STRING), (4, 6, ESCAPE)],
            &[(2, 4, STRING), (4, 6, ESCAPE), (6, 10, STRING)],
        );
    }

    #[test]
    fn the_later_paint_wins_whatever_its_tag_is() {
        // The other way round to the worst one, which would keep the string
        check_latest(
            &[(2, 10, ESCAPE), (4, 6, STRING)],
            &[(2, 4, ESCAPE), (4, 6, STRING), (6, 10, ESCAPE)],
        );
    }

    #[test]
    fn of_paints_that_start_together_the_one_given_later_wins() {
        check_latest(
            &[(0, 5, STRING), (0, 3, KEYWORD)],
            &[(0, 3, KEYWORD), (3, 5, STRING)],
        );
        check_latest(&[(0, 3, KEYWORD), (0, 5, STRING)], &[(0, 5, STRING)]);
    }

    #[test]
    fn the_paint_that_started_last_keeps_the_stretch_when_the_outer_one_ends_first() {
        check_latest(
            &[(0, 5, STRING), (3, 8, ESCAPE)],
            &[(0, 3, STRING), (3, 8, ESCAPE)],
        );
    }

    #[test]
    fn nested_paints_come_back_out_one_after_another() {
        check_latest(
            &[(0, 10, STRING), (2, 8, ESCAPE), (4, 6, KEYWORD)],
            &[
                (0, 2, STRING),
                (2, 4, ESCAPE),
                (4, 6, KEYWORD),
                (6, 8, ESCAPE),
                (8, 10, STRING),
            ],
        );
    }

    #[test]
    fn latest_paints_that_touch_with_one_tag_are_one_paint() {
        check_latest(&[(0, 2, STRING), (2, 4, STRING)], &[(0, 4, STRING)]);
        check_latest(&[(0, 6, STRING), (2, 4, STRING)], &[(0, 6, STRING)]);
    }

    #[test]
    fn latest_paints_that_are_apart_stay_as_they_are() {
        check_latest(
            &[(0, 2, KEYWORD), (3, 5, STRING)],
            &[(0, 2, KEYWORD), (3, 5, STRING)],
        );
    }

    #[test]
    fn an_empty_paint_covers_no_byte() {
        check_latest(&[(0, 6, STRING), (3, 3, ESCAPE)], &[(0, 6, STRING)]);
        check_latest(
            &[(0, 6, STRING), (6, 6, ESCAPE), (6, 8, KEYWORD)],
            &[(0, 6, STRING), (6, 8, KEYWORD)],
        );
        check_latest(&[(2, 2, ESCAPE)], &[]);
    }

    #[test]
    fn no_paints_make_no_latest_paints() {
        check_latest(&[], &[]);
    }

    #[test]
    fn a_latest_paint_that_starts_before_the_text_in_view_keeps_its_start() {
        // The highlights of a range can start before it, and the layer says so
        check_latest(
            &[(0, 100, STRING), (90, 95, ESCAPE)],
            &[(0, 90, STRING), (90, 95, ESCAPE), (95, 100, STRING)],
        );
    }

    #[test]
    #[should_panic(expected = "the paints are given in the order they start")]
    fn paints_that_are_not_in_the_order_they_start_are_refused_by_the_worst_flatten() {
        check_flat(&[(4, 6, ERROR), (2, 3, HINT)], &[]);
    }

    #[test]
    #[should_panic(expected = "the paints are given in the order they start")]
    fn paints_that_are_not_in_the_order_they_start_are_refused_by_the_latest_flatten() {
        check_latest(&[(4, 6, STRING), (2, 3, ESCAPE)], &[]);
    }

    #[test]
    #[should_panic(expected = "Words paints are of the Content tier")]
    fn a_layer_of_words_that_is_not_content_is_refused() {
        let mut paints = Paints::default();
        paints.swap(PaintSource::Words, &mut layer(&[(1, 3, Tag::SearchMatch)]));

        paints.check_invariants();
    }

    #[test]
    #[should_panic(expected = "Words paints are apart")]
    fn a_layer_of_words_that_overlap_is_refused() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Words,
            &mut layer(&[(1, 4, STRING), (3, 6, ESCAPE)]),
        );

        paints.check_invariants();
    }

    /// What each of the first `cols` cells of the first row of `shown` is underlined as.
    fn underlines(shown: &mut Text, cols: u16) -> Vec<Option<Tag>> {
        let rect = shown.rect();
        let mut frame = Frame::new(rect.area, None);
        shown.render(rect, &mut Canvas::root(&mut frame, &probe::theme()));
        (0..cols)
            .map(|col| probe::diagnostic(frame.get(CellPosition::new(col, 0))))
            .collect()
    }

    #[test]
    fn problems_are_drawn_as_wrong_until_they_are_replaced() {
        let mut shown = testing::text("abcd", 20, 2);
        let mut problems = layer(&[(1, 3, WARNING)]);
        shown.set_paints(PaintSource::Problems, &mut problems);
        let warning = Some(Tag::DiagnosticWarning);
        assert_eq!(
            underlines(&mut shown, 4),
            [None, warning, warning, None],
            "the bytes of the problem"
        );
        assert!(problems.is_empty(), "left for the caller to fill again");

        problems.extend(layer(&[(3, 4, ERROR)]));
        shown.set_paints(PaintSource::Problems, &mut problems);
        assert_eq!(
            underlines(&mut shown, 4),
            [None, None, None, Some(Tag::DiagnosticError)],
            "only the ones it was last given"
        );
    }

    #[test]
    fn problems_that_are_the_ones_it_has_leave_the_text_clean() {
        let mut shown = testing::text("abcd", 20, 2);
        let mut problems = layer(&[(1, 3, WARNING)]);
        shown.set_paints(PaintSource::Problems, &mut problems);
        shown.mark_drawn();

        problems.extend(layer(&[(1, 3, WARNING)]));
        shown.set_paints(PaintSource::Problems, &mut problems);
        assert!(!shown.is_dirty(), "the same problems change nothing drawn");
        assert_eq!(problems, vec![], "left empty as well");

        problems.extend(layer(&[(0, 1, HINT)]));
        shown.set_paints(PaintSource::Problems, &mut problems);
        assert!(shown.is_dirty(), "other problems do");
    }

    #[test]
    fn a_problem_underlines_the_tails_of_a_wide_glyph_and_no_blank_cell() {
        // The wide glyph takes two cells, and the problem runs on past the end of the text, where
        // the cell the cursor ends up in is the last it underlines
        let mut shown = testing::text("a漢b", 20, 2);
        shown.set_paints(PaintSource::Problems, &mut layer(&[(1, 99, HINT)]));

        let hint = Some(Tag::DiagnosticHint);
        assert_eq!(
            underlines(&mut shown, 7),
            [None, hint, hint, hint, hint, None, None]
        );
    }

    #[test]
    fn a_frozen_text_draws_no_problems() {
        let mut shown = testing::text("abcd", 20, 2);
        shown.set_paints(PaintSource::Problems, &mut layer(&[(1, 3, ERROR)]));
        shown.set_frozen(true);

        assert_eq!(underlines(&mut shown, 4), [None; 4]);
        assert_eq!(
            testing::paints_of(&shown, PaintSource::Problems),
            layer(&[(1, 3, ERROR)]),
            "they are kept for when it is thawed"
        );
        shown.set_frozen(false);
        assert_eq!(underlines(&mut shown, 4)[1], Some(Tag::DiagnosticError));
    }

    #[test]
    fn problems_follow_the_text_when_it_is_typed_in() {
        let mut shown = testing::text("abcd", 20, 2);
        shown.set_paints(PaintSource::Problems, &mut layer(&[(2, 4, ERROR)]));
        shown.set_selection(Selection::point(0), ColumnPolicy::Sync);

        shown.insert('x');

        let error = Some(Tag::DiagnosticError);
        assert_eq!(
            testing::paints_of(&shown, PaintSource::Problems),
            layer(&[(3, 5, ERROR)])
        );
        assert_eq!(underlines(&mut shown, 5), [None, None, None, error, error]);
    }

    #[test]
    #[should_panic(expected = "Problems paints are of the Diagnostic tier")]
    fn a_layer_of_problems_that_is_not_of_the_tier_it_is_drawn_in_is_refused() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Problems,
            &mut layer(&[(1, 3, Tag::SearchMatch)]),
        );

        paints.check_invariants();
    }

    #[test]
    #[should_panic(expected = "Problems paints are apart")]
    fn a_layer_of_problems_that_overlap_is_refused() {
        let mut paints = Paints::default();
        paints.swap(
            PaintSource::Problems,
            &mut layer(&[(1, 4, ERROR), (3, 6, HINT)]),
        );

        paints.check_invariants();
    }

    #[test]
    fn a_sweep_of_no_paints_finds_nothing() {
        let paints = Paints::default();
        let mut sweep = paints.sweep(PaintSource::Tint);

        assert_eq!((sweep.tag_at(0), sweep.tag_at(9)), (None, None));
    }

    #[test]
    fn setting_paints_takes_them_and_gives_back_an_empty_vec_with_the_memory_it_had() {
        let mut shown = testing::text("one two three", 20, 3);
        let mut first = layer(&[(0, 3, Tag::Keyword)]);
        shown.set_paints(PaintSource::Tint, &mut first);
        assert!(first.is_empty(), "the paints are taken, none left over");
        assert_eq!(
            testing::paints_of(&shown, PaintSource::Tint),
            layer(&[(0, 3, Tag::Keyword)])
        );
        let memory = testing::paints_of(&shown, PaintSource::Tint).as_ptr();

        let mut second = layer(&[(4, 7, Tag::String)]);
        shown.set_paints(PaintSource::Tint, &mut second);

        assert_eq!(second, Vec::new());
        assert_eq!(
            second.as_ptr(),
            memory,
            "the vec that comes back is the layer that was there"
        );
    }

    #[test]
    fn setting_the_paints_a_text_has_marks_nothing_dirty() {
        let mut shown = testing::text("one two three", 20, 3);
        let mut paints = layer(&[(0, 3, Tag::Keyword)]);
        shown.set_paints(PaintSource::Tint, &mut paints);
        shown.mark_drawn();

        paints.extend(layer(&[(0, 3, Tag::Keyword)]));
        shown.set_paints(PaintSource::Tint, &mut paints);
        assert!(!shown.is_dirty(), "the same paints change nothing");

        paints.extend(layer(&[(0, 3, Tag::String)]));
        shown.set_paints(PaintSource::Tint, &mut paints);
        assert!(shown.is_dirty(), "other paints are drawn");
    }

    #[test]
    fn a_layer_never_keeps_a_paint_with_no_bytes() {
        let mut shown = testing::text("one two three", 20, 3);
        let mut paints = layer(&[(0, 3, Tag::Keyword), (4, 7, Tag::String)]);
        shown.set_paints(PaintSource::Tint, &mut paints);
        // "two", the whole of the second paint
        shown.set_selection(Selection::new(4, 6), ColumnPolicy::Sync);

        shown.delete_selection();

        assert_eq!(
            testing::paints_of(&shown, PaintSource::Tint),
            layer(&[(0, 3, Tag::Keyword)]),
            "the paint that was deleted is gone, not left empty"
        );
    }

    #[test]
    fn typing_inside_a_painted_word_keeps_it_painted() {
        let mut shown = testing::text("one two", 20, 3);
        shown.set_paints(PaintSource::Tint, &mut layer(&[(0, 3, Tag::Keyword)]));
        shown.set_selection(Selection::point(1), ColumnPolicy::Sync);

        shown.insert('x');

        assert_eq!(
            testing::paints_of(&shown, PaintSource::Tint),
            layer(&[(0, 4, Tag::Keyword)])
        );
    }

    #[test]
    fn a_text_that_is_replaced_has_no_paints_left() {
        let tinted = || {
            let mut shown = testing::text("one two", 20, 3);
            shown.set_paints(PaintSource::Tint, &mut layer(&[(0, 3, Tag::Keyword)]));
            shown
        };

        let mut opened = tinted();
        opened.open_buffer(Buffer::from("other"));
        assert!(
            testing::paints_of(&opened, PaintSource::Tint).is_empty(),
            "open_buffer"
        );

        let mut updated = tinted();
        updated.update(b"other").unwrap();
        assert!(
            testing::paints_of(&updated, PaintSource::Tint).is_empty(),
            "update"
        );

        let mut reverted = testing::text("one two", 20, 3);
        reverted.insert('x');
        reverted.set_paints(PaintSource::Tint, &mut layer(&[(0, 3, Tag::Keyword)]));
        reverted.revert();
        assert!(
            testing::paints_of(&reverted, PaintSource::Tint).is_empty(),
            "revert"
        );
    }

    #[test]
    fn an_update_that_leaves_the_text_as_it_is_leaves_its_paints() {
        let mut shown = testing::text("one two", 20, 3);
        shown.insert('x');
        shown.set_paints(PaintSource::Tint, &mut layer(&[(0, 3, Tag::Keyword)]));

        // The buffer has edits, so the new file is only what it is clean as
        shown.update(b"other").unwrap();

        assert_eq!(
            testing::paints_of(&shown, PaintSource::Tint),
            layer(&[(0, 3, Tag::Keyword)])
        );
    }
}
