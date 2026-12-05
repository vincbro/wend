use std::{ops::Range, path::Path};

use crate::{
    config::{Config, Target},
    frame::Rect,
    input::{
        self,
        action::{Action, OverlayAction, OverlayKind, SearchKind},
        key::Key,
    },
    layout::{Canvas, Element, Layout, Pane},
    output::Output,
    text_box::Result,
};

mod command_line;
pub(crate) use command_line::CommandLine;
mod diagnostics;
pub(crate) use diagnostics::{DiagnosticsOverlay, Entry, Listed};
mod keymap;
mod search;
pub(crate) use search::SearchOverlay;
mod servers;
pub(crate) use servers::ServersOverlay;
mod shell;
pub(crate) use shell::ShellOverlay;
mod test_overlay;
pub(crate) use test_overlay::TestOverlay;
mod trust;
pub(crate) use trust::TrustOverlay;

/// What every window that floats over the editor does. What it is opened with differs, so
/// each has a method of its own for that.
pub(crate) trait Overlay: Element {
    /// Feeds `key` to the overlay and leaves what it asks of the editor in `requests`, which
    /// this clears first. Fails when it ran something that doesn't exist.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> input::Result<()>;

    /// Follows `config` from now on.
    fn set_config(&mut self, config: &Config) -> Result<()>;

    /// What the frontend is to be told when it closes.
    fn close(&mut self) -> Option<Output> {
        None
    }

    /// What it has for the frontend, until the editor takes it.
    fn take_output(&mut self) -> Option<Output> {
        None
    }

    /// Checks the rules of what it holds. Debug builds only.
    fn check_invariants(&self);
}

/// Which overlay is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Test,
    Command,
    Search,
    Diagnostics,
    Servers,
    Shell,
    Trust,
}

/// The windows that float over the editor, at most one open at a time, which gets the keys and
/// is drawn after everything else, so what is on top and what gets the keys are the same thing.
///
/// Every overlay is built with the editor and kept, so opening one finds what was left in it.
/// What an overlay does when it opens again, and when it has done what it was opened for, is its
/// own to say.
///
/// After every public call every overlay keeps its own invariants, which `check_invariants`
/// checks. Opening or closing marks it dirty until the next draw, since a closed overlay is no
/// longer asked whether it changed.
#[derive(Debug)]
pub(crate) struct Overlays {
    shown: Option<Shown>,
    /// Whether an overlay was opened or closed since the last draw.
    is_dirty: bool,
    test: Box<TestOverlay>,
    command: Box<CommandLine>,
    search: Box<SearchOverlay>,
    diagnostics: Box<DiagnosticsOverlay>,
    servers: Box<ServersOverlay>,
    shell: Box<ShellOverlay>,
    trust: Box<TrustOverlay>,
}

