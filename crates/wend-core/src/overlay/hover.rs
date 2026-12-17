use wend_ui::Handled;

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    frame::{Area, CellPosition, Rect},
    input::{
        action::{Action, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element, Layout},
    output::Output,
    text_box::hover_box::HoverBox,
};

/// The box next to the cursor while it has the keys, to read, search and select from what is
/// wrong there. What it says is lent to it by the text box the cursor is in.
///
/// After every public call its box keeps its own invariants, which `check_invariants` checks.
/// Where it is drawn and how big it may get are free of each other and of the box.
#[derive(Debug)]
pub(super) struct HoverOverlay {
    hover: HoverBox,
    /// Where the cursor is and the rect the box stays inside, none when the cursor has no place.
    anchor: Option<(CellPosition, Rect)>,
    /// The biggest the config lets the box be.
    most: Area,
}

impl HoverOverlay {
    pub(super) fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            hover: HoverBox::new(config, Target::Overlay(OverlayKind::Diagnostics))?,
            anchor: None,
            most: most(config),
        })
    }

    /// The box, for the text box that lends it what it says.
    ///
    /// A known hole: what is done to the box through this is not followed by the check here. The
    /// box checks itself, and it is all there is to check.
    pub(super) fn hover_box(&mut self) -> &mut HoverBox {
        &mut self.hover
    }

    pub(super) fn set_anchor(&mut self, anchor: Option<(CellPosition, Rect)>) {
        self.anchor = anchor;
    }
}

fn most(config: &Config) -> Area {
    Area::new(
        config.diagnostics.hover_max_width,
        config.diagnostics.hover_max_height,
    )
}

impl Overlay for HoverOverlay {
    /// Feeds `key` to the box and leaves the editor's requests in `requests`, which this clears
    /// first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let handled = self.hover.key_press(key, requests);
        // The keys are those of the window of diagnostics, whose pick has nothing to pick here
        requests.retain(|action| !matches!(action, Action::Overlay(_)));
        Ok(handled)
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.hover.set_config(config)?;
        self.most = most(config);
        Ok(())
    }

    fn close(&mut self) -> Option<Output> {
        self.hover.set_focused(false);
        None
    }

    fn check_invariants(&self) {
        self.hover.check_invariants();
    }
}

impl Element for HoverOverlay {
    fn is_dirty(&self) -> bool {
        self.hover.is_dirty()
    }

    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn render(&mut self, _rect: Rect, canvas: &mut Canvas<'_>) {
        if let Some((at, bounds)) = self.anchor {
            self.hover.render(at, bounds, self.most, canvas);
        }
    }
}
