use std::{fmt::Write, mem, num::NonZeroU16, time::Duration};

use az::SaturatingAs;
use unicode_width::UnicodeWidthStr;
use wend_term::{cover as spinner, units};
use wend_ui::{Animator, Fixed, Id, Layout, Size, Source, Spec};

use super::servers;
use crate::{
    frame::{Content, Look, Rect},
    input::Mode,
    layout::{Canvas, text},
    server::ServerState,
};

/// What the row says of the document shown.
#[derive(Debug, Clone, Copy)]
pub(super) struct Facts<'a> {
    pub(super) mode: Mode,
    pub(super) name: &'a str,
    pub(super) is_unsaved: bool,
    /// The frame of the spinner that takes the place of the dot while the file is written, none
    /// while it isn't, or isn't taking long.
    pub(super) saving: Option<u16>,
    pub(super) language: Option<&'a str>,
    /// Counted from 1, as `column` is.
    pub(super) line: usize,
    pub(super) column: usize,
    pub(super) lines: usize,
    /// The server of the file, by name, and what it is doing.
    pub(super) server: Option<(&'a str, &'a ServerState)>,
    /// What servers find wrong with the file.
    pub(super) errors: usize,
    pub(super) warnings: usize,
    /// Optional compact agent/harness status (e.g. `"⠋ 1 run"` or `"inbox:2"`).
    pub(super) harness: Option<&'a str>,
}

/// The columns the block of the mode takes.
const MODE_COLS: usize = 5;

const MODE: Id = Id::new(1);
/// What is between the mode and the name, which is as wide as puts the name in the middle.
const BEFORE_NAME: Id = Id::new(2);
const NAME: Id = Id::new(3);
const ERRORS: Id = Id::new(4);
const WARNINGS: Id = Id::new(5);
const SERVER_MARK: Id = Id::new(6);
const SERVER_NAME: Id = Id::new(7);
const SERVER_PERCENT: Id = Id::new(8);
const LANGUAGE: Id = Id::new(9);
const POSITION: Id = Id::new(10);
const TOTAL: Id = Id::new(11);

/// The frame of the spinner, which is the mark of a server while it starts or works.
const SPINNER: Id = Id::new(12);
const OWNER: Id = Id::new(13);
const HARNESS: Id = Id::new(14);

/// What stands for the state of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mark {
    /// The server starts or works, so there is something to wait for.
    Spinner,
    Still(&'static str),
}

impl Mark {
    fn of(state: &ServerState) -> Self {
        if servers::is_working(state) {
            Self::Spinner
        } else {
            Self::Still(servers::mark(state))
        }
    }
}

/// The pieces of the right side, in the order a row too narrow drops them. The position is
/// never dropped, and the mode and the name outlast all of these.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Segment {
    Harness,
    Language,
    ServerPercent,
    ServerName,
    Total,
    ServerMark,
    Counts,
    Position,
}

impl Segment {
    /// Each as the least one shown, the one to try first at the front.
    const ALL: [Self; 8] = [
        Self::Harness,
        Self::Language,
        Self::ServerPercent,
        Self::ServerName,
        Self::Total,
        Self::ServerMark,
        Self::Counts,
        Self::Position,
    ];
}

/// A piece of the right side as it is drawn.
#[derive(Debug, Clone, Copy)]
struct Piece<'a> {
    id: Id,
    segment: Segment,
    /// The columns between it and the piece before it.
    gap: usize,
    text: &'a str,
    content: Content,
}

