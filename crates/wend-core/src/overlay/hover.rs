use wend_ui::{Fixed, Handled, Spec};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        action::{Action, OverlayKind},
        key::Key,
    },
    layout::{Canvas, Element},
    output::Output,
    text_box::hover_box::HoverBox,
};

/// A box next to the cursor while it has the keys, to read, search and select from what is said
/// of the text there. Its owner fills it.
///
/// After every public call its box keeps its own invariants, which `check_invariants` checks.
/// Where it is drawn and how big it may get are free of each other and of the box.
#[derive(Debug)]
pub(super) struct HoverOverlay {
    hover: HoverBox,
    /// The biggest the config lets the box be.
    most: Area,
    /// Where the config says how big the box may be.
    most_of: fn(&Config) -> Area,
}

impl HoverOverlay {
    pub(super) fn new(config: &Config) -> Result<Self> {
        Self::sized_by(config, most)
    }

    /// A box that is as big as `most_of` says of the config.
    pub(super) fn sized_by(config: &Config, most_of: fn(&Config) -> Area) -> Result<Self> {
        Ok(Self {
            hover: HoverBox::new(config, Target::Overlay(OverlayKind::Diagnostics))?,
            most: most_of(config),
            most_of,
        })
    }

    /// The box, for the text box that lends it what it says.
    ///
    /// A known hole: what is done to the box through this is not followed by the check here. The
    /// box checks itself, and it is all there is to check.
    pub(super) fn hover_box(&mut self) -> &mut HoverBox {
        &mut self.hover
    }

    /// How the layout floats the box in `bounds`, none when there is no room for it.
    pub(super) fn spec(&mut self, bounds: Area) -> Option<Spec> {
        self.hover.spec(self.most, bounds)
    }

    /// How wide what is in the box is.
    pub(super) fn width(&self) -> Fixed {
        self.hover.width()
    }

    /// How tall what is in the box is when it is `width` wide.
    pub(super) fn height(&mut self, width: Fixed) -> Fixed {
        self.hover.height(width)
    }
}

fn most(config: &Config) -> Area {
    Area::new(config.hover.max_width, config.hover.max_height)
}

/// How big the menu of completions may be.
pub(super) fn menu_most(config: &Config) -> Area {
    Area::new(config.completion.max_width, config.completion.max_height)
}

impl Overlay for HoverOverlay {
    fn title(&self) -> &'static str {
        "Docs"
    }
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
        self.most = (self.most_of)(config);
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

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.hover.render(rect, canvas);
    }
}
