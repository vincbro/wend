//! Where the parts of the search are on the screen, and how they get there.

use std::time::Duration;

use az::SaturatingAs;
use wend_ui::{Align, Animator, Easing, Fixed, Id, Insets, Layout, Size, Source, Spec, snap};

use crate::{
    frame::{Area, Rect},
    layout::Element,
    text_box::{TextBox, search_box::SearchBox},
};

const WINDOW: Id = Id::new(1);
const QUERY: Id = Id::new(2);
const DIVIDER: Id = Id::new(3);
const RESULTS: Id = Id::new(4);

/// The rows under the query, which are the line and the results. It is what moves.
const BODY: Id = Id::new(10);
const OWNER: Id = Id::new(11);
const RESIZE: Duration = Duration::from_millis(140);

/// How far left of the middle the search is, and how far right of its place the preview is, in
/// columns. They are what moves as a preview comes and goes.
const SHIFT: Id = Id::new(12);
const SLIDE: Id = Id::new(13);
const BESIDE: Duration = Duration::from_millis(200);

/// The percent of the screen the search is wide, on one with and without room for a preview.
const WIDTH: u32 = 60;
const WIDTH_WITH_ROOM: u32 = 40;
/// The percent of the screen the search and the preview are wide together.
const WIDTH_OF_BOTH: u32 = 92;
/// The narrowest screen with room for a preview beside the search.
const PREVIEW_FROM: u16 = 120;
const BORDER: u16 = 1;

/// The percent of the screen the search is tall at most, and the preview is tall.
const HEIGHT: u32 = 80;

/// The rows a short screen gives the search before the percent does, as far as it has them.
const SHORTEST: u16 = 12;

/// The tallest the search gets on a screen of `rows`, its border included.
fn tallest(rows: u16) -> u16 {
    let share: u16 = (u32::from(rows) * HEIGHT / 100).saturating_as();
    share.max(SHORTEST).min(rows)
}

/// The rects of the parts of the search. A part there is no room for has no rows.
#[derive(Debug, Clone, Copy)]
pub(super) struct Parts {
    /// All of it, the border included.
    pub(super) window: Rect,
    pub(super) query: Rect,
    /// The line between the query and the results, none while nothing is under the query.
    pub(super) divider: Option<Rect>,
    /// What there is to see under the line as far as the motion has come, none while that is
    /// nothing.
    pub(super) shown: Option<Rect>,
    /// Where the results are once nothing moves. They are laid out here from the start, so a key
    /// acts on them as they will be and not on as much as has been revealed.
    pub(super) results: Rect,
    /// The preview with its border, part of which may be off the screen while it slides. None
    /// while all of it is.
    pub(super) preview: Option<Rect>,
}

/// The columns things are at on a screen, once nothing moves.
#[derive(Debug, Clone, Copy)]
struct Columns {
    /// How wide the search is, which a preview doesn't change: it only moves over.
    width: u16,
    /// Where the preview is and how wide, none on a screen with no room for one.
    preview: Option<(u16, u16)>,
    /// How far left of the middle the search is while there is a preview.
    shift: u16,
}

impl Columns {
    fn of(screen: u16) -> Self {
        let percent = |percent: u32| (u32::from(screen) * percent / 100).saturating_as::<u16>();
        if screen < PREVIEW_FROM {
            return Self {
                width: percent(WIDTH),
                preview: None,
                shift: 0,
            };
        }
        let width = percent(WIDTH_WITH_ROOM);
        let both = percent(WIDTH_OF_BOTH);
        let left = (screen - both) / 2;
        let beside = left + width + 1;
        Self {
            width,
            preview: Some((beside, left + both - beside)),
            shift: (screen - width) / 2 - left,
        }
    }
}