/// The bottom row of the editor: the mode on the left, the name of the file in the middle of
/// the row, and on the right the counts of what is wrong, how far the server has come, the
/// server, the language, the position and the number of lines. A change to what it shows marks
/// it dirty until it is drawn.
///
/// A row too narrow for all of it leaves out whole pieces and never cuts one, in the order of
/// `Segment`, then the name.
///
/// The mark of a server that starts or works is a spinner. It knows the time only from `tick`,
/// and says when it next has to be told with `next_wake`.
///
/// After every public call `position` and `total` say what `line`, `column` and `lines` hold,
/// or are empty before the first facts, a count of zero is not written, and there is a name of a
/// server exactly when there is a mark, and only the mark of a server that starts or works spins.
/// `check_invariants` checks them.
#[derive(Debug)]
pub(super) struct StatusBar {
    mode: Mode,
    name: String,
    is_unsaved: bool,
    saving: Option<u16>,
    /// Empty for plain text.
    language: String,
    line: usize,
    column: usize,
    lines: usize,
    /// The line and the column as they are drawn, written when they change.
    position: String,
    /// The number of lines as it is drawn, written when it changes.
    total: String,
    /// None when the file has no server.
    server_mark: Option<Mark>,
    server_name: String,
    /// How far the server has come as it is drawn, empty when it isn't at work. While it is, it
    /// is as wide as `100%` whatever it says, so nothing moves as the number changes.
    server_percent: String,
    /// Where the next percent is written, to see whether it is news.
    next_percent: String,
    errors: usize,
    warnings: usize,
    /// The count of errors as it is drawn, empty for none, and likewise for warnings.
    error_count: String,
    warning_count: String,
    harness: String,
    /// Holds the frame of the spinner, and spins it while the server starts or works.
    animator: Animator,
    is_dirty: bool,
}

impl StatusBar {
    pub(super) fn new() -> Self {
        let mut animator = Animator::new();
        animator.own(SPINNER, OWNER);
        Self {
            animator,
            mode: Mode::Normal,
            name: String::new(),
            is_unsaved: false,
            saving: None,
            language: String::new(),
            // No document has these, so the first facts are written
            line: 0,
            column: 0,
            lines: 0,
            position: String::new(),
            total: String::new(),
            server_mark: None,
            server_name: String::new(),
            server_percent: String::new(),
            next_percent: String::new(),
            errors: 0,
            warnings: 0,
            error_count: String::new(),
            warning_count: String::new(),
            harness: String::new(),
            is_dirty: true,
        }
    }

    /// Whether what it shows changed since it was last drawn.
    pub(super) fn is_dirty(&self) -> bool {
        self.is_dirty || self.animator.is_dirty(OWNER)
    }

    /// Says it is `now` since the editor started.
    pub(super) fn tick(&mut self, now: Duration) {
        self.animator.step(now, Fixed::ONE);
    }

