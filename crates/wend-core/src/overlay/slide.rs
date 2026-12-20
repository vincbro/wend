//! The unfolding of a window from its middle row as it opens, and its folding back as it closes.
//!
//! A window is drawn apart, onto a frame of its own, and laid over the screen as far as it has
//! unfolded: the rows around its middle that are shown so far. What is drawn apart is kept, so
//! that a window that closes can leave as it was: the overlay itself is closed at once and may
//! show nothing any more.

use std::{ops::Range, time::Duration};

use az::SaturatingAs;
use wend_term::units;
use wend_ui::{Animator, Easing, Fixed, Id};

use super::Shown;
use crate::{
    config::Animation,
    frame::{Area, Frame, Layer},
    layout::Canvas,
};

/// What the values that make a window unfold are part of, so that the screen is out of date when
/// one changes.
const OWNER: Id = Id::new(0);

/// A window that is open: what it drew last, and the value that is how many of its rows are still
/// folded away.
#[derive(Debug)]
struct Surface {
    shown: Shown,
    id: Id,
    frame: Frame,
    /// Whether it has not been drawn yet, so it has not started to unfold. The first draw clears
    /// it whether or not an unfolding starts, since a time of none starts none.
    is_new: bool,
}

/// A window that closed, and is on its way to being folded away.
#[derive(Debug)]
struct Ghost {
    id: Id,
    frame: Frame,
    /// How many windows that stayed open are under it, which says what it is drawn over.
    depth: usize,
    /// The rows of it that drew anything, which it folds away from the middle of.
    span: Range<u16>,
    /// When it is out of sight.
    until: Duration,
}

/// The windows that are open or on their way out, and how far each is unfolded.
///
/// After every public call:
/// - No two surfaces are of the same window, and no id is held by two of the surfaces and ghosts.
/// - The ghosts are in the order of their depth, the lowest first.
/// - No ghost has a cursor, since nobody is at its keys, and none is past its time.
#[derive(Debug)]
pub(super) struct Slides {
    animation: Animation,
    animator: Animator,
    surfaces: Vec<Surface>,
    /// The windows on their way out, the lowest first.
    ghosts: Vec<Ghost>,
    /// The size of the screen they were drawn for.
    area: Area,
    /// The number of the next id.
    serial: u32,
    now: Duration,
}

impl Slides {
    pub(super) fn new(animation: Animation) -> Self {
        Self {
            animation,
            animator: Animator::new(),
            surfaces: Vec::new(),
            ghosts: Vec::new(),
            area: Area::new(0, 0),
            serial: 1,
            now: Duration::ZERO,
        }
    }

    pub(super) fn set_animation(&mut self, animation: Animation) {
        self.animation = animation;
    }