impl Overlays {
    /// Builds every overlay, closed. Fails when the keys of `config` can't make their key
    /// trees.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            shown: None,
            is_dirty: false,
            test: Box::new(TestOverlay::new(config)?),
            command: Box::new(CommandLine::new(config)?),
            search: Box::new(SearchOverlay::new(config)?),
            diagnostics: Box::new(DiagnosticsOverlay::new(config)?),
            servers: Box::new(ServersOverlay::new(config)?),
            shell: Box::new(ShellOverlay::new(config)?),
            trust: Box::new(TrustOverlay::new(config)?),
        })
    }

    /// Whether an overlay is open, which then gets every key.
    pub(crate) fn is_open(&self) -> bool {
        self.shown.is_some()
    }

    /// Whether what the overlays show changed since they were drawn. The closed ones show
    /// nothing, so only the open one is asked.
    pub(crate) fn is_dirty(&self) -> bool {
        self.is_dirty || self.active().is_some_and(Element::is_dirty)
    }

    /// Opens `shown`, or closes with none.
    fn show(&mut self, shown: Option<Shown>) {
        self.is_dirty |= self.shown.is_some() || shown.is_some();
        self.shown = shown;
    }

    fn active(&self) -> Option<&dyn Overlay> {
        Some(match self.shown? {
            Shown::Test => &*self.test,
            Shown::Command => &*self.command,
            Shown::Search => &*self.search,
            Shown::Diagnostics => &*self.diagnostics,
            Shown::Servers => &*self.servers,
            Shown::Shell => &*self.shell,
            Shown::Trust => &*self.trust,
        })
    }

    /// The open overlay.
    fn active_mut(&mut self) -> Option<&mut dyn Overlay> {
        Some(match self.shown? {
            Shown::Test => &mut *self.test,
            Shown::Command => &mut *self.command,
            Shown::Search => &mut *self.search,
            Shown::Diagnostics => &mut *self.diagnostics,
            Shown::Servers => &mut *self.servers,
            Shown::Shell => &mut *self.shell,
            Shown::Trust => &mut *self.trust,
        })
    }

    /// Every overlay, open or not.
    fn all_mut(&mut self) -> [&mut dyn Overlay; 7] {
        [
            &mut *self.test,
            &mut *self.command,
            &mut *self.search,
            &mut *self.diagnostics,
            &mut *self.servers,
            &mut *self.shell,
            &mut *self.trust,
        ]
    }

    /// Closes the open overlay, which keeps what it holds. Returns what the frontend is to be
    /// told of it.
    pub(crate) fn close(&mut self) -> Option<Output> {
        let output = self.active_mut().and_then(Overlay::close);
        self.show(None);
        output
    }

    /// Opens the test overlay.
    pub(crate) fn open_test(&mut self) {
        self.show(Some(Shown::Test));
    }

    /// Opens the command line.
    pub(crate) fn open_command(&mut self) {
        self.command.open();
        self.show(Some(Shown::Command));
    }

    /// Opens the search for `kind`, which asks the frontend for what the query says.
    pub(crate) fn open_search(&mut self, kind: SearchKind) {
        self.search.open(kind);
        self.show(Some(Shown::Search));
    }

    /// Opens the window of diagnostics for `listed`, which is empty until the editor fills it.
    pub(crate) fn open_diagnostics(&mut self, listed: Listed) {
        self.diagnostics.open(listed);
        self.show(Some(Shown::Diagnostics));
    }

    /// The window of diagnostics, none while it is closed.
    pub(crate) fn diagnostics_mut(&mut self) -> Option<&mut DiagnosticsOverlay> {
        (self.shown == Some(Shown::Diagnostics)).then_some(&mut *self.diagnostics)
    }

    /// What was picked in the window of diagnostics, which may have closed by now.
    pub(crate) fn take_picked_diagnostic(&mut self) -> Option<Range<usize>> {
        self.diagnostics.take_wanted()
    }

    /// Opens the list of the language servers, which is empty until the editor fills it.
    pub(crate) fn open_servers(&mut self) {
        self.servers.open();
        self.show(Some(Shown::Servers));
    }

    /// The window of the language servers, none while it is closed.
    pub(crate) fn servers_mut(&mut self) -> Option<&mut ServersOverlay> {
        (self.shown == Some(Shown::Servers)).then_some(&mut *self.servers)
    }

    /// Opens the window that shows what `command` prints, and returns the output that asks the
    /// frontend to run it.
    pub(crate) fn open_shell(&mut self, command: &str) -> Output {
        self.show(Some(Shown::Shell));
        self.shell.start(command)
    }

    /// Opens the list that asks whether `folder` is trusted.
    pub(crate) fn open_trust(&mut self, folder: &Path) {
        self.trust.open(folder);
        self.show(Some(Shown::Trust));
    }

    /// Adds what command `id` printed to its window. Returns the output that stops the command,
    /// when it printed more than the window keeps.
    pub(crate) fn shell_print(&mut self, id: u64, text: &str) -> Option<Output> {
        self.shell.print(id, text)
    }

    /// Says command `id` ended.
    pub(crate) fn shell_exited(&mut self, id: u64, status: Option<i32>) {
        self.shell.exited(id, status);
    }

    /// Feeds `key` to the open overlay's keys and runs the actions of the overlay's own group.
    /// The editor's are added to `requests` for it to run, which this clears first. A key the
    /// overlay doesn't bind is dropped, so it never reaches the editor under it.
    ///
    /// Fails when the overlay ran something that doesn't exist, for the editor to say so.
    pub(crate) fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> input::Result<()> {
        match self.active_mut() {
            Some(overlay) => overlay.key_press(key, requests),
            None => Ok(()),
        }
    }

    /// What the open overlay has for the frontend.
    pub(crate) fn take_output(&mut self) -> Option<Output> {
        self.active_mut()?.take_output()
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
        if self.shown == Some(Shown::Search) {
            self.search.found(id, text, requests);
        }
    }

    /// The search `id` failed, so nothing it was asked for is waited for.
    pub(crate) fn search_failed(&mut self, id: u64) {
        self.search.failed(id);
    }

    /// Closes the window of command `id`, which could not be started, if it is open.
    pub(crate) fn shell_failed(&mut self, id: u64) {
        if self.shell.failed(id) && self.shown == Some(Shown::Shell) {
            self.show(None);
        }
    }

    /// Follows `config` from now on. A config that fails leaves the overlays as they were.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        // Every key tree is made before any overlay changes, so one that fails changes none
        for kind in [
            OverlayKind::Test,
            OverlayKind::Command,
            OverlayKind::Search,
            OverlayKind::Diagnostics,
            OverlayKind::Servers,
            OverlayKind::Shell,
            OverlayKind::Trust,
        ] {
            config.keys.trees(Target::Overlay(kind))?;
        }
        for overlay in self.all_mut() {
            overlay.set_config(config)?;
        }
        Ok(())
    }

    /// Draws the open overlay, if there is one, over the whole of `bounds`. Every overlay is in a
    /// pane, placed where its layout says, so none draws a border of its own.
    pub(crate) fn render(&mut self, bounds: Rect, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        if let Some(overlay) = self.active_mut() {
            let mut pane = Pane::new(overlay.layout(), Filling(overlay));
            canvas.child(&mut pane, bounds);
        }
    }

    /// Checks the rules of what the overlays hold. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        let all: [&dyn Overlay; 7] = [
            &*self.test,
            &*self.command,
            &*self.search,
            &*self.diagnostics,
            &*self.servers,
            &*self.shell,
            &*self.trust,
        ];
        for overlay in all {
            overlay.check_invariants();
        }
    }
}

/// An overlay inside its pane, which the pane has already placed, so it fills what it is given.
struct Filling<'a>(&'a mut dyn Overlay);

impl Element for Filling<'_> {
    fn is_dirty(&self) -> bool {
        self.0.is_dirty()
    }

    fn layout(&self) -> Layout {
        Layout::FILL
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.0.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.0.render(rect, canvas);
    }
}
