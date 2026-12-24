use std::{
    collections::BTreeMap,
    mem,
    ops::Range,
    path::{Path, PathBuf},
    result,
    time::Duration,
};

use wend_harness::{
    InboxItem, InputRequest, ModelGroup, ModelOverrides, OrchestraFlow, RunId, RunnerUsage,
    TaskRecord,
};
use wend_term::{
    canvas::{Canvas, Element, Sketch},
    frame::{Area, CellPosition, Grapheme, Rect},
    theme::{Look, Tag},
};
use wend_text::{buffer::Buffer, text::Paint};
use wend_ui::{Handled, Layer, Press, Stack};

use crate::{
    FilePath,
    config::Config,
    diagnostics::Severity,
    highlighted::Highlighted,
    input::{
        DirEntry, PreviewFile,
        action::{Action, OverlayAction, SearchKind},
        key::{Key, KeyCode},
    },
    layout,
    output::Output,
    scratch::Scratch,
    server::ServerKey,
    syntax::{Highlighter, LanguageTag},
};

mod actions;
pub(crate) use actions::{ActionsOverlay, extend_diff_paints};
mod command_line;
pub(crate) use command_line::CommandLine;
mod diagnostics;
pub(crate) use diagnostics::{DiagnosticsOverlay, Entry};
mod error;
pub(crate) use error::{Error, Result};
mod explorer;
pub(crate) use explorer::ExplorerOverlay;
mod floats;
mod flow;
pub(crate) use flow::{FlowChoice, FlowOverlay};
mod hover;
use floats::Floating;
use hover::HoverOverlay;
mod inbox;
pub(crate) use inbox::InboxOverlay;
pub(crate) mod key_hints;
mod keymap;
mod notifications;
pub use notifications::MessageKind;
pub(crate) use notifications::Notifications;
mod permission;
pub(crate) use permission::PermissionOverlay;
mod question;
mod quick_note;
pub(crate) use quick_note::QuickNoteOverlay;
mod runners;
pub(crate) use runners::RunnersOverlay;
mod search;
pub(crate) use search::SearchOverlay;
mod server_log;
pub(crate) use server_log::ServerLogOverlay;
mod servers;
pub(crate) use servers::ServersOverlay;
mod slide;
use slide::Slides;
mod shell;
pub(crate) use shell::ShellOverlay;
mod tasks;
pub(crate) use tasks::{ProgressStats, TasksOverlay};
mod test_overlay;
pub(crate) use test_overlay::TestOverlay;
mod trust;
pub(crate) use trust::TrustOverlay;
pub(crate) mod widgets;

mod window;
use window::Shape;

/// What every window that floats over the editor does. What it is opened with differs, so
/// each has a method of its own for that.
pub(crate) trait Overlay: Element {
    /// Short name shown in the overlay's top border chrome.
    fn title(&self) -> &'static str;

    /// Optional compact hint shown in the overlay's bottom border chrome.
    fn footer_hint(&self) -> Option<&'static str> {
        None
    }

    /// Feeds `key` to the overlay and leaves what it asks of the editor in `requests`, which
    /// this clears first. Fails when it ran something that doesn't exist, and is then done, as
    /// with `Handled::Close`.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled>;

    /// Follows `config` from now on.
    fn set_config(&mut self, config: &Config) -> Result<()>;

    /// Ends what is only for as long as it is open, such as a search of its text, since it is
    /// kept and found again the next time it opens. Returns what the frontend is to be told.
    fn close(&mut self) -> Option<Output>;

    /// What it has for the frontend, until the editor takes it.
    fn take_output(&mut self) -> Option<Output> {
        None
    }

    /// How big its window is. None for one that draws itself, as the search, the hover box and
    /// the messages do.
    fn shape(&self) -> Option<Shape> {
        None
    }

    /// Checks the rules of what it holds. Debug builds only.
    fn check_invariants(&self);
}

/// A place in a text as it was at one time. What is said about it holds only for as long as all
/// of it does.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Place {
    pub(crate) path: FilePath,
    pub(crate) version: u64,
    pub(crate) at: usize,
}

/// Which overlay is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shown {
    Test,
    Command,
    Search,
    Diagnostics,
    /// What a language server offers to do, with a preview of each.
    Actions,
    /// The box that reads what is wrong at the cursor.
    Hover,
    /// The box that reads what a language server says of the text at the cursor.
    Docs,
    Servers,
    /// Only ever directly over `Servers`.
    ServerLog,
    Shell,
    Trust,
    Runners,
    Permission,
    Tasks,
    Inbox,
    Flow,
    QuickNote,
    Explorer,
    /// The messages, which are always there and aren't a window.
    Notifications,
}

/// Whether the completion menu is shown, keeping the suggestion buffer across updates so its
/// memory is reused.
#[derive(Debug)]
enum MenuState {
    Hidden(String),
    /// The menu is drawn, with the ghost text of the suggestion (empty when there is none).
    Shown(String),
}

impl MenuState {
    const fn is_shown(&self) -> bool {
        matches!(self, Self::Shown(_))
    }

    fn suggestion(&self) -> Option<&str> {
        match self {
            Self::Shown(text) if !text.is_empty() => Some(text),
            Self::Hidden(_) | Self::Shown(_) => None,
        }
    }
}

