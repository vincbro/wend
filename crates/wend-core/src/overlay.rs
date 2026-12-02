use std::path::Path;

use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{
        self,
        action::{Action, OverlayAction, SearchKind},
        key::Key,
    },
    layout::{Canvas, Element, Layout, Pane},
    output::Output,
    text_box::Result,
};

mod command_line;
pub(crate) use command_line::CommandLine;
mod keymap;
mod search;
pub(crate) use search::SearchOverlay;
mod shell;
pub(crate) use shell::ShellOverlay;
mod test_overlay;
pub(crate) use test_overlay::TestOverlay;
mod trust;
pub(crate) use trust::TrustOverlay;

/// Which overlay is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Test,
    Command,
    Search,
    Shell,
    Trust,
}

/// The windows that float over the editor, at most one open at a time, which gets the keys and
/// is drawn after everything else, so what is on top and what gets the keys are the same thing.
///
/// Each overlay is built the first time it opens and kept when it closes, so opening it again
/// allocates nothing and finds what was left in it. What an overlay does when it opens again, and
/// when it has done what it was opened for, is its own to say.
///
/// After every public call the open overlay is one that was built, and every overlay built keeps
/// its own invariants. `check_invariants` checks them.
#[derive(Debug, Default)]
pub(crate) struct Overlays {
    shown: Option<Shown>,
    test: Option<Box<TestOverlay>>,
    command: Option<Box<CommandLine>>,
    search: Option<Box<SearchOverlay>>,
    shell: Option<Box<ShellOverlay>>,
    trust: Option<Box<TrustOverlay>>,
}

impl Overlays {
    /// Whether an overlay is open, which then gets every key.
    pub(crate) fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    /// Closes the open overlay, which keeps what it holds. The window of a command stops it,
    /// which is the output to give the frontend.
    pub(crate) fn close(&mut self) -> Option<Output> {
        let shown = self.shown.take();
        match (shown, &mut self.shell) {
            (Some(Shown::Shell), Some(shell)) => shell.stop(),
            _ => None,
        }
    }

    /// Opens the test overlay.
    pub(crate) fn open_test(&mut self, config: &Config) -> Result<()> {
        if self.test.is_none() {
            self.test = Some(Box::new(TestOverlay::new(config)?));
        }
        self.shown = Some(Shown::Test);
        Ok(())
    }

    /// Opens the command line.
    pub(crate) fn open_command(&mut self, config: &Config) -> Result<()> {
        match &mut self.command {
            Some(command) => command.reopen(),
            None => self.command = Some(Box::new(CommandLine::new(config)?)),
        }
        self.shown = Some(Shown::Command);
        Ok(())
    }

    /// Opens the search for `kind`, which asks the frontend for what the query says.
    pub(crate) fn open_search(&mut self, config: &Config, kind: SearchKind) -> Result<()> {
        match &mut self.search {
            Some(search) => search.reopen(kind),
            None => self.search = Some(Box::new(SearchOverlay::new(config, kind)?)),
        }
        self.shown = Some(Shown::Search);
        Ok(())
    }

    /// Opens the window that shows what `command` prints, and returns the output that asks the
    /// frontend to run it.
    pub(crate) fn open_shell(&mut self, config: &Config, command: &str) -> Result<Output> {
        if self.shell.is_none() {
            self.shell = Some(Box::new(ShellOverlay::new(config)?));
        }
        self.shown = Some(Shown::Shell);
        let shell = self.shell.as_mut().expect("the slot was filled above");
        Ok(shell.start(command))
    }

    /// Opens the list that asks whether `folder` is trusted.
    pub(crate) fn open_trust(&mut self, config: &Config, folder: &Path) -> Result<()> {
        match &mut self.trust {
            Some(trust) => trust.reopen(folder),
            None => self.trust = Some(Box::new(TrustOverlay::new(config, folder)?)),
        }
        self.shown = Some(Shown::Trust);
        Ok(())
    }

    /// Adds what command `id` printed to its window. Returns the output that stops the command,
    /// when it printed more than the window keeps.
    pub(crate) fn shell_print(&mut self, id: u64, text: &str) -> Option<Output> {
        self.shell.as_mut()?.print(id, text)
    }

    /// Says command `id` ended.
    pub(crate) fn shell_exited(&mut self, id: u64, status: Option<i32>) {
        if let Some(shell) = &mut self.shell {
            shell.exited(id, status);
        }
    }

    /// Closes the window of command `id`, which could not be started, if it is open.
    pub(crate) fn shell_failed(&mut self, id: u64) {
        let Some(shell) = &mut self.shell else {
            return;
        };
        if shell.failed(id) && self.shown == Some(Shown::Shell) {
            self.shown = None;
        }
    }

