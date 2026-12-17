use std::{collections::VecDeque, sync::Arc, time::Duration};

use unicode_width::UnicodeWidthStr;
use wend_term::number;
use wend_ui::Handled;

use super::{Overlay, Result};
use crate::{
    config::{Config, Messages},
    frame::{Area, Content, Look, Rect},
    input::{action::Action, key::Key},
    layout::{self, Canvas, Element, Layout, text},
    output::Output,
};

#[cfg(test)]
mod fuzz;
mod slots;
use slots::{Placed, Slots};

/// What a message says, which decides how it is drawn and how long it stays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MessageKind {
    /// Something went wrong.
    Error,
    /// Something went as the user asked.
    Info,
    /// Something is not as it should be, but the editor goes on without it.
    Warning,
}

/// The most messages the popup shows at once.
const SHOWN: usize = 3;

/// The columns of a message that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;

/// The most columns a message takes, with its border and the blank inside it on each side.
const MAX_COLS: usize = 60;

#[derive(Debug, Clone)]
struct Notice {
    /// Tells it apart from every other, and a newer one has a higher number.
    serial: u64,
    kind: MessageKind,
    /// Shared with the box that shows it.
    text: Arc<str>,
    /// The time since the editor started at which it begins to leave the screen.
    expires: Duration,
}

/// The cells a message takes with its outline, in `cols` columns of room.
#[derive(Debug, Clone, Copy)]
struct Size {
    cols: u16,
    rows: u16,
}

fn size(text: &str, cols: u16) -> Size {
    if cols <= PADDING {
        return Size { cols: 0, rows: 0 };
    }
    let (widest, count) = text::lines(text, room(cols)).fold((0, 0), |(widest, count), line| {
        (line.width().max(widest), count + 1)
    });
    Size {
        cols: number::exact::<usize, u16>(widest) + PADDING,
        // Two borders
        rows: u16::try_from(count).unwrap_or(u16::MAX).saturating_add(2),
    }
}

/// The most columns of text a message has in a line, with `cols` columns of room for all of it.
fn room(cols: u16) -> usize {
    usize::from(cols).min(MAX_COLS) - usize::from(PADDING)
}

/// Everything the editor told, and the popup at the top right that shows the newest of it that
/// hasn't expired, the newest on top. It is the layer that stays over all the others, and it
/// takes no keys, so every key it is given goes on to what is under it. What was said is in the
/// history, and the boxes that slide in and out with it are `Slots`.
///
/// It knows the time only from `tick`, and says when it next has to be told with `take_wake`.
///
/// After every public call it holds no more messages than the config says. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct Notifications {
    /// The oldest first.
    history: VecDeque<Notice>,
    slots: Slots,
    /// How many messages there have been, which is the serial of the next.
    told: u64,
    config: Messages,
    /// The time since the editor started, as last told.
    now: Duration,
    /// The time `take_wake` last asked for that hasn't come yet.
    asked: Option<Duration>,
    is_dirty: bool,
}

impl Notifications {
    pub(crate) fn new(config: Messages) -> Self {
        Self {
            history: VecDeque::new(),
            slots: Slots::new(config.motion),
            told: 0,
            config,
            now: Duration::ZERO,
            asked: None,
            is_dirty: false,
        }
    }

    /// Follows `config` from now on. The messages there are keep the time they were given.
    fn set_messages_config(&mut self, config: Messages) {
        self.config = config;
        self.slots.set_motion(config.motion);
        if self.drop_oldest(self.config.history.get()) {
            self.settle();
        }
        self.check_invariants();
    }