    /// When it next looks different by itself, none while nothing spins.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.animator.next_wake()
    }

    /// Makes `facts` what the row says.
    pub(super) fn update(&mut self, facts: &Facts<'_>) {
        let language = facts.language.unwrap_or_default();
        if self.mode != facts.mode
            || self.is_unsaved != facts.is_unsaved
            || self.saving != facts.saving
        {
            self.mode = facts.mode;
            self.is_unsaved = facts.is_unsaved;
            self.saving = facts.saving;
            self.is_dirty = true;
        }
        if self.name != facts.name || self.language != language {
            self.name.clear();
            self.name.push_str(facts.name);
            self.language.clear();
            self.language.push_str(language);
            self.is_dirty = true;
        }
        if (self.line, self.column) != (facts.line, facts.column) {
            (self.line, self.column) = (facts.line, facts.column);
            self.position.clear();
            write!(self.position, "{}:{}", self.line, self.column)
                .expect("writing to a string can't fail");
            self.is_dirty = true;
        }
        if self.lines != facts.lines {
            self.lines = facts.lines;
            let unit = if self.lines == 1 { "line" } else { "lines" };
            self.total.clear();
            write!(self.total, "{} {unit}", self.lines).expect("writing to a string can't fail");
            self.is_dirty = true;
        }
        self.update_server(facts.server);
        if self.errors != facts.errors {
            self.errors = facts.errors;
            write_count(&mut self.error_count, 'E', self.errors);
            self.is_dirty = true;
        }
        if self.warnings != facts.warnings {
            self.warnings = facts.warnings;
            write_count(&mut self.warning_count, 'W', self.warnings);
            self.is_dirty = true;
        }
        let harness = facts.harness.unwrap_or_default();
        if self.harness != harness {
            self.harness.clear();
            self.harness.push_str(harness);
            self.is_dirty = true;
        }
        self.check_invariants();
    }

    fn update_server(&mut self, server: Option<(&str, &ServerState)>) {
        // An empty name can't be shown with a mark, since the invariant pairs them
        let server = server.filter(|(name, _)| !name.is_empty());
        let mark = server.map(|(_, state)| Mark::of(state));
        // It is started by the draw, which knows whether there is room for it
        if mark != Some(Mark::Spinner) {
            self.animator.stop(SPINNER);
        }
        let name = server.map_or("", |(name, _)| name);
        self.next_percent.clear();
        if let Some((_, state)) = server {
            write_percent(&mut self.next_percent, state);
        }
        if self.server_mark == mark
            && self.server_name == name
            && self.server_percent == self.next_percent
        {
            return;
        }
        self.server_mark = mark;
        self.server_name.clear();
        self.server_name.push_str(name);
        mem::swap(&mut self.server_percent, &mut self.next_percent);
        self.is_dirty = true;
    }

    /// The mark of the server as it is drawn, empty when the file has no server.
    fn mark(&self) -> &'static str {
        match self.server_mark {
            None => "",
            Some(Mark::Still(mark)) => mark,
            Some(Mark::Spinner) => self.spinner_frame(),
        }
    }

    fn spinner_frame(&self) -> &'static str {
        let frame: usize = self.animator.value(SPINNER).floor().saturating_as();
        spinner::FRAMES.get(frame).copied().unwrap_or_default()
    }

    /// The pieces on the right when `least` is the least one shown, in the order they are drawn.
    fn right_pieces(&self, least: Segment) -> impl Iterator<Item = Piece<'_>> {
        let piece = |id, segment, gap, text, content| Piece {
            id,
            segment,
            gap,
            text,
            content,
        };
        let plain = Content::Status;
        let has_percent = least <= Segment::ServerPercent && !self.server_percent.is_empty();
        let mark_gap = if has_percent { 1 } else { 2 };
        [
            piece(HARNESS, Segment::Harness, 2, &self.harness, Content::Info),
            piece(
                ERRORS,
                Segment::Counts,
                2,
                &*self.error_count,
                Content::StatusError,
            ),
            piece(
                WARNINGS,
                Segment::Counts,
                1,
                &self.warning_count,
                Content::StatusWarning,
            ),
            // Before the mark, since the row is right aligned: what appears here moves neither the
            // mark nor the name
            piece(
                SERVER_PERCENT,
                Segment::ServerPercent,
                2,
                &self.server_percent,
                plain,
            ),
            piece(
                SERVER_MARK,
                Segment::ServerMark,
                mark_gap,
                self.mark(),
                plain,
            ),
            piece(
                SERVER_NAME,
                Segment::ServerName,
                1,
                &self.server_name,
                plain,
            ),
            piece(LANGUAGE, Segment::Language, 2, &self.language, plain),
            piece(POSITION, Segment::Position, 2, &self.position, plain),
            piece(TOTAL, Segment::Total, 2, &self.total, plain),
        ]
        .into_iter()
        .filter(move |piece| piece.segment >= least && !piece.text.is_empty())
    }

    /// The columns the right side takes: its pieces, what is between them and a column on each
    /// end.
    fn right_cols(&self, least: Segment) -> usize {
        let pieces = self.right_pieces(least).enumerate();
        let taken: usize = pieces
            .map(|(at, piece)| piece.text.width() + if at == 0 { 1 } else { piece.gap })
            .sum();
        taken + 1
    }

    /// The first way of showing the right side that leaves `taken` columns of a row of `cols`
    /// free.
    fn right_side(&self, taken: usize, cols: usize) -> Option<Segment> {
        Segment::ALL
            .into_iter()
            .find(|&least| taken + self.right_cols(least) <= cols)
    }

    /// Whether a dot stands after the name: for unsaved changes, and as a spinner while the file
    /// is written.
    fn has_dot(&self) -> bool {
        self.is_unsaved || self.saving.is_some()
    }

    /// The columns of the name, with the dot of unsaved changes after it.
    fn name_cols(&self) -> usize {
        self.name.width() + if self.has_dot() { 2 } else { 0 }
    }

    /// Adds the pieces of the right side to `layout`, each after its gap, and the column after
    /// the last of them.
    fn describe_right(&self, layout: &mut Layout, least: Segment) {
        for (at, piece) in self.right_pieces(least).enumerate() {
            let gap = if at == 0 { 1 } else { piece.gap };
            layout.open(None, fixed(gap));
            layout.close();
            layout.leaf(piece.id, fixed(piece.text.width()));
        }
        layout.open(None, fixed(1));
        layout.close();
    }

    /// Replaces the contents of `layout` with the row solved in `rect`, with what there is no
    /// room for left out of it. Returns the least piece of the right side that is in it, none
    /// when there is no right side.
    fn lay_out(&self, rect: Rect, layout: &mut Layout) -> Option<Segment> {
        let cols = rect.area.width();
        let name_cols = self.name_cols();
        // A column on the left of the name keeps it off the mode, the right side has its own
        let with_name = self.right_side(MODE_COLS + 1 + name_cols, cols);
        let least = with_name.or_else(|| self.right_side(MODE_COLS, cols));

        layout.clear();
        let grow = Spec::row().size(Size::GROW, Size::GROW);
        let area = units::to_units(rect);
        layout.open(
            None,
            Spec::row().size(Size::Fixed(area.width), Size::Fixed(area.height)),
        );
        layout.leaf(MODE, fixed(MODE_COLS));
        if with_name.is_some() {
            // Gives up room when the right side needs it, which moves the name off the middle
            let shrink = Size::Shrink {
                min: Fixed::ONE,
                max: Fixed::MAX,
            };
            layout.leaf(BEFORE_NAME, Spec::row().size(shrink, Size::GROW));
            layout.leaf(NAME, fixed(name_cols));
        }
        layout.open(None, grow);
        layout.close();
        if let Some(least) = least {
            self.describe_right(layout, least);
        }
        layout.close();
        let to_middle = (cols.saturating_sub(name_cols) / 2).saturating_sub(MODE_COLS);
        layout.solve(area, &mut Measure(units::of(to_middle.saturating_as())));
        least
    }

    /// Spins while `is_shown` and the server starts or works, so nothing wakes the editor for a
    /// mark that the row has no room for.
    fn spin_while(&mut self, is_shown: bool) {
        let should_spin = is_shown && self.server_mark == Some(Mark::Spinner);
        if should_spin == self.animator.is_moving() {
            return;
        }
        if !should_spin {
            self.animator.stop(SPINNER);
            return;
        }
        let frames = NonZeroU16::new(spinner::FRAMES.len().saturating_as());
        let frames = frames.unwrap_or(NonZeroU16::MIN);
        let now = self.animator.now();
        self.animator.spin(now, SPINNER, frames, spinner::EACH);
    }

    /// Draws the row into `rect` of `canvas`. `layout` is what it is laid out in, whatever was
    /// there before, so that the memory of one is reused.
    pub(super) fn render(&mut self, rect: Rect, layout: &mut Layout, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        if rect.area.rows == 0 || rect.area.width() < MODE_COLS {
            self.spin_while(false);
        }
        self.animator.clear_dirty();
        if rect.area.rows == 0 {
            return;
        }
        let mut canvas = canvas.clipped(rect);
        // The background reaches the end of the row, past what is said
        for col in 0..rect.area.width() {
            text::write(&mut canvas, rect, 0, col, " ", Look::from(Content::Status));
        }
        if rect.area.width() < MODE_COLS {
            return;
        }
        let least = self.lay_out(rect, layout);
        self.spin_while(least.is_some_and(|least| least <= Segment::ServerMark));
        // Again, since a spin that starts sets the frame of now, which is drawn below
        self.animator.clear_dirty();
        let mut write = |id, text: &str, content| {
            let Some(at) = layout.rect(id).map(units::to_cells) else {
                return;
            };
            text::write(&mut canvas, at, 0, 0, text, Look::from(content));
        };
        let (mode, content) = match self.mode {
            Mode::Normal => (" NOR ", Content::StatusNormal),
            Mode::Select => (" SEL ", Content::StatusSelect),
            Mode::Insert => (" INS ", Content::StatusInsert),
        };
        write(MODE, mode, content);
        if let Some(name) = layout.rect(NAME).map(units::to_cells) {
            let style = Look::from(Content::Status);
            let end = text::write(&mut canvas, name, 0, 0, &self.name, style);
            if let Some(frame) = self.saving {
                let frame = spinner::FRAMES[usize::from(frame) % spinner::FRAMES.len()];
                let after = text::write(&mut canvas, name, 0, end, " ", style);
                text::write(&mut canvas, name, 0, after, frame, style);
            } else if self.is_unsaved {
                text::write(&mut canvas, name, 0, end, " ●", style);
            }
        }
        let Some(least) = least else {
            return;
        };
        for piece in self.right_pieces(least) {
            let Some(at) = layout.rect(piece.id).map(units::to_cells) else {
                continue;
            };
            text::write(&mut canvas, at, 0, 0, piece.text, Look::from(piece.content));
        }
    }
}