    /// Checks the rules every public function has to leave it in. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for (index, surface) in self.surfaces.iter().enumerate() {
            assert!(
                self.surfaces[..index]
                    .iter()
                    .all(|other| other.shown != surface.shown),
                "a window has one surface, which is what it drew last"
            );
        }
        let ids: Vec<Id> = self
            .surfaces
            .iter()
            .map(|surface| surface.id)
            .chain(self.ghosts.iter().map(|ghost| ghost.id))
            .collect();
        for (index, id) in ids.iter().enumerate() {
            assert!(
                !ids[..index].contains(id),
                "an id is one window's, or two would unfold as one"
            );
        }
        assert!(
            self.ghosts.is_sorted_by_key(|ghost| ghost.depth),
            "the ghosts are drawn from the lowest up"
        );
        for ghost in &self.ghosts {
            assert!(
                ghost.frame.cursor().is_none(),
                "nobody is at the keys of a window that has left"
            );
            assert!(
                ghost.until > self.now,
                "a ghost that is out of sight is taken away by the tick that says so"
            );
        }
    }

    /// Says it is `now` since the editor started.
    pub(super) fn tick(&mut self, now: Duration) {
        self.now = now.max(self.now);
        self.animator.step(self.now, Fixed::ONE);
        let now = self.now;
        let animator = &mut self.animator;
        self.ghosts.retain(|ghost| {
            let is_out = ghost.until <= now;
            if is_out {
                animator.remove(ghost.id);
            }
            !is_out
        });
        self.check_invariants();
    }

    /// Lets every window that is on its way be where it is going, for a test that reads the
    /// screen without waiting for time.
    #[cfg(test)]
    pub(super) fn finish(&mut self) {
        self.tick(self.now.saturating_add(Duration::from_secs(3600)));
    }

    /// When it next looks different, none while nothing unfolds.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.animator.next_wake()
    }

    /// Whether a window has moved since the last draw.
    pub(super) fn is_dirty(&self) -> bool {
        self.animator.is_dirty(OWNER)
    }

    /// Starts a draw on a screen of `area`. A window that was on its way out at another size is
    /// gone, since it would be drawn where it never was.
    pub(super) fn begin(&mut self, area: Area) {
        if area != self.area {
            self.area = area;
            for ghost in self.ghosts.drain(..) {
                self.animator.remove(ghost.id);
            }
        }
        self.check_invariants();
    }

    /// Ends a draw, which has shown everything that moved.
    pub(super) fn end(&mut self) {
        self.animator.clear_dirty();
    }

    /// Draws `window` apart, and lays it over `canvas` how far it has unfolded.
    pub(super) fn draw(
        &mut self,
        shown: Shown,
        canvas: &mut Canvas<'_>,
        window: impl FnOnce(&mut Canvas<'_>),
    ) {
        let area = canvas.frame_area();
        let index = if let Some(index) = self
            .surfaces
            .iter()
            .position(|surface| surface.shown == shown)
        {
            index
        } else {
            let id = Id::new(self.serial);
            self.serial = self.serial.wrapping_add(1).max(1);
            self.animator.own(id, OWNER);
            self.surfaces.push(Surface {
                shown,
                id,
                frame: Frame::new(area, None),
                is_new: true,
            });
            self.surfaces.len() - 1
        };
        let surface = &mut self.surfaces[index];
        if surface.frame.area() == area {
            surface.frame.clear();
        } else {
            surface.frame.resize(area);
        }
        window(&mut canvas.offscreen(&mut surface.frame));
        if surface.is_new {
            surface.is_new = false;
            let open = self.animation.open.duration();
            if let Some(span) = rows_of(&surface.frame).filter(|_| !open.is_zero()) {
                self.animator
                    .set(surface.id, units::of(span.end - span.start));
                self.animator
                    .animate(self.now, surface.id, Fixed::ZERO, open, Easing::EaseOut);
            }
        }
        let hidden = rows_hidden(&self.animator, surface.id);
        let shown = if hidden == 0 {
            0..area.rows
        } else {
            rows_of(&surface.frame).map_or(0..0, |span| unfolded(&span, hidden))
        };
        canvas.lay_over(&surface.frame, shown);
        self.check_invariants();
    }

    /// Takes what `shown` drew last, if it was drawn, and folds it away. `depth` is how many of
    /// the windows that stay open are under it.
    pub(super) fn closed(&mut self, shown: Shown, depth: usize) {
        let Some(index) = self
            .surfaces
            .iter()
            .position(|surface| surface.shown == shown)
        else {
            return;
        };
        let Surface { id, mut frame, .. } = self.surfaces.remove(index);
        let close = self.animation.close.duration();
        let Some(span) = rows_of(&frame).filter(|_| !close.is_zero()) else {
            self.animator.remove(id);
            self.check_invariants();
            return;
        };
        // Nobody is at the keys of what has left
        frame.forget_cursor();
        self.animator.animate(
            self.now,
            id,
            units::of(span.end - span.start),
            close,
            Easing::EaseIn,
        );
        let at = self.ghosts.partition_point(|ghost| ghost.depth <= depth);
        self.ghosts.insert(
            at,
            Ghost {
                id,
                frame,
                depth,
                span,
                until: self.now.saturating_add(close),
            },
        );
        self.check_invariants();
    }

    /// Draws the windows on their way out that go over `depth` windows or fewer, from the one
    /// at `from` on, and returns where the ones left start.
    pub(super) fn draw_ghosts(&self, from: usize, depth: usize, canvas: &mut Canvas<'_>) -> usize {
        let mut next = from;
        while let Some(ghost) = self.ghosts.get(next).filter(|ghost| ghost.depth <= depth) {
            let hidden = rows_hidden(&self.animator, ghost.id);
            canvas.lay_over(&ghost.frame, unfolded(&ghost.span, hidden));
            next += 1;
        }
        next
    }
}