    /// Fits the messages to a screen of `cols` columns, which they wrap in.
    pub(crate) fn fit(&mut self, cols: u16) {
        if !self.slots.fit(cols) {
            return;
        }
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Adds a message, which is shown from now until its time is up.
    pub(crate) fn push(&mut self, kind: MessageKind, message: &str) {
        let seconds = match kind {
            MessageKind::Error => self.config.error_seconds,
            MessageKind::Info => self.config.info_seconds,
            MessageKind::Warning => self.config.warning_seconds,
        };
        // Room is made first, so the list never grows past what it holds
        self.drop_oldest(self.config.history.get() - 1);
        self.history.push_back(Notice {
            serial: self.told,
            kind,
            text: message.into(),
            // The seconds are the config's, so they can be any number
            expires: self.now.saturating_add(Duration::from_secs(seconds)),
        });
        self.told += 1;
        self.settle();
        self.check_invariants();
    }

    /// Says it is `now` since the editor started. Time never goes back.
    pub(crate) fn tick(&mut self, now: Duration) {
        let now = now.max(self.now);
        // Each thing at the time it was due, so a tick that comes late ends up where one on time
        // would
        while let Some(at) = self.slots.next_event().filter(|&at| at <= now) {
            self.settle_at(at);
            if at == Duration::MAX {
                break;
            }
        }
        self.now = now;
        self.slots.step(now);
        self.asked = self.asked.filter(|&asked| asked > now);
        self.check_invariants();
    }

    /// The time it next has to be told of with `tick`, when that isn't what it already asked
    /// for. None while nothing on screen is waiting for time.
    pub(crate) fn take_wake(&mut self) -> Option<Duration> {
        let next = self.slots.next_wake();
        if next == self.asked {
            return None;
        }
        self.asked = next;
        next
    }

    /// The newest message that is on screen.
    pub(crate) fn newest(&self) -> Option<(MessageKind, &str)> {
        let notice = self.shown().next()?;
        Some((notice.kind, &notice.text))
    }

    /// Every message kept, the oldest first.
    pub(crate) fn history(&self) -> impl Iterator<Item = (MessageKind, &str)> {
        self.history
            .iter()
            .map(|notice| (notice.kind, &*notice.text))
    }

    /// The messages that have a place on screen, the newest first.
    fn shown(&self) -> impl Iterator<Item = &Notice> {
        self.shown_at(self.now)
    }

    fn shown_at(&self, at: Duration) -> impl Iterator<Item = &Notice> {
        self.history
            .iter()
            .rev()
            .filter(move |notice| notice.expires > at)
            .take(SHOWN)
    }

    /// Has the boxes come, go and move for what is shown now.
    fn settle(&mut self) {
        self.settle_at(self.now);
    }

    fn settle_at(&mut self, at: Duration) {
        let mut wanted = [const { None }; SHOWN];
        for (place, notice) in wanted.iter_mut().zip(self.shown_at(at)) {
            *place = Some(notice.clone());
        }
        self.slots.settle(at, &wanted);
        self.is_dirty = true;
    }

    /// Drops the oldest messages until at most `keep` are left. Returns whether any went.
    fn drop_oldest(&mut self, keep: usize) -> bool {
        let extra = self.history.len().saturating_sub(keep);
        self.history.drain(..extra);
        extra > 0
    }

    /// Checks the rules every public function has to leave it in. Debug builds only.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.history.len() <= self.config.history.get(),
            "push and set_config drop the oldest past what the config keeps"
        );
        self.slots.check_invariants();
    }
}

impl Element for Notifications {
    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn is_dirty(&self) -> bool {
        self.is_dirty || self.slots.is_dirty()
    }

    /// Draws each box where it is, against the right of `rect` or on its way there. The lines
    /// that don't fit are cut off, and a message with no room for a line is left out.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        self.slots.clear_dirty();
        if rect.area.cols <= PADDING {
            return;
        }
        for placed in self.slots.placed() {
            draw(&placed, rect, canvas);
        }
    }
}