/// Lays out the search, and animates how tall it is as results come and go, and where it and the
/// preview are as the preview does.
///
/// It opens at its size, and so does a screen that changed size have it at its new one. Only a
/// change of the results while it is up is a motion.
#[derive(Debug)]
pub(super) struct Window {
    layout: Layout,
    animator: Animator,
    /// The time since the editor started, as last told.
    now: Duration,
    /// The screen it was last laid out on, none until the first time after it opened.
    screen: Option<Area>,
    /// The rows it is at or on its way to under the query.
    target: u16,
    /// Whether it is beside a preview, or on its way there.
    is_beside: bool,
}

impl Window {
    pub(super) fn new() -> Self {
        let mut animator = Animator::new();
        for id in [BODY, SHIFT, SLIDE] {
            animator.own(id, OWNER);
        }
        Self {
            layout: Layout::new(),
            animator,
            now: Duration::ZERO,
            screen: None,
            target: 0,
            is_beside: false,
        }
    }

    /// Whether there is a preview beside the search, or one on its way there.
    pub(super) fn is_beside(&self) -> bool {
        self.is_beside
    }

    /// Has the next layout put everything at its size at once.
    pub(super) fn open(&mut self) {
        self.screen = None;
    }

    /// Says it is `now` since the editor started.
    pub(super) fn tick(&mut self, now: Duration) {
        self.now = now.max(self.now);
        self.animator.step(self.now, Fixed::ONE);
    }

    /// When it next looks different, none while nothing moves.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.animator.next_wake()
    }

    /// Whether it has moved since it was last laid out.
    pub(super) fn is_dirty(&self) -> bool {
        self.animator.is_dirty(OWNER)
    }

    /// Where the parts are in `bounds` now. `results` are what there is to show, and a change in
    /// how many rows they take starts a motion towards it.
    pub(super) fn place(
        &mut self,
        bounds: Rect,
        query: &mut SearchBox,
        results: &mut TextBox,
        has_preview: bool,
    ) -> Parts {
        let columns = Columns::of(bounds.area.cols);
        // Once for how wide the query and so the results are, which decides how they wrap
        let parts = self.solve(bounds, query);
        let border = 2 * BORDER;
        let room = tallest(bounds.area.rows).saturating_sub(border + parts.query.area.rows);
        let target = if results.buffer().rope().byte_len() == 0 {
            0
        } else {
            let rows = results.rows(parts.query.area.cols, room.saturating_sub(1));
            // Rows there is no room for aren't moved to, or it would sit still for part of the
            // motion
            (1 + rows).min(room)
        };
        let is_beside = has_preview && target > 0 && columns.preview.is_some();
        let body = units(target);
        let (shift, slide) = match columns.preview {
            Some((beside, _)) if !is_beside => (0, bounds.area.cols - beside),
            _ => (columns.shift, 0),
        };
        if self.screen == Some(bounds.area) {
            if self.target != target {
                self.animator
                    .animate(self.now, BODY, body, RESIZE, Easing::EaseOut);
            }
            if self.is_beside != is_beside {
                let now = self.now;
                self.animator
                    .animate(now, SHIFT, units(shift), BESIDE, Easing::EaseOut);
                self.animator
                    .animate(now, SLIDE, units(slide), BESIDE, Easing::EaseOut);
            }
        } else {
            self.screen = Some(bounds.area);
            self.animator.set(BODY, body);
            self.animator.set(SHIFT, units(shift));
            self.animator.set(SLIDE, units(slide));
        }
        self.target = target;
        self.is_beside = is_beside;
        self.animator.clear_dirty();
        let mut parts = self.solve(bounds, query);
        parts.results = Rect::new(
            parts.query.col,
            parts.query.row + parts.query.area.rows + 1,
            Area::new(parts.query.area.cols, target.saturating_sub(1)),
        );
        parts.preview = columns.preview.and_then(|(beside, width)| {
            let slide = self.animator.value(SLIDE).round().saturating_as::<u16>();
            let col = bounds.col + beside + slide;
            let area = Area::new(width, tallest(bounds.area.rows));
            (col < bounds.col + bounds.area.cols).then(|| Rect::new(col, parts.window.row, area))
        });
        parts
    }

    fn solve(&mut self, bounds: Rect, query: &mut SearchBox) -> Parts {
        let body = self.animator.value(BODY);
        // Room on the right of what is centered moves it left by half of it
        let shift = self.animator.value(SHIFT).round().saturating_as::<u16>();
        let off_middle = Insets {
            right: units(2 * shift),
            ..Insets::all(Fixed::ZERO)
        };
        let width = Size::units(i32::from(Columns::of(bounds.area.cols).width));
        let layout = &mut self.layout;
        layout.clear();
        let screen = Spec::column().size(Size::GROW, Size::GROW);
        let screen = screen.main(Align::Center).cross(Align::Center);
        layout.open(None, screen.padding(off_middle));
        // The room it has at its tallest is what is centered, so its top stays put
        let room = Size::units(i32::from(tallest(bounds.area.rows)));
        layout.open(None, Spec::column().size(width, room));
        let up_to_room = Size::Shrink {
            min: Fixed::ZERO,
            max: Fixed::MAX,
        };
        let window = Spec::column()
            .size(Size::GROW, up_to_room)
            .padding(Insets::all(Fixed::from_units(i32::from(BORDER))));
        layout.open(Some(WINDOW), window);
        let fit = Size::Fit {
            min: Fixed::ZERO,
            max: Fixed::MAX,
        };
        layout.leaf(QUERY, Spec::row().size(Size::GROW, fit));
        if body > Fixed::ZERO {
            let line = Size::Fixed(body.min(Fixed::ONE));
            layout.leaf(DIVIDER, Spec::row().size(Size::GROW, line));
            layout.leaf(RESULTS, Spec::row().size(Size::GROW, up_to_room));
        }
        layout.close();
        layout.close();
        layout.close();
        let mut measure = Measure {
            query,
            most: bounds.area.rows.saturating_sub(2 * BORDER),
            results: (body - Fixed::ONE).max(Fixed::ZERO),
        };
        layout.solve(to_units(bounds), &mut measure);
        let cells = |id| layout.rect(id).map(to_cells);
        let none = Rect::new(bounds.col, bounds.row, Area::new(0, 0));
        Parts {
            window: cells(WINDOW).unwrap_or(none),
            query: cells(QUERY).unwrap_or(none),
            divider: cells(DIVIDER),
            shown: cells(RESULTS),
            results: none,
            preview: None,
        }
    }
}

