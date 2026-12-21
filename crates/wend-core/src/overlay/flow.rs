use wend_harness::OrchestraFlow;
use wend_ui::Handled;

use super::{
    Overlay, Result,
    widgets::ListPicker,
    window::{Fitted, Shape},
};
use crate::{
    config::{Config, Target},
    frame::{Content, Rect},
    input::{
        action::{Action, FlowAction, OverlayAction, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element},
    output::Output,
    text_box::StyledText,
};

const WIDTH: u8 = 70;
const MAX_HEIGHT: u16 = 8;

/// What the user picked in `FlowOverlay`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FlowChoice {
    SetFlow(OrchestraFlow),
    CircleBack,
    NewSession,
}

const ENTRIES: &[(FlowChoice, &str)] = &[
    (
        FlowChoice::SetFlow(OrchestraFlow::Ideas),
        "Ideas       — brainstorm, grill against the plan, break into tasks",
    ),
    (
        FlowChoice::SetFlow(OrchestraFlow::Ask),
        "Ask         — ask questions about the codebase or project",
    ),
    (
        FlowChoice::CircleBack,
        "Circle Back — synthesize learnings, vision, and feedback for review",
    ),
    (
        FlowChoice::NewSession,
        "New Session — reset the active Orchestra conversation",
    ),
];

/// Floating overlay for picking the active Orchestra flow or resetting the session (`<leader>m`).
///
/// After every public call `list` is read-only and never in insert mode. `check_invariants`
/// checks it.
#[derive(Debug)]
pub(crate) struct FlowOverlay {
    list: ListPicker,
    picked: Option<FlowChoice>,
}

impl FlowOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let list = ListPicker::new(config, Target::Overlay(OverlayKind::Flow), false)?;
        let mut overlay = Self { list, picked: None };
        overlay.open(OrchestraFlow::Ideas);
        Ok(overlay)
    }

    pub(crate) fn open(&mut self, current: OrchestraFlow) {
        self.picked = None;
        let mut styled = StyledText::new();
        for (index, (choice, label)) in ENTRIES.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            let is_active = *choice == FlowChoice::SetFlow(current);
            let name_color = if is_active {
                Content::DiffAdded
            } else {
                Content::Info
            };
            if is_active {
                styled.push_styled("● ", Content::DiffAdded);
            } else {
                styled.push("  ");
            }
            if let Some((name, desc)) = label.split_once(" — ") {
                styled.push_styled(name, name_color);
                styled.push_styled(" — ", Content::Border);
                styled.push_styled(desc, Content::LineNumber);
            } else {
                styled.push(label);
            }
        }
        self.list.set_styled(&styled);
        self.check_invariants();
    }

    pub(crate) fn take_picked(&mut self) -> Option<FlowChoice> {
        self.picked.take()
    }
}

impl Overlay for FlowOverlay {
    fn title(&self) -> &'static str {
        "Orchestra Flow"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter pick · Esc close")
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.list.key_press(key, requests);
        let pick = Action::Overlay(OverlayAction::Flow(FlowAction::Pick));
        if !requests.contains(&pick) {
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| *action != pick);
        self.picked = ENTRIES
            .get(self.list.head_line())
            .map(|(choice, _)| *choice);
        self.check_invariants();
        Ok(Handled::Close)
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.list.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.list.check_invariants();
    }
}

impl Element for FlowOverlay {
    fn is_dirty(&self) -> bool {
        self.list.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.list.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        canvas.child(&mut self.list, rect);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{frame::Area, input::key::KeyCode};

    #[test]
    fn picking_second_entry_selects_ask_flow() {
        let config = Config::default();
        let mut overlay = FlowOverlay::new(&config).expect("default config builds overlay");
        overlay.open(OrchestraFlow::Ideas);
        overlay.list.resize(Rect::new(0, 0, Area::new(80, 8)));

        let mut requests = Vec::new();
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Char('j')), &mut requests)
                .expect("moves down"),
            Handled::Consumed
        );
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Enter), &mut requests)
                .expect("picks Ask"),
            Handled::Close
        );
        assert_eq!(
            overlay.take_picked(),
            Some(FlowChoice::SetFlow(OrchestraFlow::Ask))
        );
    }
}
