//! Bottom-right floating keymap hints ("which-key") shown while a multi-key prefix such as
//! `<leader>` or `g` is pending.

use az::SaturatingAs;
use unicode_width::UnicodeWidthStr;
use wend_term::{
    canvas::{Canvas, Sketch},
    frame::{Area, CellPosition, Grapheme, Rect},
    theme::{Look, Tag},
};
use wend_widgets::{outline::draw_outline, text};

use crate::{config::notation, input::key::Key};

const MAX_ROWS: usize = 16;
const MAX_COLS: u16 = 56;

/// Renders a compact floating box in the bottom-right of `area` listing every valid next key
/// reachable from the pending `prefix`.
pub(crate) fn render(
    prefix: &[Key],
    entries: &[(Key, &'static str)],
    leader: Key,
    area: Rect,
    canvas: &mut Canvas<'_>,
) {
    if entries.is_empty() || area.area.cols < 16 || area.area.rows < 4 {
        return;
    }

    let visible_count = entries
        .len()
        .min(MAX_ROWS)
        .min(usize::from(area.area.rows.saturating_sub(3)));
    if visible_count == 0 {
        return;
    }

    let mut label_buf = String::with_capacity(16);
    let mut key_width = 1usize;
    let mut max_row_width = 10usize;
    for &(key, description) in &entries[..visible_count] {
        write_hint_key(key, leader, &mut label_buf);
        key_width = key_width.max(label_buf.width()).min(12);
        max_row_width = max_row_width.max(key_width + 2 + description.width());
    }

    let mut title_width = 2usize;
    for (index, &key) in prefix.iter().enumerate() {
        if index > 0 {
            title_width += 1;
        }
        write_hint_key(key, leader, &mut label_buf);
        title_width += label_buf.width();
    }

    let inner_cols = max_row_width.max(title_width + 2);
    let box_cols = (inner_cols + 4)
        .saturating_as::<u16>()
        .min(MAX_COLS)
        .min(area.area.cols.saturating_sub(2));
    if box_cols < 12 {
        return;
    }
    let box_rows = (visible_count + 2)
        .saturating_as::<u16>()
        .min(area.area.rows);

    let col = area
        .col
        .saturating_add(area.area.cols.saturating_sub(box_cols + 1));
    let row = area
        .row
        .saturating_add(area.area.rows.saturating_sub(box_rows + 1));
    let rect = Rect::new(col, row, Area::new(box_cols, box_rows));

    clear_rect(rect, canvas);
    draw_outline(rect, Tag::Border, canvas);

    if rect.area.cols > 4 {
        let title_rect = Rect::new(
            rect.col.saturating_add(2),
            rect.row,
            Area::new(rect.area.cols.saturating_sub(4), 1),
        );
        let look = Look::from(Tag::Info);
        let mut cursor = text::write(canvas, title_rect, 0, 0, " ", look);
        for (index, &key) in prefix.iter().enumerate() {
            if index > 0 {
                cursor = text::write(canvas, title_rect, 0, cursor, " ", look);
            }
            write_hint_key(key, leader, &mut label_buf);
            cursor = text::write(canvas, title_rect, 0, cursor, &label_buf, look);
        }
        let _ = text::write(canvas, title_rect, 0, cursor, " ", look);
    }

    let inner = Rect::new(
        rect.col.saturating_add(2),
        rect.row.saturating_add(1),
        Area::new(
            rect.area.cols.saturating_sub(4),
            rect.area.rows.saturating_sub(2),
        ),
    );
    let key_look = Look::from(Tag::Info);
    let description_look = Look::from(Tag::Plain);
    for (line, &(key, description)) in entries[..visible_count].iter().enumerate() {
        let row_index: u16 = line.saturating_as();
        write_hint_key(key, leader, &mut label_buf);
        let _ = text::write(canvas, inner, row_index, 0, &label_buf, key_look);
        let _ = text::write(
            canvas,
            inner,
            row_index,
            key_width + 2,
            description,
            description_look,
        );
    }
}

fn write_hint_key(key: Key, leader: Key, out: &mut String) {
    out.clear();
    if key == leader {
        out.push_str("<leader>");
    } else {
        out.push_str(&notation::format_key(key));
    }
}

fn clear_rect(rect: Rect, canvas: &mut Canvas<'_>) {
    let blank = Sketch {
        grapheme: Grapheme::from_char(' '),
        look: Look::from(Tag::Plain),
        ..Sketch::default()
    };
    for row in rect.row..rect.row.saturating_add(rect.area.rows) {
        for col in rect.col..rect.col.saturating_add(rect.area.cols) {
            canvas.write(CellPosition::new(col, row), blank);
        }
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{frame::Frame, theme::Theme};

    use super::*;
    use crate::input::key::KeyCode;

    #[test]
    fn renders_pending_leader_hints_in_bottom_right() {
        let mut frame = Frame::new(Area::new(80, 24), None);
        let area = Rect::new(0, 0, Area::new(80, 23));
        let leader = Key::new(KeyCode::Char(' '));
        let entries = [
            (Key::new(KeyCode::Char('f')), "search for a file"),
            (Key::new(KeyCode::Char('t')), "list tasks"),
        ];
        {
            let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
            render(&[leader], &entries, leader, area, &mut canvas);
        }
        let screen: String = (0..24)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(screen.contains("<leader>"));
        assert!(screen.contains("search for a file"));
        assert!(screen.contains("list tasks"));
    }
}
