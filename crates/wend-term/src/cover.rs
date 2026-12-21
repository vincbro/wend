//! What covers something that is waited for: a spinner and a word at the middle of it. It says
//! what to write and where, and the consumer blanks the rect and writes it through its own way of
//! drawing, so every surface and overlay looks the same.

use std::time::Duration;

use unicode_width::UnicodeWidthStr;

use crate::frame::Area;

/// The frames of the spinner.
pub const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

/// How long each frame shows.
pub const EACH: Duration = Duration::from_millis(80);

/// The word next to the spinner.
const WORD: &str = "Loading";

/// What to write over a rect, and where in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cover {
    /// The spinner and the word.
    pub text: String,
    /// The column it starts at, counted from the left of the rect. It starts at the left when
    /// there is no room to center it.
    pub col: u16,
    /// The row of the rect it is on, the middle one.
    pub row: u16,
}

/// The cover of a rect of `area`, as it is at `frame`, which is counted from 0 and wraps round the
/// frames there are.
#[must_use]
pub fn cover(area: Area, frame: usize) -> Cover {
    let spinner = FRAMES[frame % FRAMES.len()];
    let text = format!("{spinner} {WORD}");
    let width = UnicodeWidthStr::width(text.as_str());
    let room = usize::from(area.cols).saturating_sub(width) / 2;
    Cover {
        text,
        col: u16::try_from(room).unwrap_or(u16::MAX),
        row: area.rows / 2,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_cover_is_at_the_middle_of_the_rect() {
        let cover = cover(Area::new(21, 5), 0);

        assert_eq!(cover.text, "⠋ Loading");
        assert_eq!((cover.col, cover.row), (6, 2));
    }

    #[test]
    fn it_starts_at_the_left_when_there_is_no_room() {
        assert_eq!(cover(Area::new(4, 1), 0).col, 0);
    }

    #[test]
    fn the_frame_wraps_round_the_frames() {
        assert_eq!(
            cover(Area::new(20, 1), FRAMES.len()),
            cover(Area::new(20, 1), 0)
        );
    }
}