impl Overlay for Notifications {
    fn key_press(&mut self, _key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        requests.clear();
        Ok(Handled::Ignored)
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.set_messages_config(config.messages);
        Ok(())
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    fn check_invariants(&self) {
        Self::check_invariants(self);
    }
}

/// Draws `placed` in an outline against the right of `rect`, as far right of there and as far
/// down as it is. What is past the right edge is the canvas's to cut off.
fn draw(placed: &Placed<'_>, rect: Rect, canvas: &mut Canvas<'_>) {
    let below = rect.area.rows.saturating_sub(placed.top);
    // Two borders and a line
    if below < 3 {
        return;
    }
    let notice = placed.notice;
    let content = match notice.kind {
        MessageKind::Error => Content::Error,
        MessageKind::Info => Content::Info,
        MessageKind::Warning => Content::Warning,
    };
    let Size { cols, rows } = size(&notice.text, rect.area.cols);
    let rows = rows.min(below);
    let block = Rect::new(
        rect.col + rect.area.cols - cols + placed.slide,
        rect.row + placed.top,
        Area::new(cols, rows),
    );
    layout::draw_outline(block, content, canvas);
    let lines = text::lines(&notice.text, room(rect.area.cols));
    for (at, line) in (1..rows - 1).zip(lines) {
        text::write(canvas, block, at, 2, line, Look::from(content));
    }
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;
    use crate::{config::Motion, frame::Frame, theme::Theme};

    fn config(history: usize) -> Messages {
        Messages {
            history: NonZeroUsize::new(history).unwrap(),
            info_seconds: 3,
            warning_seconds: 5,
            error_seconds: 8,
            motion: Motion::Together,
        }
    }

    fn seconds(seconds: u64) -> Duration {
        Duration::from_secs(seconds)
    }

    fn rows(notifications: &mut Notifications, cols: u16, rows: u16) -> Vec<String> {
        let area = Area::new(cols, rows);
        let mut frame = Frame::new(area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        notifications.render(Rect::new(0, 0, area), &mut canvas);
        (0..rows)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .filter(|cell| !cell.covered)
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .collect()
            })
            .collect()
    }

    fn ms(ms: u64) -> Duration {
        Duration::from_millis(ms)
    }

    /// Notifications on a screen of 10 columns.
    fn fitted(config: Messages) -> Notifications {
        let mut notifications = Notifications::new(config);
        notifications.fit(10);
        notifications
    }

    #[test]
    fn the_newest_three_are_stacked_at_the_right_with_the_newest_on_top() {
        let mut notifications = fitted(config(10));
        for message in ["one", "two", "three", "four"] {
            notifications.push(MessageKind::Info, message);
        }
        notifications.tick(seconds(1));

        let drawn = rows(&mut notifications, 10, 9);

        assert_eq!(drawn[0], "  ╭──────╮");
        assert_eq!(drawn[1], "  │ four │");
        assert_eq!(drawn[2], "  ╰──────╯");
        assert_eq!(drawn[4], " │ three │");
        assert_eq!(drawn[7], "   │ two │");
    }

    #[test]
    fn each_kind_stays_for_its_time_and_stays_in_the_history() {
        let mut notifications = fitted(config(10));
        notifications.push(MessageKind::Error, "e");
        notifications.push(MessageKind::Info, "i");
        notifications.tick(seconds(1));
        assert_eq!(notifications.take_wake(), Some(seconds(3)));
        assert_eq!(notifications.take_wake(), None, "asked for already");

        notifications.tick(seconds(3));
        notifications.tick(seconds(4));

        assert_eq!(notifications.newest(), Some((MessageKind::Error, "e")));
        assert_eq!(notifications.take_wake(), Some(seconds(8)));
        notifications.tick(seconds(8));
        notifications.tick(seconds(9));
        assert_eq!(notifications.newest(), None);
        assert_eq!(notifications.take_wake(), None, "nothing is waiting");
        assert_eq!(notifications.history().count(), 2);
    }

