use wend_syntax::{Highlighter, LanguageTag};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::text::Paint;
use wend_ui::{Fixed, Handled, Spec};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    highlighted::Highlighted,
    input::{
        action::{Action, OverlayKind},
        key::Key,
    },
    output::Output,
    scratch::Scratch,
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
    /// The highlighter of the text in the box, which only the box of docs has a language for. It
    /// is made again with every text the box is given, see `set`.
    highlighter: Highlighter,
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
            highlighter: Highlighter::new(),
            most: most_of(config),
            most_of,
        })
    }

    /// Makes the box say `text` in `language`, with its stretches drawn as `paints` say, inside an
    /// outline drawn as `outline`, see `HoverBox::set`. The text and the highlighter that goes
    /// with it are set together: the highlighter of the text before is of no use for this one.
    pub(super) fn set(
        &mut self,
        text: &str,
        paints: &[Paint],
        outline: Tag,
        language: Option<LanguageTag>,
    ) {
        self.hover.set(text, paints, outline);
        self.highlighter = Highlighter::new();
        self.highlighter.set_language(language);
        self.check_invariants();
    }

    /// Lets `scratch` fill the box with what is wrong at its cursor, see `Scratch::lend_hover`.
    pub(super) fn lend(&mut self, scratch: &mut Scratch) -> bool {
        let is_lent = scratch.lend_hover(&mut self.hover);
        // What a scratch says has no language, and the text it replaced had none either
        self.highlighter = Highlighter::new();
        self.check_invariants();
        is_lent
    }

    /// Brings the box up to date with what `scratch` lent it, see `Scratch::refresh_hover`.
    pub(super) fn refresh(&mut self, scratch: &mut Scratch) -> bool {
        let is_lent = scratch.refresh_hover(&mut self.hover);
        self.highlighter = Highlighter::new();
        self.check_invariants();
        is_lent
    }

    /// Gives the box the keys, or takes them back, see `HoverBox::set_focused`.
    pub(super) fn set_focused(&mut self, is_focused: bool) {
        self.hover.set_focused(is_focused);
    }

    /// Picks out `line` of the text, or none, see `Text::set_marked_line`.
    pub(super) fn set_marked_line(&mut self, line: Option<usize>) {
        self.hover.text_box_mut().text_mut().set_marked_line(line);
    }

    /// The language the text of the box is written in, which its owner dresses the box for.
    pub(super) fn language(&self) -> Option<&LanguageTag> {
        self.highlighter.language()
    }

    /// The text box of the box and the highlighter next to it, for what is done to both.
    pub(super) fn highlighted(&mut self) -> Highlighted<'_> {
        Highlighted::new(self.hover.text_box_mut(), &mut self.highlighter)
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
        self.highlighter
            .check_follows(self.hover.text_box().text().buffer());
    }
}

impl Element for HoverOverlay {
    fn is_dirty(&self) -> bool {
        self.hover.is_dirty()
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let highlighter = &mut self.highlighter;
        self.hover
            .render_painted(rect, canvas, |text| highlighter.push(text));
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{
        frame::Frame,
        theme::{Tag, Theme},
    };

    use super::*;

    #[test]
    fn a_text_is_set_with_the_highlighter_that_goes_with_its_language() {
        let mut overlay = HoverOverlay::new(&Config::default()).unwrap();

        overlay.set(
            "fn a() {}",
            &[],
            Tag::Border,
            Some(LanguageTag::new("rust")),
        );
        assert_eq!(overlay.language(), Some(&LanguageTag::new("rust")));
        overlay.check_invariants();

        overlay.set("waiting", &[], Tag::Border, None);
        assert_eq!(
            overlay.language(),
            None,
            "the language of the text before is gone"
        );
        overlay.check_invariants();
    }

    #[test]
    fn drawing_in_no_room_leaves_nothing_dirty() {
        let mut overlay = HoverOverlay::new(&Config::default()).unwrap();
        overlay.set("docs", &[], Tag::Border, None);
        assert!(overlay.is_dirty(), "new text changes what is shown");

        let mut frame = Frame::new(Area::new(0, 0), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        overlay.render(Rect::new(0, 0, Area::new(0, 0)), &mut canvas);

        assert!(
            !overlay.is_dirty(),
            "a drawn box is not dirty, or the editor redraws forever"
        );
    }
}