/// A box of `cols` columns, as tall as the row.
fn fixed(cols: usize) -> Spec {
    Spec::row().size(Size::units(cols.saturating_as()), Size::GROW)
}

/// How wide the leaves of the row are that aren't a fixed size, which is only what is before the
/// name.
struct Measure(Fixed);

impl Source for Measure {
    fn width(&mut self, id: Id) -> Fixed {
        if id == BEFORE_NAME {
            self.0
        } else {
            Fixed::ZERO
        }
    }

    fn height(&mut self, _id: Id, _width: Fixed) -> Fixed {
        Fixed::ZERO
    }
}

impl StatusBar {
    /// Checks the rules every public function has to leave the row in. Debug builds only.
    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) || self.line == 0 {
            return;
        }
        assert!(
            self.position == format!("{}:{}", self.line, self.column),
            "update writes the position whenever the line or the column changes"
        );
        assert!(
            self.total.split(' ').next() == Some(self.lines.to_string().as_str()),
            "update writes the total whenever the number of lines changes"
        );
        assert!(
            self.error_count.is_empty() == (self.errors == 0)
                && self.warning_count.is_empty() == (self.warnings == 0),
            "a count of zero is not written"
        );
        assert!(
            self.server_mark.is_none() == self.server_name.is_empty(),
            "update writes the mark and the name together"
        );
        assert!(
            !self.animator.is_moving() || self.server_mark == Some(Mark::Spinner),
            "only the mark of a server that starts or works spins"
        );
    }
}

