use std::mem;

use unicode_width::UnicodeWidthStr;

use crate::{
    diagnostics::Severity,
    frame::{Area, CellPosition, Content, Rect, Style},
    layout::{self, Canvas, text},
    number,
};

/// The columns of the box that aren't text: the border and a blank on each side.
const PADDING: u16 = 4;

/// A list of messages that keeps the memory of the ones it held.
#[derive(Debug, Default)]
struct Messages {
    /// The first `len` are the list, the rest are only memory.
    said: Vec<(Severity, String)>,
    len: usize,
}

impl Messages {
    fn get(&self) -> &[(Severity, String)] {
        &self.said[..self.len]
    }
}

/// A box next to the cursor with what is wrong where it is. It takes no keys. The editor owns
/// it, says what is in it and where the cursor is.
///
/// It is filled with `clear`, `add` for each message and `finish`, which is when what it shows
/// changes.
#[derive(Debug, Default)]
pub(super) struct Hover {
    /// What the box says, the worst first. None while there is no box.
    shown: Messages,
    /// What it is being filled with.
    next: Messages,
    is_dirty: bool,
}

impl Hover {
    /// Starts filling the box again.
    pub(super) fn clear(&mut self) {
        self.next.len = 0;
    }

    /// Adds a message after the others, and returns the empty text to write it to.
    pub(super) fn add(&mut self, severity: Severity) -> &mut String {
        let next = &mut self.next;
        if next.len == next.said.len() {
            next.said.push((severity, String::new()));
        }
        let (kept, text) = &mut next.said[next.len];
        next.len += 1;
        *kept = severity;
        text.clear();
        text
    }

    /// Makes the box say what was added, and none of it takes the box away.
    pub(super) fn finish(&mut self) {
        if self.shown.get() != self.next.get() {
            mem::swap(&mut self.shown, &mut self.next);
            self.is_dirty = true;
        }
    }

    pub(super) fn is_shown(&self) -> bool {
        self.shown.len > 0
    }

    pub(super) fn is_dirty(&self) -> bool {
        self.is_dirty
    }

    /// Draws the box under the cursor at `cursor`, or above it when there is more room there,
    /// inside `bounds` and no bigger than `most`. What doesn't fit is cut off.
    pub(super) fn render(
        &mut self,
        cursor: CellPosition,
        bounds: Rect,
        most: Area,
        canvas: &mut Canvas<'_>,
    ) {
        self.is_dirty = false;
        let Some(&(worst, _)) = self.shown.get().first() else {
            return;
        };
        let max_cols = most.cols.min(bounds.area.cols);
        if max_cols <= PADDING {
            return;
        }
        let room = usize::from(max_cols - PADDING);
        let (widest, count) = self
            .shown
            .get()
            .iter()
            .flat_map(|(_, said)| text::lines(said, room))
            .fold((0, 0), |(widest, count): (usize, usize), line| {
                (line.width().max(widest), count + 1)
            });
        let wanted = u16::try_from(count)
            .unwrap_or(u16::MAX)
            .saturating_add(2)
            .min(most.rows);
        // The cursor can be outside, when the bounds have no room at all
        let below = (bounds.row + bounds.area.rows).saturating_sub(cursor.row + 1);
        let above = cursor.row.saturating_sub(bounds.row);
        let (row, rows) = if wanted <= below || below >= above {
            (cursor.row + 1, wanted.min(below))
        } else {
            let rows = wanted.min(above);
            (cursor.row - rows, rows)
        };
        // Two borders and a line
        if rows < 3 {
            return;
        }
        let cols = number::exact::<usize, u16>(widest) + PADDING;
        let right = bounds.col + bounds.area.cols - cols;
        let block = Rect::new(cursor.col.min(right), row, Area::new(cols, rows));
        layout::draw_outline(block, content(worst), canvas);
        let lines = self
            .shown
            .get()
            .iter()
            .flat_map(|(severity, said)| text::lines(said, room).map(|line| (*severity, line)));
        for (at, (severity, line)) in (1..rows - 1).zip(lines) {
            text::write(canvas, block, at, 2, line, Style::from(content(severity)));
        }
    }
}

fn content(severity: Severity) -> Content {
    match severity {
        Severity::Error => Content::HoverError,
        Severity::Warning => Content::HoverWarning,
        Severity::Information => Content::HoverInformation,
        Severity::Hint => Content::HoverHint,
    }
}
