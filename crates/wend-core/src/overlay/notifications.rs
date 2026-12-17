use std::{collections::VecDeque, time::Duration};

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

#[derive(Debug)]
struct Notice {
    kind: MessageKind,
    text: Box<str>,
    /// The time since the editor started at which it leaves the screen.
    expires: Duration,
}

/// Everything the editor told, and the popup at the top right that shows the newest of it that
/// hasn't expired, the newest on top. It is the layer that stays over all the others, and it
/// takes no keys, so every key it is given goes on to what is under it.
///
/// It knows the time only from `tick`, and says when it next has to be told with `take_wake`.
///
/// After every public call it holds no more messages than the config says. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct Notifications {
    /// The oldest first.
    history: VecDeque<Notice>,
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
            config,
            now: Duration::ZERO,
            asked: None,
            is_dirty: false,
        }
    }

    /// Follows `config` from now on. The messages there are keep the time they were given.
    fn set_messages_config(&mut self, config: Messages) {
        self.config = config;
        self.is_dirty |= self.drop_oldest(self.config.history.get());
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
            kind,
            text: message.into(),
            // The seconds are the config's, so they can be any number
            expires: self.now.saturating_add(Duration::from_secs(seconds)),
        });
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Says it is `now` since the editor started. Time never goes back.
    pub(crate) fn tick(&mut self, now: Duration) {
        let now = now.max(self.now);
        let leaves = self.shown().any(|notice| notice.expires <= now);
        self.is_dirty |= leaves;
        self.now = now;
        self.asked = self.asked.filter(|&asked| asked > now);
        self.check_invariants();
    }

    /// The time it next has to be told of with `tick`, when that isn't what it already asked
    /// for. None while nothing on screen is waiting for time.
    pub(crate) fn take_wake(&mut self) -> Option<Duration> {
        let next = self.shown().map(|notice| notice.expires).min();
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

    /// The messages on screen, the newest first.
    fn shown(&self) -> impl Iterator<Item = &Notice> {
        self.history
            .iter()
            .rev()
            .filter(|notice| notice.expires > self.now)
            .take(SHOWN)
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
    }
}

impl Element for Notifications {
    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Draws the messages down the right of `rect`, each in its outline. The lines that don't
    /// fit are cut off, and a message with no room for a line is left out.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        if rect.area.cols <= PADDING {
            return;
        }
        let mut row = 0;
        for notice in self.shown() {
            // Two borders and a line
            if rect.area.rows.saturating_sub(row) < 3 {
                break;
            }
            row = draw(notice, rect, row, canvas);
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

/// Draws `notice` in an outline against the right of `rect`, from its row `row`, which has
/// room for one line of it at least. Returns the row after it.
fn draw(notice: &Notice, rect: Rect, row: u16, canvas: &mut Canvas<'_>) -> u16 {
    let content = match notice.kind {
        MessageKind::Error => Content::Error,
        MessageKind::Info => Content::Info,
        MessageKind::Warning => Content::Warning,
    };
    let padding = usize::from(PADDING);
    let room = rect.area.width().min(MAX_COLS) - padding;
    let (widest, count) = text::lines(&notice.text, room).fold((0, 0), |(widest, count), line| {
        (line.width().max(widest), count + 1)
    });
    let cols = number::exact::<usize, u16>(widest + padding);
    let rows = u16::try_from(count)
        .unwrap_or(u16::MAX)
        .saturating_add(2)
        .min(rect.area.rows - row);
    let block = Rect::new(
        rect.col + rect.area.cols - cols,
        rect.row + row,
        Area::new(cols, rows),
    );
    layout::draw_outline(block, content, canvas);
    for (at, line) in (1..rows - 1).zip(text::lines(&notice.text, room)) {
        text::write(canvas, block, at, 2, line, Look::from(content));
    }
    row + rows
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroUsize;

    use super::*;
    use crate::{frame::Frame, theme::Theme};

    fn config(history: usize) -> Messages {
        Messages {
            history: NonZeroUsize::new(history).unwrap(),
            info_seconds: 3,
            warning_seconds: 5,
            error_seconds: 8,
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

    #[test]
    fn the_newest_three_are_stacked_at_the_right_with_the_newest_on_top() {
        let mut notifications = Notifications::new(config(10));
        for message in ["one", "two", "three", "four"] {
            notifications.push(MessageKind::Info, message);
        }

        let drawn = rows(&mut notifications, 10, 9);

        assert_eq!(drawn[0], "  ╭──────╮");
        assert_eq!(drawn[1], "  │ four │");
        assert_eq!(drawn[2], "  ╰──────╯");
        assert_eq!(drawn[4], " │ three │");
        assert_eq!(drawn[7], "   │ two │");
    }

    #[test]
    fn each_kind_stays_for_its_time_and_stays_in_the_history() {
        let mut notifications = Notifications::new(config(10));
        notifications.push(MessageKind::Error, "e");
        notifications.push(MessageKind::Info, "i");
        assert_eq!(notifications.take_wake(), Some(seconds(3)));
        assert_eq!(notifications.take_wake(), None, "asked for already");

        notifications.tick(seconds(3));

        assert_eq!(notifications.newest(), Some((MessageKind::Error, "e")));
        assert_eq!(notifications.take_wake(), Some(seconds(8)));
        notifications.tick(seconds(8));
        assert_eq!(notifications.newest(), None);
        assert_eq!(notifications.take_wake(), None, "nothing is waiting");
        assert_eq!(notifications.history().count(), 2);
    }

    #[test]
    fn a_tick_makes_it_dirty_only_when_a_message_leaves() {
        let mut notifications = Notifications::new(config(10));
        notifications.push(MessageKind::Info, "i");
        rows(&mut notifications, 10, 2);

        notifications.tick(seconds(2));
        assert!(!notifications.is_dirty());

        notifications.tick(seconds(3));
        assert!(notifications.is_dirty());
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