/// Writes how far a server in `state` has come into `out`, which is empty, in the columns of
/// `100%`. A server that works without saying how far gets them blank, and one that doesn't work
/// gets nothing.
fn write_percent(out: &mut String, state: &ServerState) {
    let result = match state {
        ServerState::Starting | ServerState::Busy { percent: None, .. } => write!(out, "    "),
        ServerState::Busy {
            percent: Some(percent),
            ..
        } => write!(out, "{percent:>3}%"),
        ServerState::Ready | ServerState::Failed { .. } | ServerState::Untrusted => Ok(()),
    };
    result.expect("writing to a string can't fail");
}

/// Replaces the contents of `out` with `count` behind `letter`, or with nothing for none.
fn write_count(out: &mut String, letter: char, count: usize) {
    out.clear();
    if count > 0 {
        write!(out, "{letter}{count}").expect("writing to a string can't fail");
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        frame::{Area, Frame},
        theme::Theme,
    };

    fn facts(name: &str) -> Facts<'_> {
        Facts {
            mode: Mode::Normal,
            name,
            is_unsaved: false,
            saving: None,
            language: Some("rust"),
            line: 3,
            column: 7,
            lines: 40,
            server: None,
            errors: 0,
            warnings: 0,
            harness: None,
        }
    }

    #[test]
    fn the_server_and_the_counts_are_on_the_right_and_drop_in_order() {
        let busy = ServerState::Busy {
            task: "indexing".into(),
            percent: Some(40),
        };
        let facts = || Facts {
            server: Some(("ra", &busy)),
            errors: 2,
            warnings: 5,
            ..facts("a.rs")
        };
        let right = |cols| {
            row(&facts(), cols)
                .split_once("a.rs")
                .unwrap()
                .1
                .trim()
                .to_owned()
        };

        assert_eq!(right(80), "E2 W5   40% ⠋ ra  rust  3:7  40 lines");
        assert_eq!(right(43), "E2 W5   40% ⠋ ra  3:7  40 lines", "language");
        assert_eq!(right(40), "E2 W5  ⠋ ra  3:7  40 lines", "the percent");
        assert_eq!(right(35), "E2 W5  ⠋  3:7  40 lines", "the server's name");
        assert_eq!(right(26), "E2 W5  ⠋  3:7", "the total");
        assert_eq!(right(22), "E2 W5  3:7", "the mark");
        assert_eq!(right(16), "3:7", "the counts");
    }

    #[test]
    fn nothing_moves_while_a_server_works_however_far_it_says_it_is() {
        let at = |task: &str, percent| {
            let state = ServerState::Busy {
                task: task.into(),
                percent,
            };
            row(
                &Facts {
                    server: Some(("ra", &state)),
                    ..facts("a.rs")
                },
                80,
            )
        };
        let without = at("fetching", None);

        for (percent, shown) in [(9, "  9%"), (10, " 10%"), (99, " 99%"), (100, "100%")] {
            assert_eq!(
                at("indexing", Some(percent)),
                without.replace("     ⠋", &format!("{shown} ⠋")),
                "only the columns of the percent differ at {percent}"
            );
        }
    }

    #[test]
    fn a_ready_server_is_only_its_mark_and_name_and_zero_counts_are_hidden() {
        let ready = ServerState::Ready;
        let facts = Facts {
            server: Some(("ra", &ready)),
            ..facts("a.rs")
        };

        assert!(row(&facts, 60).contains("  ● ra  rust"));
    }

    fn drawn(status_bar: &mut StatusBar, cols: u16, rows: u16) -> Frame {
        let mut frame = Frame::new(Area::new(cols, rows), None);
        let all = Rect::new(0, 0, Area::new(cols, rows));
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        status_bar.render(all, &mut Layout::new(), &mut canvas);
        frame
    }

    /// The last row of a row of `cols` that says `facts`, as the terminal shows it.
    fn row(facts: &Facts<'_>, cols: u16) -> String {
        let mut status_bar = StatusBar::new();
        status_bar.update(facts);
        shown(&mut status_bar, cols)
    }

    fn shown(status_bar: &mut StatusBar, cols: u16) -> String {
        drawn(status_bar, cols, 1)
            .row(0)
            .iter()
            .filter(|cell| !cell.covered)
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn a_server_that_starts_or_works_spins_and_one_that_is_done_does_not() {
        let states = [
            ServerState::Starting,
            ServerState::Busy {
                task: "indexing".into(),
                percent: None,
            },
        ];
        for state in &states {
            let mut status_bar = StatusBar::new();
            let with = |state| Facts {
                server: Some(("ra", state)),
                ..facts("a.rs")
            };
            status_bar.update(&with(state));
            assert!(shown(&mut status_bar, 80).contains("⠋ ra"));

            status_bar.tick(spinner::EACH);
            assert!(status_bar.is_dirty(), "another frame shows");
            assert!(shown(&mut status_bar, 80).contains("⠙ ra"));
            assert_eq!(status_bar.next_wake(), Some(2 * spinner::EACH));

            status_bar.update(&with(&ServerState::Ready));
            assert!(shown(&mut status_bar, 80).contains("● ra"));
            assert_eq!(status_bar.next_wake(), None);
        }
    }

    #[test]
    fn a_mark_there_is_no_room_for_does_not_spin() {
        let starting = ServerState::Starting;
        let mut status_bar = StatusBar::new();
        status_bar.update(&Facts {
            server: Some(("ra", &starting)),
            ..facts("a.rs")
        });
        drawn(&mut status_bar, 80, 1);
        assert!(status_bar.next_wake().is_some(), "there is room");

        drawn(&mut status_bar, 12, 1);
        assert_eq!(status_bar.next_wake(), None, "the mark was dropped");

        drawn(&mut status_bar, 80, 1);
        assert!(status_bar.next_wake().is_some(), "the room is back");
    }

    #[test]
    fn a_tick_with_nothing_spinning_leaves_the_row_clean() {
        let mut status_bar = StatusBar::new();
        status_bar.update(&facts("a.rs"));
        drawn(&mut status_bar, 20, 1);

        status_bar.tick(Duration::from_secs(5));

        assert!(!status_bar.is_dirty());
        assert_eq!(status_bar.next_wake(), None);
    }

    #[test]
    fn the_mode_is_left_the_name_in_the_middle_and_the_position_right() {
        assert_eq!(
            row(&facts("a.rs"), 50),
            " NOR                   a.rs   rust  3:7  40 lines "
        );
    }

    #[test]
    fn unsaved_changes_put_a_dot_after_the_name() {
        let unsaved = Facts {
            is_unsaved: true,
            ..facts("a.rs")
        };

        assert!(row(&unsaved, 50).contains("a.rs ●"));
    }

    #[test]
    fn a_spinner_takes_the_place_of_the_dot_while_the_file_is_written() {
        let saving = Facts {
            is_unsaved: true,
            saving: Some(1),
            ..facts("a.rs")
        };
        let written = Facts {
            saving: Some(2),
            ..facts("a.rs")
        };

        assert!(row(&saving, 50).contains("a.rs ⠙"));
        assert!(!row(&saving, 50).contains('●'));
        assert!(
            row(&written, 50).contains("a.rs ⠹"),
            "also when it is clean"
        );
    }

    #[test]
    fn a_name_that_would_run_into_a_side_moves_off_center() {
        assert_eq!(
            row(&facts("0123456789.rs"), 40),
            " NOR  0123456789.rs rust  3:7  40 lines "
        );
    }

    #[test]
    fn a_narrow_row_drops_whole_pieces_in_order() {
        assert_eq!(
            row(&facts("a.rs"), 26),
            " NOR   a.rs 3:7  40 lines ",
            "language"
        );
        assert_eq!(row(&facts("a.rs"), 16), " NOR  a.rs  3:7 ", "the total");
        assert_eq!(row(&facts("a.rs"), 15), " NOR  a.rs 3:7 ", "still fits");
        assert_eq!(row(&facts("a.rs"), 14), " NOR      3:7 ", "the name");
        assert_eq!(row(&facts("a.rs"), 9), " NOR     ", "the position");
        assert_eq!(row(&facts("a.rs"), 4), "    ", "nothing is cut in half");
    }

    #[test]
    fn a_wide_name_keeps_the_row_its_width() {
        let wide = row(&facts("漢字.rs"), 50);

        assert!(wide.contains("漢字.rs"), "got {wide}");
        assert_eq!(wide.width(), 50);
    }

    #[test]
    fn the_same_facts_leave_the_row_clean() {
        let mut status_bar = StatusBar::new();
        status_bar.update(&facts("a.rs"));
        drawn(&mut status_bar, 20, 1);

        status_bar.update(&facts("a.rs"));
        assert!(!status_bar.is_dirty());

        status_bar.update(&Facts {
            column: 8,
            ..facts("a.rs")
        });
        assert!(status_bar.is_dirty(), "the cursor moved");
    }

    #[test]
    fn no_room_is_no_text() {
        let mut status_bar = StatusBar::new();
        status_bar.update(&facts("a.rs"));

        assert!(drawn(&mut status_bar, 5, 0).iter().next().is_none());
        assert!(drawn(&mut status_bar, 0, 3).iter().next().is_none());
    }

    #[test]
    fn empty_server_name_does_not_break_invariants() {
        let mut status_bar = StatusBar::new();
        let state = ServerState::Ready;
        status_bar.update(&Facts {
            server: Some(("", &state)),
            ..facts("a.rs")
        });
    }
}