/// The layers over the editor's text: the windows that float over it, and the messages, which
/// stay over the windows. A layer that is over another is drawn over it and is given a key before
/// it, so what is on top and what gets the keys are the same thing.
///
/// Every overlay is built with the editor and kept, so opening one finds what was left in it.
/// What an overlay does when it opens again, and when it has done what it was opened for, is its
/// own to say.
///
/// After every public call every overlay keeps its own invariants, the messages are the one layer
/// on top, no overlay is in the stack twice, none in it is closing, a log is directly over the
/// list of the servers and a box that reads about the text at the cursor is the only window,
/// which `check_invariants` checks. Opening or closing marks it dirty until the next draw, since
/// a closed overlay is no longer asked whether it changed.
#[derive(Debug)]
pub(crate) struct Overlays {
    /// The messages and the open windows. Every window is modal and closes on escape.
    open: Stack<Shown>,
    /// Whether an overlay was opened or closed, or the box of docs shown or hidden, since the
    /// last draw.
    is_dirty: bool,
    /// What the box of docs is about while it is drawn next to the cursor without being a layer,
    /// so it takes no keys. None while there is no such box, and always while a window is open.
    peeked: Option<Place>,
    /// The menu of completions, which is next to the cursor and takes no keys, so it is not a
    /// layer. It is drawn while `menu_state` is `Shown`.
    menu: Box<HoverOverlay>,
    menu_state: MenuState,
    /// What each window is laid out in as it is drawn, so that the memory of one is reused.
    layout: wend_ui::Layout,
    /// The windows on their way up or down.
    slides: Slides,
    windows: Windows,
}

/// Every overlay, open or not. They are apart from the stack of the open ones, so a key can go
/// down the stack to them.
#[derive(Debug)]
struct Windows {
    test: Box<TestOverlay>,
    command: Box<CommandLine>,
    search: Box<SearchOverlay>,
    diagnostics: Box<DiagnosticsOverlay>,
    actions: Box<ActionsOverlay>,
    hover: Box<HoverOverlay>,
    docs: Box<HoverOverlay>,
    servers: Box<ServersOverlay>,
    server_log: Box<ServerLogOverlay>,
    shell: Box<ShellOverlay>,
    trust: Box<TrustOverlay>,
    runners: Box<RunnersOverlay>,
    permission: Box<PermissionOverlay>,
    tasks: Box<TasksOverlay>,
    inbox: Box<InboxOverlay>,
    flow: Box<FlowOverlay>,
    quick_note: Box<QuickNoteOverlay>,
    explorer: Box<ExplorerOverlay>,
    notifications: Box<Notifications>,
}

impl Windows {
    fn new(config: &Config) -> Result<Self> {
        Ok(Self {
            test: Box::new(TestOverlay::new(config)?),
            command: Box::new(CommandLine::new(config)?),
            search: Box::new(SearchOverlay::new(config)?),
            diagnostics: Box::new(DiagnosticsOverlay::new(config)?),
            actions: Box::new(ActionsOverlay::new(config)?),
            hover: Box::new(HoverOverlay::new(config)?),
            docs: Box::new(HoverOverlay::new(config)?),
            servers: Box::new(ServersOverlay::new(config)?),
            server_log: Box::new(ServerLogOverlay::new(config)?),
            shell: Box::new(ShellOverlay::new(config)?),
            trust: Box::new(TrustOverlay::new(config)?),
            runners: Box::new(RunnersOverlay::new(config)?),
            permission: Box::new(PermissionOverlay::new(config)?),
            tasks: Box::new(TasksOverlay::new(config)?),
            inbox: Box::new(InboxOverlay::new(config)?),
            flow: Box::new(FlowOverlay::new(config)?),
            quick_note: Box::new(QuickNoteOverlay::new(config)?),
            explorer: Box::new(ExplorerOverlay::new(config)?),
            notifications: Box::new(Notifications::new(config.messages, config.animation)),
        })
    }

    fn get(&self, shown: Shown) -> &dyn Overlay {
        match shown {
            Shown::Test => &*self.test,
            Shown::Command => &*self.command,
            Shown::Search => &*self.search,
            Shown::Diagnostics => &*self.diagnostics,
            Shown::Actions => &*self.actions,
            Shown::Hover => &*self.hover,
            Shown::Docs => &*self.docs,
            Shown::Servers => &*self.servers,
            Shown::ServerLog => &*self.server_log,
            Shown::Shell => &*self.shell,
            Shown::Trust => &*self.trust,
            Shown::Runners => &*self.runners,
            Shown::Permission => &*self.permission,
            Shown::Tasks => &*self.tasks,
            Shown::Inbox => &*self.inbox,
            Shown::Flow => &*self.flow,
            Shown::QuickNote => &*self.quick_note,
            Shown::Explorer => &*self.explorer,
            Shown::Notifications => &*self.notifications,
        }
    }

    fn get_mut(&mut self, shown: Shown) -> &mut dyn Overlay {
        match shown {
            Shown::Test => &mut *self.test,
            Shown::Command => &mut *self.command,
            Shown::Search => &mut *self.search,
            Shown::Diagnostics => &mut *self.diagnostics,
            Shown::Actions => &mut *self.actions,
            Shown::Hover => &mut *self.hover,
            Shown::Docs => &mut *self.docs,
            Shown::Servers => &mut *self.servers,
            Shown::ServerLog => &mut *self.server_log,
            Shown::Shell => &mut *self.shell,
            Shown::Trust => &mut *self.trust,
            Shown::Runners => &mut *self.runners,
            Shown::Permission => &mut *self.permission,
            Shown::Tasks => &mut *self.tasks,
            Shown::Inbox => &mut *self.inbox,
            Shown::Flow => &mut *self.flow,
            Shown::QuickNote => &mut *self.quick_note,
            Shown::Explorer => &mut *self.explorer,
            Shown::Notifications => &mut *self.notifications,
        }
    }