/// How tall the leaves of the search are: the query as its text, and the results as far as the
/// motion has come.
struct Measure<'a> {
    query: &'a mut SearchBox,
    /// The most rows the query may take.
    most: u16,
    results: Fixed,
}

impl Source for Measure<'_> {
    fn width(&mut self, _id: Id) -> Fixed {
        Fixed::ZERO
    }

    fn height(&mut self, id: Id, width: Fixed) -> Fixed {
        match id {
            QUERY => {
                let cols = width.floor().saturating_as::<u16>();
                Fixed::from_units(i32::from(self.query.rows(cols, self.most)))
            }
            RESULTS => self.results,
            _ => Fixed::ZERO,
        }
    }
}

fn units(cells: u16) -> Fixed {
    Fixed::from_units(i32::from(cells))
}

fn to_units(cells: Rect) -> wend_ui::Rect {
    wend_ui::Rect::new(
        units(cells.col),
        units(cells.row),
        units(cells.area.cols),
        units(cells.area.rows),
    )
}

fn to_cells(rect: wend_ui::Rect) -> Rect {
    let snapped = snap(rect, Fixed::ONE);
    Rect::new(
        snapped.left.saturating_as(),
        snapped.top.saturating_as(),
        Area::new(
            snapped.width.saturating_as(),
            snapped.height.saturating_as(),
        ),
    )
}