/// How many rows of the window of `id` are folded away.
fn rows_hidden(animator: &Animator, id: Id) -> u16 {
    animator.value(id).round().max(0).saturating_as()
}

/// The rows of a window of `span` that are shown when `hidden` of them are folded away, which
/// are the ones around the middle, so a window grows out of its middle row and goes back into it.
fn unfolded(span: &Range<u16>, hidden: u16) -> Range<u16> {
    let hidden = hidden.min(span.end - span.start);
    let above = hidden / 2;
    let below = hidden - above;
    span.start + above..span.end - below
}

/// The rows from the first to the last that a window drew on, none when it drew nothing. A
/// window is always above the bottom layer, which is the text.
fn rows_of(frame: &Frame) -> Option<Range<u16>> {
    let mut rows = frame
        .iter()
        .filter_map(|(at, cell)| (cell.layer != Layer::BOTTOM).then_some(at.row));
    let first = rows.next()?;
    let (first, last) = rows.fold((first, first), |(first, last), row| {
        (first.min(row), last.max(row))
    });
    Some(first..last + 1)
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        config::{Config, Millis},
        frame::{Cell, CellPosition, Grapheme, Rect},
        layout::Element,
        theme::Theme,
    };

    fn screen() -> Area {
        Area::new(10, 8)
    }

    /// A box of 3 rows from row 2, drawn above the bottom layer, with the cursor in it.
    struct Window;

    impl Element for Window {
        fn is_dirty(&self) -> bool {
            false
        }

        fn render(&mut self, _: Rect, canvas: &mut Canvas<'_>) {
            let cell = Cell {
                grapheme: Grapheme::from_char('w'),
                ..Cell::default()
            };
            let spots = (2..5).flat_map(|row| (0..4).map(move |col| CellPosition::new(col, row)));
            for spot in spots {
                canvas.write(spot, cell);
            }
            canvas.set_cursor(CellPosition::new(1, 3));
        }
    }

    fn slides(open: u64, close: u64) -> Slides {
        let animation = Animation {
            open: Millis::new(open),
            close: Millis::new(close),
            ..Config::default().animation
        };
        Slides::new(animation)
    }

    fn ms(millis: u64) -> Duration {
        Duration::from_millis(millis)
    }

    /// Draws the window on a screen and returns what is drawn, as the rows the `w`s are on.
    fn draw(slides: &mut Slides) -> (Frame, Option<Range<u16>>) {
        let mut frame = Frame::new(screen(), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        slides.begin(screen());
        slides.draw(Shown::Command, &mut canvas, |canvas| {
            let all = Rect::new(0, 0, screen());
            canvas.lifted(all).child(&mut Window, all);
        });
        slides.end();
        let first = rows_of(&frame);
        (frame, first)
    }

    fn ghosts(slides: &Slides) -> (Frame, Option<Range<u16>>) {
        let mut frame = Frame::new(screen(), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        slides.draw_ghosts(0, usize::MAX, &mut canvas);
        let first = rows_of(&frame);
        (frame, first)
    }

    #[test]
    fn a_window_that_has_not_unfolded_yet_shows_nothing() {
        let mut slides = slides(100, 100);

        let (frame, first) = draw(&mut slides);

        assert_eq!(first, None, "none of it shows");
        assert_eq!(frame.cursor(), None, "and the cursor is not in the text");
    }

    #[test]
    fn a_window_unfolds_from_its_middle_row_to_where_it_is_drawn_and_stays() {
        let mut slides = slides(100, 100);
        draw(&mut slides);

        slides.tick(ms(30));
        let (_, begun) = draw(&mut slides);
        slides.tick(ms(100));
        let (frame, open) = draw(&mut slides);

        let begun = begun.expect("some of it shows");
        assert!(
            begun.len() < 3 && begun.contains(&3),
            "the middle row first: {begun:?}"
        );
        assert_eq!(open, Some(2..5), "all of it, where it is drawn");
        assert_eq!(frame.cursor(), Some(CellPosition::new(1, 3)));
        assert_eq!(slides.next_wake(), None, "nothing is left to wait for");
    }

    #[test]
    fn a_window_asks_to_be_drawn_while_it_moves_and_not_after() {
        let mut slides = slides(100, 100);
        draw(&mut slides);
        assert!(!slides.is_dirty(), "a draw leaves nothing dirty");

        slides.tick(ms(50));
        assert!(slides.is_dirty());

        draw(&mut slides);
        slides.tick(ms(200));
        draw(&mut slides);
        slides.tick(ms(300));
        assert!(!slides.is_dirty(), "it is where it was");
    }

    #[test]
    fn a_time_of_none_draws_the_window_at_once() {
        let mut slides = slides(0, 0);

        let (frame, first) = draw(&mut slides);

        assert_eq!(first, Some(2..5));
        assert_eq!(frame.cursor(), Some(CellPosition::new(1, 3)));
        assert_eq!(slides.next_wake(), None);
    }

    #[test]
    fn a_window_that_closes_folds_into_its_middle_from_where_it_was_and_then_is_gone() {
        let mut slides = slides(0, 90);
        draw(&mut slides);

        slides.closed(Shown::Command, 0);
        let (frame, at_once) = ghosts(&slides);
        assert_eq!(at_once, Some(2..5), "it starts where it was");
        assert_eq!(frame.cursor(), None, "nothing is at its keys");

        slides.tick(ms(80));
        let (_, folding) = ghosts(&slides);
        assert!(
            folding
                .clone()
                .is_some_and(|rows| rows.len() < 3 && rows.contains(&3)),
            "going into its middle: {folding:?}"
        );

        slides.tick(ms(90));
        let (_, gone) = ghosts(&slides);
        assert_eq!(gone, None);
        assert_eq!(slides.next_wake(), None);
        assert!(slides.is_dirty(), "the screen is told it is gone");
    }

    #[test]
    fn a_window_that_closes_in_no_time_leaves_nothing() {
        let mut slides = slides(0, 0);
        draw(&mut slides);

        slides.closed(Shown::Command, 0);

        assert_eq!(ghosts(&slides).1, None);
        assert_eq!(slides.next_wake(), None);
    }

    #[test]
    fn a_window_that_was_never_drawn_leaves_nothing() {
        let mut slides = slides(0, 90);

        slides.closed(Shown::Command, 0);

        assert_eq!(ghosts(&slides).1, None);
    }

    #[test]
    fn a_window_that_closes_while_it_unfolds_folds_from_where_it_is() {
        let mut slides = slides(100, 100);
        draw(&mut slides);
        slides.tick(ms(30));
        let (_, on_its_way) = draw(&mut slides);

        slides.closed(Shown::Command, 0);

        assert_eq!(ghosts(&slides).1, on_its_way, "it doesn't jump");
    }

    #[test]
    fn a_new_screen_size_drops_the_windows_on_their_way_out() {
        let mut slides = slides(0, 90);
        draw(&mut slides);
        slides.closed(Shown::Command, 0);

        slides.begin(Area::new(12, 8));

        assert_eq!(ghosts(&slides).1, None);
    }

    #[test]
    fn the_ones_that_went_lowest_are_drawn_first() {
        let mut slides = slides(0, 90);
        draw(&mut slides);
        slides.closed(Shown::Command, 1);
        draw(&mut slides);
        slides.closed(Shown::Command, 0);
        let mut frame = Frame::new(screen(), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);

        let next = slides.draw_ghosts(0, 0, &mut canvas);

        assert_eq!(next, 1, "only the one over nothing");
        assert_eq!(slides.draw_ghosts(next, 1, &mut canvas), 2);
    }
}
