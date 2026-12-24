use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::Handled;
use wend_widgets::{
    keys::Keymap,
    outline,
    window::{Shape, Share},
};

use super::{Overlay, Result};
use crate::{
    commands,
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind},
        key::Key,
    },
    output::Output,
    text_box::TextBox,
};

/// How much of the window, in percent, the left pane takes.
const LEFT_SHARE: u16 = 40;

/// What the view in the left window shows.
const LEFT: &str = "the left window\nwith its own line numbers";

/// What the view in the right window shows.
const RIGHT: &str = "the right window\nnext to the left one";

/// Two windows side by side in a float, to try arranging windows in an overlay until the
/// file picker needs it.
///
/// It owns its keys, built from the shared tables with `[keys.test.<mode>]` laid
/// over them. It has no modes, so it reads the normal one.
///
/// Both windows are views, so what holds for a view holds for them. `check_invariants` checks
/// it.
#[derive(Debug)]
pub(crate) struct TestOverlay {
    left: TextBox,
    right: TextBox,
    keymap: Keymap,
}

impl TestOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            left: view(LEFT, config)?,
            right: view(RIGHT, config)?,
            keymap: keymap(config)?,
        })
    }
}

impl Overlay for TestOverlay {
    fn title(&self) -> &'static str {
        "Test Overlay"
    }
    /// Runs what `key` is bound to: the actions of the overlay's own group, and the editor's
    /// added to `requests`, which this clears first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        requests.clear();
        let was_pending = self.keymap.is_pending(Mode::Normal);
        for &command in self.keymap.press(Mode::Normal, key) {
            match commands::action(command) {
                action @ Action::Editor(_) => requests.push(action),
                Action::Overlay(OverlayAction::Test(action)) => match action {},
                // The overlay's table can't bind the groups of the scratch, of a text box or of other overlays
                Action::Overlay(
                    OverlayAction::Command(_)
                    | OverlayAction::Search(_)
                    | OverlayAction::Find(_)
                    | OverlayAction::Diagnostics(_)
                    | OverlayAction::Servers(_)
                    | OverlayAction::Trust(_)
                    | OverlayAction::Actions(_)
                    | OverlayAction::Runners(_)
                    | OverlayAction::Permission(_)
                    | OverlayAction::Tasks(_)
                    | OverlayAction::Inbox(_)
                    | OverlayAction::Flow(_)
                    | OverlayAction::QuickNote(_)
                    | OverlayAction::Explorer(_),
                )
                | Action::Scratch(_)
                | Action::TextBox(_) => {}
            }
        }
        if was_pending || self.keymap.is_pending(Mode::Normal) || !requests.is_empty() {
            Ok(Handled::Consumed)
        } else {
            Ok(Handled::Ignored)
        }
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    /// Follows `config` from now on: the keys of the overlay and of both windows.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.keymap = keymap(config)?;
        self.left.set_config(config)?;
        Ok(self.right.set_config(config)?)
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Share(Share { cols: 80, rows: 60 }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        self.keymap.check_invariants();
        self.left.check_invariants();
        self.right.check_invariants();
    }
}

impl Element for TestOverlay {
    fn is_dirty(&self) -> bool {
        self.left.is_dirty() || self.right.is_dirty()
    }

    /// The left pane takes its part first, so the right one gets what is left.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let (left, right) = rect.split_left(rect.area.cols * LEFT_SHARE / 100);
        for (pane, text_box) in [(left, &mut self.left), (right, &mut self.right)] {
            outline::draw_outline(pane, Tag::Border, canvas);
            canvas.child(text_box, pane.inset(1));
        }
    }
}

/// The keys of the overlay, which has no modes and reads the normal one.
fn keymap(config: &Config) -> Result<Keymap> {
    let trees = config.keys.trees(Target::Overlay(OverlayKind::Test))?;
    Ok(Keymap::new(trees))
}

/// A view that shows `text`, as big as the rect it is drawn in.
fn view(text: &str, config: &Config) -> Result<TextBox> {
    let mut view = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, Target::TextBox)?;
    // The view starts empty, so there is no buffer to keep
    drop(view.open_buffer(Buffer::from(text)));
    Ok(view)
}

#[cfg(test)]
mod tests {
    use wend_term::{frame::Frame, theme::Theme};

    use super::*;

    fn drawn(cols: u16, rows: u16) -> Frame {
        let mut frame = Frame::new(Area::new(cols, rows), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        let all = Rect::new(0, 0, Area::new(cols, rows));
        let mut overlay = TestOverlay::new(&Config::default()).unwrap();
        super::super::render_window(&mut overlay, &mut wend_ui::Layout::new(), all, &mut canvas);
        frame
    }

    fn text(frame: &Frame, row: u16) -> String {
        frame
            .row(row)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn the_windows_sit_side_by_side_on_the_same_rows() {
        let frame = drawn(100, 20);

        let row = (0..20)
            .map(|row| text(&frame, row))
            .find(|row| row.contains("the left window"))
            .expect("the left window is drawn");
        let left = row.find("the left window").unwrap();
        let right = row
            .find("the right window")
            .expect("the right window is on the same row");
        assert!(left < right, "the left window is left of the right one");
    }

    #[test]
    fn the_windows_float_in_the_middle_and_leave_the_edges_alone() {
        let frame = drawn(100, 20);

        assert_eq!(
            text(&frame, 0).trim(),
            "",
            "the first row is above the float"
        );
        assert_eq!(text(&frame, 19).trim(), "", "and the last row is below it");
    }
}