    fn all(&self) -> [&dyn Overlay; 19] {
        [
            &*self.test,
            &*self.command,
            &*self.search,
            &*self.diagnostics,
            &*self.actions,
            &*self.hover,
            &*self.docs,
            &*self.servers,
            &*self.server_log,
            &*self.shell,
            &*self.trust,
            &*self.runners,
            &*self.permission,
            &*self.tasks,
            &*self.inbox,
            &*self.flow,
            &*self.quick_note,
            &*self.explorer,
            &*self.notifications,
        ]
    }

    fn all_mut(&mut self) -> [&mut dyn Overlay; 19] {
        [
            &mut *self.test,
            &mut *self.command,
            &mut *self.search,
            &mut *self.diagnostics,
            &mut *self.actions,
            &mut *self.hover,
            &mut *self.docs,
            &mut *self.servers,
            &mut *self.server_log,
            &mut *self.shell,
            &mut *self.trust,
            &mut *self.runners,
            &mut *self.permission,
            &mut *self.tasks,
            &mut *self.inbox,
            &mut *self.flow,
            &mut *self.quick_note,
            &mut *self.explorer,
            &mut *self.notifications,
        ]
    }
}

impl Overlays {
    /// Builds every overlay, closed. Fails when the keys of `config` can't make their key
    /// trees.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let mut open = Stack::new();
        open.push(Layer::new(Shown::Notifications).on_top());
        Ok(Self {
            open,
            is_dirty: false,
            peeked: None,
            menu: Box::new(HoverOverlay::sized_by(config, hover::menu_most)?),
            menu_state: MenuState::Hidden(String::new()),
            layout: wend_ui::Layout::new(),
            slides: Slides::new(config.animation),
            windows: Windows::new(config)?,
        })
    }

    pub(crate) fn notifications(&self) -> &Notifications {
        &self.windows.notifications
    }

    pub(crate) fn notifications_mut(&mut self) -> &mut Notifications {
        &mut self.windows.notifications
    }

    /// Says it is `now` since the editor started, to what moves or waits for time.
    pub(crate) fn tick(&mut self, now: Duration) {
        self.windows.notifications.tick(now);
        self.windows.search.tick(now);
        self.windows.shell.tick(now);
        self.slides.tick(now);
    }

    /// The time the overlays next have to be told of with `tick`. None while nothing on screen
    /// is waiting for time.
    pub(crate) fn next_wake(&self) -> Option<Duration> {
        let search = self
            .contains(Shown::Search)
            .then(|| self.windows.search.next_wake())
            .flatten();
        let shell = self
            .contains(Shown::Shell)
            .then(|| self.windows.shell.next_wake())
            .flatten();
        [
            self.windows.notifications.next_wake(),
            search,
            shell,
            self.slides.next_wake(),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// Whether a window is open, which then gets every key.
    pub(crate) fn is_open(&self) -> bool {
        self.top().is_some()
    }

    /// Whether what the overlays show changed since they were drawn. The closed ones show
    /// nothing, so only the open ones are asked.
    pub(crate) fn is_dirty(&self) -> bool {
        self.is_dirty
            || self.slides.is_dirty()
            || (self.peeked.is_some() && self.windows.docs.is_dirty())
            || (self.menu_state.is_shown() && self.menu.is_dirty())
            || self
                .open
                .layers()
                .iter()
                .any(|layer| self.windows.get(*layer.content()).is_dirty())
    }

    /// The window over the others, none when no window is open.
    fn top(&self) -> Option<Shown> {
        self.open.top().map(|layer| *layer.content())
    }

    fn contains(&self, shown: Shown) -> bool {
        self.open
            .layers()
            .iter()
            .any(|layer| *layer.content() == shown)
    }

    /// Puts `shown` on top of the stack. An `open_` that replaces what is open closes it first,
    /// before it touches the overlay it opens.
    fn show(&mut self, shown: Shown) {
        self.open
            .push(Layer::new(shown).modal().closing_on_escape());
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Takes away the overlays that began to close, from the top down, and adds what the
    /// frontend is to be told of them to `outputs`. Every way an overlay closes ends here.
    fn finish_closing(&mut self, outputs: &mut Vec<Output>) {
        let Self {
            open,
            is_dirty,
            windows,
            slides,
            ..
        } = self;
        // How many of the windows that stay are under each that closes, which says what it is
        // drawn over as it leaves. The one on top is first to be taken, so it is last here.
        let mut depths = Vec::new();
        let mut staying = 0;
        for layer in open.layers() {
            if layer.is_closing() {
                depths.push(staying);
            } else {
                staying += 1;
            }
        }
        open.finish_closing(|shown| {
            *is_dirty = true;
            slides.closed(shown, depths.pop().unwrap_or(0));
            let window = windows.get_mut(shown);
            // What it had for the frontend is asked for now, since nothing asks it once it is gone
            outputs.extend(window.take_output());
            outputs.extend(window.close());
        });
        self.check_invariants();
    }

    /// Closes the top overlay, which keeps what it holds, and leaves the ones under it open.
    fn close_top(&mut self, outputs: &mut Vec<Output>) {
        self.open.close_top();
        self.finish_closing(outputs);
    }

    /// Closes every overlay, from the top down, and adds what the frontend is to be told of
    /// them to `outputs`.
    pub(crate) fn close_all(&mut self, outputs: &mut Vec<Output>) {
        self.hide_docs();
        self.open.close_all();
        self.finish_closing(outputs);
    }

    /// Opens the test overlay.
    pub(crate) fn open_test(&mut self, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.show(Shown::Test);
    }

    /// Opens the command line.
    pub(crate) fn open_command(&mut self, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.command.open();
        self.show(Shown::Command);
    }

    /// Opens the search for `kind`, which asks the frontend for what the query says.
    pub(crate) fn open_search(&mut self, kind: SearchKind, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.search.open(kind);
        self.show(Shown::Search);
    }

    /// Opens the window of diagnostics, which is empty until the editor fills it.
    pub(crate) fn open_diagnostics(&mut self, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.diagnostics.open();
        self.show(Shown::Diagnostics);
    }

    /// The window of diagnostics, none while it is closed.
    pub(crate) fn diagnostics_mut(&mut self) -> Option<&mut DiagnosticsOverlay> {
        self.contains(Shown::Diagnostics)
            .then_some(&mut *self.windows.diagnostics)
    }

    /// What was picked in the window of diagnostics, which may have closed by now.
    pub(crate) fn take_picked_diagnostic(&mut self) -> Option<Range<usize>> {
        self.windows.diagnostics.take_wanted()
    }

    /// Opens the window of code actions, which is empty until the editor fills it.
    pub(crate) fn open_actions(&mut self, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.actions.open();
        self.show(Shown::Actions);
    }

    /// The window of code actions, none while it is closed.
    pub(crate) fn actions_mut(&mut self) -> Option<&mut ActionsOverlay> {
        self.contains(Shown::Actions)
            .then_some(&mut *self.windows.actions)
    }

    /// What was picked in the window of code actions, which may have closed by now.
    pub(crate) fn take_picked_action(&mut self) -> Option<usize> {
        self.windows.actions.take_wanted()
    }

    /// Opens the box that reads what is wrong at the cursor of `scratch`, if anything is.
    /// Returns whether it opened.
    pub(crate) fn open_hover(&mut self, scratch: &mut Scratch, outputs: &mut Vec<Output>) -> bool {
        self.close_all(outputs);
        let is_lent = self.windows.hover.lend(scratch);
        if is_lent {
            self.show(Shown::Hover);
        }
        is_lent
    }

    /// Shows the box that says `text`, which a language server says of what is at the cursor.
    /// It doesn't take the keys until `focus_docs`.
    pub(crate) fn show_docs(
        &mut self,
        text: &str,
        language: Option<LanguageTag>,
        of: Place,
        outputs: &mut Vec<Output>,
    ) {
        self.close_all(outputs);
        let docs = &mut self.windows.docs;
        docs.set(text, &[], Tag::Border, language);
        docs.set_focused(false);
        self.peeked = Some(of);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Shows the box of docs with `text`, which says they are on their way, as the box that
    /// doesn't take the keys. What is open is left as it is, since it is whatever the user went on
    /// to.
    pub(crate) fn show_wait(&mut self, text: &str, of: Place) {
        if self.is_open() {
            return;
        }
        let docs = &mut self.windows.docs;
        docs.set(text, &[], Tag::Border, None);
        docs.set_focused(false);
        self.peeked = Some(of);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Shows the menu of completions with `text`, a line to each entry, and the line `marked`
    /// picked out, next to the cursor. Its stretches are drawn as `paints` say, and `suggestion`
    /// is what the entry picked adds after the cursor.
    pub(crate) fn show_menu(
        &mut self,
        text: &str,
        paints: &[Paint],
        marked: usize,
        suggestion: Option<&str>,
    ) {
        let menu = &mut self.menu;
        menu.set(text, paints, Tag::Border, None);
        menu.set_marked_line(Some(marked));
        let mut suggestion_buf =
            match mem::replace(&mut self.menu_state, MenuState::Hidden(String::new())) {
                MenuState::Hidden(buf) | MenuState::Shown(buf) => buf,
            };
        suggestion_buf.clear();
        if let Some(suggestion) = suggestion {
            suggestion_buf.push_str(suggestion);
        }
        self.menu_state = MenuState::Shown(suggestion_buf);
        self.is_dirty = true;
        self.check_invariants();
    }

    /// Takes the menu of completions away, if it is shown.
    pub(crate) fn hide_menu(&mut self) {
        if let MenuState::Shown(mut buf) =
            mem::replace(&mut self.menu_state, MenuState::Hidden(String::new()))
        {
            buf.clear();
            self.menu_state = MenuState::Hidden(buf);
            self.is_dirty = true;
        }
    }

    /// The box of docs, with its syntax, and the language its text is written in, while it is
    /// shown or open and its text has a language.
    pub(crate) fn docs_to_dress(&mut self) -> Option<(LanguageTag, Highlighted<'_>)> {
        let is_shown = self.peeked.is_some() || self.contains(Shown::Docs);
        let docs = is_shown.then_some(&mut *self.windows.docs)?;
        let language = docs.language().cloned()?;
        Some((language, docs.highlighted()))
    }

    /// What the box of docs that is shown without the keys is about, none while there is none.
    pub(crate) fn peeked(&self) -> Option<&Place> {
        self.peeked.as_ref()
    }

    /// Takes away the box of docs that is shown without the keys, if there is one.
    pub(crate) fn hide_docs(&mut self) {
        self.is_dirty |= self.peeked.take().is_some();
    }

    /// Gives the keys to the box of docs that is shown.
    pub(crate) fn focus_docs(&mut self) {
        if self.peeked.take().is_none() {
            return;
        }
        self.windows.docs.set_focused(true);
        self.show(Shown::Docs);
    }

    /// Brings the box that reads what is wrong at the cursor of `scratch` up to date, closing it
    /// when `scratch` no longer lends it anything, and takes the passive box of `scratch` away
    /// while a window is where it would be. It is done before anything that depends on whether
    /// the box is open: a key, and a draw.
    pub(crate) fn sync_hover(&mut self, scratch: &mut Scratch, outputs: &mut Vec<Output>) {
        if self.top() != Some(Shown::Hover) {
            scratch.end_hover();
            scratch.set_hover_off(self.is_open() || self.peeked.is_some());
        } else if !self.windows.hover.refresh(scratch) {
            self.close_top(outputs);
            scratch.set_hover_off(false);
        }
        self.check_invariants();
    }

    /// Opens the list of the language servers, which is empty until the editor fills it.
    pub(crate) fn open_servers(&mut self, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.servers.open();
        self.show(Shown::Servers);
    }

    /// The window of the language servers, none while it is closed.
    pub(crate) fn servers_mut(&mut self) -> Option<&mut ServersOverlay> {
        self.contains(Shown::Servers)
            .then_some(&mut *self.windows.servers)
    }

    /// Opens `text` as the log of `key` over the list of the servers. Does nothing unless the
    /// list is on top.
    pub(crate) fn open_server_log(&mut self, key: ServerKey, text: &str) {
        if self.top() != Some(Shown::Servers) {
            return;
        }
        self.windows.server_log.fill(key, text);
        self.show(Shown::ServerLog);
    }

    /// The window of a server's log, none while it is closed.
    pub(crate) fn server_log_mut(&mut self) -> Option<&mut ServerLogOverlay> {
        self.contains(Shown::ServerLog)
            .then_some(&mut *self.windows.server_log)
    }

    /// Opens the window that shows what `command` prints, and asks the frontend in `outputs` to
    /// run it.
    pub(crate) fn open_shell(&mut self, command: &str, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        outputs.push(self.windows.shell.start(command));
        self.show(Shown::Shell);
    }

    /// Opens the list that asks whether `folder` is trusted.
    pub(crate) fn open_trust(&mut self, folder: &Path, outputs: &mut Vec<Output>) {
        self.close_all(outputs);
        self.windows.trust.open(folder);
        self.show(Shown::Trust);
    }

    /// Opens the runner profile & model-override overlay.
    pub(crate) fn open_runners(
        &mut self,
        active_runner: &str,
        overrides: ModelOverrides,
        usage: BTreeMap<Box<str>, RunnerUsage>,
        models: &[ModelGroup],
    ) {
        self.windows
            .runners
            .open(active_runner, overrides, usage, models);
        self.show(Shown::Runners);
    }

    /// Updates discovered models in `RunnersOverlay` if it is currently open for `runner`.
    pub(crate) fn refresh_runners_models(&mut self, runner: &str, groups: &[ModelGroup]) {
        if self.contains(Shown::Runners) {
            self.windows.runners.set_models(runner, groups);
        }
    }

    /// Opens the floating permission overlay for an agent's mid-run `NeedsInput` request.
    pub(crate) fn open_permission(&mut self, run: RunId, request: InputRequest) {
        self.windows.permission.open(run, request);
        if !self.contains(Shown::Permission) {
            self.show(Shown::Permission);
        }
    }

    /// Opens the progress overview overlay (`<leader>p`).
    pub(crate) fn open_tasks(
        &mut self,
        tasks: &[TaskRecord],
        stats: ProgressStats,
        outputs: &mut Vec<Output>,
    ) {
        self.windows.tasks.open(tasks, stats);
        outputs.extend(self.windows.tasks.take_output());
        self.show(Shown::Tasks);
    }

    /// Updates the progress overview in place if it is currently open.
    pub(crate) fn refresh_tasks(
        &mut self,
        tasks: &[TaskRecord],
        stats: ProgressStats,
        outputs: &mut Vec<Output>,
    ) {
        if self.contains(Shown::Tasks) {
            self.windows.tasks.refresh(tasks, stats);
            outputs.extend(self.windows.tasks.take_output());
        }
    }

    /// Updates the inbox overlay in place if it is currently open.
    pub(crate) fn refresh_inbox(&mut self, items: &[InboxItem]) {
        if self.contains(Shown::Inbox) {
            self.windows.inbox.refresh(items);
        }
    }

    /// Feeds a loaded Markdown preview to the tasks overlay. Returns `true` if shown.
    pub(crate) fn show_task_preview(&mut self, task_id: &str, markdown: &str) -> bool {
        self.windows.tasks.show_preview(task_id, markdown)
    }

    /// Opens the user inbox overlay.
    pub(crate) fn open_inbox(&mut self, items: &[InboxItem]) {
        self.windows.inbox.open(items);
        self.show(Shown::Inbox);
    }

    /// Opens the user inbox overlay directly onto `item_id`'s question form.
    pub(crate) fn open_inbox_question(&mut self, items: &[InboxItem], item_id: &str) {
        self.windows.inbox.open_question(items, item_id);
        self.show(Shown::Inbox);
    }

    /// Opens the orchestra flow & session overlay.
    pub(crate) fn open_flow(&mut self, current: OrchestraFlow) {
        self.windows.flow.open(current);
        self.show(Shown::Flow);
    }

    /// Takes the choice picked in `FlowOverlay`, if any.
    pub(crate) fn take_flow_choice(&mut self) -> Option<FlowChoice> {
        self.windows.flow.take_picked()
    }

    /// Opens the quick-note overlay with captured source context and snippet.
    pub(crate) fn open_quick_note(
        &mut self,
        source: &str,
        start_line: usize,
        end_line: usize,
        snippet: &str,
    ) {
        self.windows
            .quick_note
            .open(source, start_line, end_line, snippet);
        self.show(Shown::QuickNote);
    }

    /// Opens the file explorer rooted at `root`.
    pub(crate) fn open_file_explorer(&mut self, root: &Path, outputs: &mut Vec<Output>) {
        self.windows
            .explorer
            .open_files(root.to_path_buf(), outputs);
        self.show(Shown::Explorer);
    }

    /// Feeds directory entries into the explorer overlay.
    pub(crate) fn take_dir_entries(
        &mut self,
        path: &Path,
        entries: Box<[DirEntry]>,
        outputs: &mut Vec<Output>,
    ) {
        self.windows
            .explorer
            .take_dir_entries(path, entries, outputs);
    }

    /// Feeds a preview response to the explorer overlay, returning the preview `TextBox` and file
    /// path when syntax highlighting should run, or returning `file` untouched when not handled.
    pub(crate) fn show_explorer_preview(
        &mut self,
        id: u64,
        file: PreviewFile,
    ) -> result::Result<(Highlighted<'_>, PathBuf), PreviewFile> {
        self.windows.explorer.show_preview(id, file)
    }

    /// Returns the captured preview context when an open overlay has focus inside its preview
    /// pane (for `<leader>q` quick notes).
    pub(crate) fn focused_preview_context(&self) -> Option<widgets::PreviewContext> {
        if self.contains(Shown::Explorer) {
            return self.windows.explorer.focused_preview_context();
        }
        if self.contains(Shown::Tasks) {
            return self.windows.tasks.focused_preview_context();
        }
        None
    }

    /// Takes the formatted note submitted from `QuickNoteOverlay`, if any.
    pub(crate) fn take_quick_note(&mut self) -> Option<Box<str>> {
        self.windows.quick_note.take_submitted()
    }

    /// Adds what command `id` printed to its window. Returns the output that stops the command,
    /// when it printed more than the window keeps.
    pub(crate) fn shell_print(&mut self, id: u64, text: &str) -> Option<Output> {
        self.windows.shell.print(id, text)
    }

    /// Says command `id` ended.
    pub(crate) fn shell_exited(&mut self, id: u64, status: Option<i32>) {
        self.windows.shell.exited(id, status);
    }

    /// Takes `key` down the layers, to the messages and then the open window. The window runs the
    /// actions of the overlay's own group. The editor's are added to `requests` for it to run,
    /// which this clears first, and what the overlay has for the frontend to `outputs`. A key the
    /// window doesn't bind is dropped, so it never reaches the editor under it. An escape it has
    /// no use for closes it.
    ///
    /// Returns none when no window is open and no layer used the key, once a box that read what
    /// `scratch` no longer says has closed, so the key is for what is under them. Fails when the
    /// overlay ran something that doesn't exist, for the editor to say so.
    pub(crate) fn key_press(
        &mut self,
        key: Key,
        scratch: &mut Scratch,
        requests: &mut Vec<Action>,
        outputs: &mut Vec<Output>,
    ) -> Option<Result<()>> {
        self.sync_hover(scratch, outputs);
        let was_open = self.is_open();
        let (press, result) = self.press_layers(key, requests, outputs);
        (was_open || press != Press::Ignored).then_some(result)
    }

    fn press_layers(
        &mut self,
        key: Key,
        requests: &mut Vec<Action>,
        outputs: &mut Vec<Output>,
    ) -> (Press, Result<()>) {
        let Self { open, windows, .. } = self;
        let mut result = Ok(());
        let press = open.press(key, key == Key::new(KeyCode::Esc), |shown, key| {
            let handled = windows.get_mut(*shown).key_press(key, requests);
            handled.unwrap_or_else(|error| {
                result = Err(error);
                Handled::Close
            })
        });
        while let Some(output) = self.take_output() {
            outputs.push(output);
        }
        self.finish_closing(outputs);
        (press, result)
    }

    /// What the open overlay has for the frontend.
    pub(crate) fn take_output(&mut self) -> Option<Output> {
        let shown = self.top()?;
        self.windows.get_mut(shown).take_output()
    }

    /// Does an action of an overlay's own group. One of another overlay's group is dropped.
    pub(crate) fn act(&mut self, action: OverlayAction) {
        // The others need the key that ran them, so the overlay did them in `key_press`
        if let (Some(Shown::Test), OverlayAction::Test(action)) = (self.top(), action) {
            match action {}
        }
    }

    /// Shows what the frontend found for search `id` in the search, if it is open, and picks
    /// from it when the user already did, which closes it, leaves its actions in `requests` and
    /// adds what the frontend is to be told to `outputs`.
    pub(crate) fn found(
        &mut self,
        id: u64,
        text: &str,
        requests: &mut Vec<Action>,
        outputs: &mut Vec<Output>,
    ) {
        if self.top() == Some(Shown::Search)
            && self.windows.search.found(id, text, requests) == Handled::Close
        {
            self.close_top(outputs);
        }
    }

    /// The file the open search wants read for its preview, and the number to ask with, once.
    pub(crate) fn take_preview_request(&mut self) -> Option<(u64, Box<Path>)> {
        if self.top() != Some(Shown::Search) {
            return None;
        }
        self.windows.search.take_preview_request()
    }

    /// Shows `buffer`, which `highlighter` is the highlighter of, as the answer to preview request
    /// `id`, if the search is open and still waits for it. Returns whether it does.
    pub(crate) fn show_preview(
        &mut self,
        id: u64,
        buffer: Buffer,
        highlighter: Highlighter,
    ) -> bool {
        self.top() == Some(Shown::Search)
            && self.windows.search.show_preview(id, buffer, highlighter)
    }

    /// The text box of the preview, with its highlighter, and the file it is of, none while no preview
    /// is shown.
    pub(crate) fn preview_text_mut(&mut self) -> Option<(Highlighted<'_>, &Path)> {
        if self.top() != Some(Shown::Search) {
            return None;
        }
        self.windows.search.preview_text_mut()
    }

    /// The search `id` failed, so nothing it was asked for is waited for.
    pub(crate) fn search_failed(&mut self, id: u64) {
        self.windows.search.failed(id);
    }

    /// Closes the window of command `id`, which could not be started, if it is open.
    pub(crate) fn shell_failed(&mut self, id: u64, outputs: &mut Vec<Output>) {
        if self.windows.shell.failed(id) && self.top() == Some(Shown::Shell) {
            self.close_top(outputs);
        }
        self.check_invariants();
    }

    /// Follows `config` from now on. A config that fails leaves the overlays as they were.
    pub(crate) fn set_config(&mut self, config: &Config) -> Result<()> {
        // Every key tree is made before any overlay changes, so one that fails changes none
        config.keys.check_all_trees()?;
        self.slides.set_animation(config.animation);
        for overlay in self.windows.all_mut() {
            overlay.set_config(config)?;
        }
        self.menu.set_config(config)?;
        Ok(())
    }

    /// Draws the layers from the bottom up. A window is over the whole of `bounds`, in a pane
    /// placed where its layout says, so none draws a border of its own. The box that reads what
    /// is wrong at the cursor goes by the cursor of `scratch`, and the messages are inside `free`.
    pub(crate) fn render(
        &mut self,
        bounds: Rect,
        free: Rect,
        scratch: &mut Scratch,
        canvas: &mut Canvas<'_>,
    ) {
        self.is_dirty = false;
        self.slides.begin(canvas.frame_area());
        let Self {
            open,
            peeked,
            menu,
            menu_state,
            layout,
            slides,
            windows,
            ..
        } = self;
        // Every box next to the cursor has its place before any is drawn
        let anchor = scratch.hover_anchor();
        let has = |shown| open.layers().iter().any(|layer| *layer.content() == shown);
        let is_docs_shown = peeked.is_some() || has(Shown::Docs);
        let placed = floats::place(
            layout,
            anchor,
            &mut [
                (Floating::Docs, is_docs_shown, &mut *windows.docs),
                (Floating::Hover, has(Shown::Hover), &mut *windows.hover),
                (Floating::Menu, menu_state.is_shown(), &mut **menu),
            ],
        );
        if peeked.is_some() {
            draw_placed(&mut *windows.docs, placed.docs, canvas);
        }
        if menu_state.is_shown() {
            if let (Some(text), Some((at, rect))) = (menu_state.suggestion(), anchor) {
                draw_suggestion(text, at, rect, canvas);
            }
            draw_placed(&mut **menu, placed.menu, canvas);
        }
        let mut ghost = 0;
        for index in 0..open.len() {
            ghost = slides.draw_ghosts(ghost, index, canvas);
            let shown = *open.layers()[index].content();
            match shown {
                Shown::Hover => draw_placed(&mut *windows.hover, placed.hover, canvas),
                Shown::Docs => draw_placed(&mut *windows.docs, placed.docs, canvas),
                Shown::Notifications => {
                    // On the top layer of the cells too, so nothing is ever over a message
                    canvas.on_top().child(&mut *windows.notifications, free);
                }
                // They draw their own two-window borders matching Search
                Shown::Search => slides.draw(shown, canvas, |canvas| {
                    canvas.lifted(bounds).child(&mut *windows.search, bounds);
                }),
                Shown::Explorer => slides.draw(shown, canvas, |canvas| {
                    canvas.lifted(bounds).child(&mut *windows.explorer, bounds);
                }),
                Shown::Tasks => slides.draw(shown, canvas, |canvas| {
                    canvas.lifted(bounds).child(&mut *windows.tasks, bounds);
                }),
                Shown::Test
                | Shown::Command
                | Shown::Diagnostics
                | Shown::Actions
                | Shown::Servers
                | Shown::ServerLog
                | Shown::Shell
                | Shown::Trust
                | Shown::Runners
                | Shown::Permission
                | Shown::Inbox
                | Shown::Flow
                | Shown::QuickNote => slides.draw(shown, canvas, |canvas| {
                    render_window(windows.get_mut(shown), layout, bounds, canvas);
                }),
            }
        }
        // The ones that went last, over every window
        slides.draw_ghosts(ghost, usize::MAX, canvas);
        slides.end();
    }

    /// Checks the rules of what the overlays hold. Debug builds only.
    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        for overlay in self.windows.all() {
            overlay.check_invariants();
        }
        self.menu.check_invariants();
        let layers = self.open.layers();
        let on_top: Option<Shown> = layers
            .last()
            .filter(|layer| layer.is_on_top() && !layer.is_modal())
            .map(|layer| *layer.content());
        assert!(
            on_top == Some(Shown::Notifications),
            "the messages are over every window, and let the keys through"
        );
        let windows = layers.iter().filter(|layer| !layer.is_on_top()).count();
        assert!(
            self.peeked.is_none() || windows == 0,
            "the box of docs without the keys is over the text only"
        );
        assert!(windows + 1 == layers.len(), "only the messages stay on top");
        for (index, layer) in layers.iter().enumerate() {
            assert!(
                !layer.is_closing(),
                "a layer is taken away as soon as it begins to close"
            );
            assert!(
                layers[..index]
                    .iter()
                    .all(|below| below.content() != layer.content()),
                "an overlay is in the stack once"
            );
            if matches!(layer.content(), Shown::Hover | Shown::Docs) {
                assert!(
                    windows == 1,
                    "it reads the text, so no other window is open"
                );
            }
            if *layer.content() == Shown::ServerLog {
                assert!(
                    index > 0 && *layers[index - 1].content() == Shown::Servers,
                    "a log is opened from the list of the servers"
                );
            }
        }
    }
}

/// Draws `element` in `rect`, or in an empty rect when the float layout had no room so its
/// dirty flag is still cleared instead of triggering a redraw loop.
fn draw_placed(element: &mut impl Element, rect: Option<Rect>, canvas: &mut Canvas<'_>) {
    canvas.child(
        element,
        rect.unwrap_or_else(|| Rect::new(0, 0, Area::new(0, 0))),
    );
}

/// Draws `overlay` as a window of the size it says in `bounds`.
fn render_window(
    overlay: &mut dyn Overlay,
    layout: &mut wend_ui::Layout,
    bounds: Rect,
    canvas: &mut Canvas<'_>,
) {
    let Some(size) = overlay.shape() else {
        debug_assert!(false, "only an overlay with a shape is drawn as a window");
        return;
    };
    let parts = match size {
        Shape::Share(share) => window::Parts::of(layout, bounds, share),
        Shape::Content(content) => {
            window::Parts::fitted(layout, bounds, content, &mut |cols, most| {
                overlay.rows(cols, most)
            })
        }
    };
    let mut canvas = canvas.lifted(parts.window);
    layout::draw_outline(parts.window, Tag::Border, &mut canvas);
    draw_window_chrome(
        parts.window,
        overlay.title(),
        overlay.footer_hint(),
        &mut canvas,
    );
    canvas.child(&mut Filling(overlay), parts.inside);
}

/// Draws the top-border title pill and optional bottom-border footer hint onto `window`.
pub(super) fn draw_window_chrome(
    window: Rect,
    title: &str,
    footer_hint: Option<&str>,
    canvas: &mut Canvas<'_>,
) {
    draw_window_chrome_colored(window, title, Tag::Info, footer_hint, canvas);
}

/// Draws the top-border title pill in `title_color` and optional bottom-border footer hint onto
/// `window`.
pub(super) fn draw_window_chrome_colored(
    window: Rect,
    title: &str,
    title_color: Tag,
    footer_hint: Option<&str>,
    canvas: &mut Canvas<'_>,
) {
    if window.area.cols <= 4 || window.area.rows == 0 {
        return;
    }
    let span_cols = window.area.cols.saturating_sub(4);
    if !title.is_empty() {
        let title_rect = Rect::new(
            window.col.saturating_add(2),
            window.row,
            Area::new(span_cols, 1),
        );
        let look = Look::from(title_color);
        let next = layout::text::write(canvas, title_rect, 0, 0, " ", look);
        let next = layout::text::write(canvas, title_rect, 0, next, title, look);
        let _ = layout::text::write(canvas, title_rect, 0, next, " ", look);
    }
    if let Some(hint) = footer_hint
        && !hint.is_empty()
        && window.area.rows >= 2
    {
        let bottom_row = window.row.saturating_add(window.area.rows - 1);
        let hint_rect = Rect::new(
            window.col.saturating_add(2),
            bottom_row,
            Area::new(span_cols, 1),
        );
        let look = Look::from(Tag::LineNumber);
        let next = layout::text::write(canvas, hint_rect, 0, 0, " ", look);
        let next = layout::text::write(canvas, hint_rect, 0, next, hint, look);
        let _ = layout::text::write(canvas, hint_rect, 0, next, " ", look);
    }
}

/// An overlay inside its pane, which the pane has already placed, so it fills what it is given.
struct Filling<'a>(&'a mut dyn Overlay);

impl Element for Filling<'_> {
    fn is_dirty(&self) -> bool {
        self.0.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.0.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.0.render(rect, canvas);
    }
}

/// Draws `text` dim from `at`, the cursor, as far as `rect` goes, for what taking a completion
/// would put there.
fn draw_suggestion(text: &str, at: CellPosition, rect: Rect, canvas: &mut Canvas<'_>) {
    let end = rect.col.saturating_add(rect.area.cols);
    // A hint, drawn as the language servers' are: dim, and underlined
    let look = Look {
        content: Tag::Suggestion,
        diagnostic: Some(Severity::Hint.tag()),
        ..Look::default()
    };
    let glyphs = text.chars().take_while(|&glyph| glyph != '\n');
    for (col, glyph) in (at.col..end).zip(glyphs) {
        // A glyph that isn't one cell wide would have to be told to its tails
        if unicode_width::UnicodeWidthChar::width(glyph) != Some(1) {
            break;
        }
        canvas.write(
            CellPosition::new(col, at.row),
            Sketch {
                grapheme: Grapheme::from_char(glyph),
                look,
                ..Sketch::default()
            },
        );
    }
}