    /// Feeds `key` to the open overlay's keys and runs the actions of the overlay's own group.
    /// The editor's are added to `requests` for it to run, which this clears first. A key the
    /// overlay doesn't bind is dropped, so it never reaches the editor under it.
    ///
    /// Fails when the overlay ran something that doesn't exist, for the editor to say so.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> input::Result<()> {
        match (
            self.shown,
            &mut self.test,
            &mut self.command,
            &mut self.search,
        ) {
            (Some(Shown::Test), Some(overlay), ..) => overlay.key_press(key, requests),
            (Some(Shown::Command), _, Some(overlay), _) => return overlay.key_press(key, requests),
            (Some(Shown::Search), _, _, Some(overlay)) => overlay.key_press(key, requests),
            (Some(Shown::Shell), ..) => {
                if let Some(overlay) = &mut self.shell {
                    overlay.key_press(key, requests);
                }
            }
            (Some(Shown::Trust), ..) => {
                if let Some(overlay) = &mut self.trust {
                    overlay.key_press(key, requests);
                }
            }
            _ => {}
        }
        Ok(())
    }

    /// What an overlay has for the frontend: a search to run, or an answer about trust.
    pub(crate) fn take_output(&mut self) -> Option<Output> {
        let search = self.search.as_mut().and_then(|search| search.take_ask());
        search.or_else(|| self.trust.as_mut()?.take_answer())
    }

    /// Does an action of an overlay's own group. One of another overlay's group is dropped.
    pub(crate) fn act(&mut self, action: OverlayAction) {
        // The others need the key that ran them, so the overlay did them in `key_press`
        if let (Some(Shown::Test), OverlayAction::Test(action)) = (self.shown, action) {
            match action {}
        }
    }

    /// Shows what the frontend found for search `id` in the search, if it is open, and picks
    /// from it when the user already did, which leaves its actions in `requests`.
    pub(crate) fn found(&mut self, id: u64, text: &str, requests: &mut Vec<Action>) {
        if let (Some(Shown::Search), Some(search)) = (self.shown, &mut self.search) {
            search.found(id, text, requests);
        }
    }

    /// The search `id` failed, so nothing it was asked for is waited for.
    pub(crate) fn search_failed(&mut self, id: u64) {
        if let Some(search) = &mut self.search {
            search.failed(id);
        }
    }

    /// Follows `config` from now on, in the overlays that are built and in the ones built later.
    /// A config that fails leaves them as they were.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        // Every key tree is made before any overlay changes, so one that fails changes none
        for target in [
            Target::TextBox,
            Target::Overlay(input::action::OverlayKind::Test),
            Target::Overlay(input::action::OverlayKind::Command),
            Target::Overlay(input::action::OverlayKind::Search),
            Target::Overlay(input::action::OverlayKind::Shell),
            Target::Overlay(input::action::OverlayKind::Trust),
        ] {
            config.keys.trees(target)?;
        }
        if let Some(test) = &mut self.test {
            test.set_config(config)?;
        }
        if let Some(command) = &mut self.command {
            command.set_config(config)?;
        }
        if let Some(search) = &mut self.search {
            search.set_config(config)?;
        }
        if let Some(shell) = &mut self.shell {
            shell.set_config(config)?;
        }
        if let Some(trust) = &mut self.trust {
            trust.set_config(config)?;
        }
        Ok(())
    }

    /// Draws the open overlay, if there is one, over the whole of `bounds`. Every overlay is in a
    /// pane, placed where its layout says, so none draws a border of its own.
    pub(crate) fn render(&mut self, bounds: Rect, canvas: &mut Canvas<'_>) {
        if let (Some(Shown::Trust), Some(overlay)) = (self.shown, &mut self.trust) {
            framed(&mut **overlay, bounds, canvas);
        }
        match (
            self.shown,
            &mut self.test,
            &mut self.command,
            &mut self.search,
            &mut self.shell,
        ) {
            (Some(Shown::Test), Some(overlay), ..) => framed(&mut **overlay, bounds, canvas),
            (Some(Shown::Command), _, Some(overlay), ..) => framed(&mut **overlay, bounds, canvas),
            (Some(Shown::Search), _, _, Some(overlay), _) => framed(&mut **overlay, bounds, canvas),
            (Some(Shown::Shell), _, _, _, Some(overlay)) => framed(&mut **overlay, bounds, canvas),
            _ => {}
        }
    }

    /// Checks the rules of what the overlays hold. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        assert!(
            match self.shown {
                None => true,
                Some(Shown::Test) => self.test.is_some(),
                Some(Shown::Command) => self.command.is_some(),
                Some(Shown::Search) => self.search.is_some(),
                Some(Shown::Shell) => self.shell.is_some(),
                Some(Shown::Trust) => self.trust.is_some(),
            },
            "an overlay is built before it is opened, so the open one is in its slot"
        );
        if let Some(test) = &self.test {
            test.check_invariants();
        }
        if let Some(command) = &self.command {
            command.check_invariants();
        }
        if let Some(search) = &self.search {
            search.check_invariants();
        }
        if let Some(shell) = &self.shell {
            shell.check_invariants();
        }
        if let Some(trust) = &self.trust {
            trust.check_invariants();
        }
    }
}

/// Draws `overlay` in a pane that sits where the overlay's layout says.
fn framed(overlay: &mut impl Element, bounds: Rect, canvas: &mut Canvas<'_>) {
    let mut pane = Pane::new(overlay.layout(), Filling(overlay));
    canvas.child(&mut pane, bounds);
}

/// An overlay inside its pane, which the pane has already placed, so it fills what it is given.
struct Filling<'a, Inner>(&'a mut Inner);

impl<Inner: Element> Element for Filling<'_, Inner> {
    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.0.render(rect, canvas);
    }
}