    #[test]
    fn a_tick_makes_it_dirty_only_when_a_message_moves_or_leaves() {
        let mut notifications = fitted(config(10));
        notifications.push(MessageKind::Info, "i");
        notifications.tick(ms(100));
        assert!(notifications.is_dirty(), "it is sliding in");
        notifications.tick(seconds(1));
        rows(&mut notifications, 10, 2);

        notifications.tick(seconds(2));
        assert!(!notifications.is_dirty());

        notifications.tick(seconds(3));
        assert!(notifications.is_dirty());
    }

    #[test]
    fn a_message_slides_in_from_past_the_right_edge() {
        let mut notifications = fitted(config(10));
        notifications.push(MessageKind::Info, "one");

        assert_eq!(rows(&mut notifications, 10, 3)[1], "          ");
        notifications.tick(ms(100));
        let on_its_way = rows(&mut notifications, 10, 3);
        assert!(on_its_way[1].contains('│'), "{on_its_way:?}");
        assert!(!on_its_way[1].contains("one │"), "{on_its_way:?}");
        notifications.tick(ms(220));
        assert_eq!(rows(&mut notifications, 10, 3)[1], "   │ one │");
    }

    #[test]
    fn in_turn_a_message_waits_for_the_older_to_make_room() {
        let mut notifications = fitted(Messages {
            motion: Motion::InTurn,
            ..config(10)
        });
        notifications.push(MessageKind::Info, "one");
        notifications.tick(seconds(1));
        notifications.push(MessageKind::Info, "two");

        notifications.tick(ms(1180));
        let room_made = rows(&mut notifications, 10, 6);
        assert_eq!(room_made[1], "          ");
        assert_eq!(room_made[4], "   │ one │");
        notifications.tick(seconds(2));
        assert_eq!(rows(&mut notifications, 10, 6)[1], "   │ two │");
    }

    #[test]
    fn a_message_the_history_dropped_still_slides_out() {
        let mut notifications = fitted(config(1));
        notifications.push(MessageKind::Info, "one");
        notifications.tick(seconds(1));

        notifications.push(MessageKind::Info, "two");

        assert_eq!(notifications.history().count(), 1);
        assert_eq!(rows(&mut notifications, 10, 3)[1], "   │ one │");
    }

    #[test]
    fn a_tick_that_comes_late_shows_what_ticks_on_time_do() {
        let mut on_time = fitted(config(10));
        let mut late = fitted(config(10));
        for notifications in [&mut on_time, &mut late] {
            notifications.push(MessageKind::Error, "e");
            notifications.push(MessageKind::Info, "i");
        }

        on_time.tick(seconds(3));
        on_time.tick(ms(3090));
        late.tick(ms(3090));

        assert_eq!(rows(&mut late, 10, 9), rows(&mut on_time, 10, 9));
    }

    #[test]
    fn a_screen_of_another_width_has_every_message_in_place() {
        let mut notifications = fitted(config(10));
        notifications.push(MessageKind::Info, "one");
        notifications.push(MessageKind::Info, "two");

        notifications.fit(12);

        let drawn = rows(&mut notifications, 12, 6);
        assert_eq!(drawn[1], "     │ two │");
        assert_eq!(drawn[4], "     │ one │");
    }

    #[test]
    fn a_screen_that_only_changes_height_leaves_a_message_sliding() {
        let mut notifications = fitted(config(10));
        notifications.push(MessageKind::Info, "one");
        notifications.tick(ms(100));
        let on_its_way = rows(&mut notifications, 10, 3);

        notifications.fit(10);

        assert_eq!(rows(&mut notifications, 10, 3), on_its_way);
    }

    #[test]
    fn the_history_keeps_the_newest_the_config_says() {
        let mut notifications = Notifications::new(config(2));
        for message in ["a", "b", "c"] {
            notifications.push(MessageKind::Info, message);
        }

        let kept: Vec<_> = notifications.history().map(|(_, text)| text).collect();

        assert_eq!(kept, ["b", "c"]);
    }
}
