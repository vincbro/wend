use std::{collections::BTreeMap, path::Path, time::Duration, vec::Drain};

use wend_harness::Event as HarnessEvent;
use wend_term::{
    canvas::Canvas,
    frame::{Area, Frame, Rect},
    theme::Theme,
    units,
};
use wend_text::{Mode, buffer::Reload};
use wend_ui::{Id, Size, Spec};
use wend_widgets::text;

use crate::{
    FilePath,
    config::Config,
    diagnostics,
    diagnostics::{Diagnostic, Unit},
    harness::HarnessSurface,
    input::{
        Failure, HarnessInput, Input, Message, PreviewFile, ShellEvent, action::Action, key::Key,
    },
    output::Output,
    overlay::{Overlays, key_hints},
    places::Places,
    scratch::Scratch,
    server::{ServerKey, ServerState},
    syntax::{LanguageTag, Loader},
    text_box::annotations::AnnotationList,
};

mod frame_pool;
use frame_pool::FramePool;
pub use wend_widgets::notifications::MessageKind;
mod status_bar;
use status_bar::{Facts, StatusBar};
mod actions;
mod completion;
use actions::Offered;
mod docs;
use docs::Docs;
mod pending;
use pending::Pending;
mod error;
mod preview;
mod problems;
mod route;
mod server_logs;
use server_logs::ServerLogs;
mod servers;
mod workspace;
pub use error::{Error, Result};
use workspace::{Named, Workspace};

/// How many frames pass between the editor and the frontend. The frontend keeps the one on
/// screen to draw only what differs from it, so one is always away, and the others are the
/// editor's to draw into.
const FRAME_COUNT: usize = 3;

const SCRATCH: Id = Id::new(1);
const STATUS_BAR: Id = Id::new(2);

/// Where the scratch and the status bar are on a screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Parts {
    scratch: Rect,
    status_bar: Rect,
}

impl Parts {
    /// The status bar is the last row of `area`, and the scratch has the rows above it.
    fn of(layout: &mut wend_ui::Layout, area: Area) -> Self {
        layout.clear();
        let bounds = Rect::new(0, 0, area);
        let screen = units::to_units(bounds);
        let room = Spec::column().size(Size::Fixed(screen.width), Size::Fixed(screen.height));
        layout.open(None, room);
        layout.leaf(SCRATCH, Spec::row().size(Size::GROW, Size::GROW));
        let row = Size::units(i32::from(area.rows.min(1)));
        layout.leaf(STATUS_BAR, Spec::row().size(Size::GROW, row));
        layout.close();
        layout.solve(screen, &mut ());
        let cells = |id| layout.rect(id).map_or(bounds, units::to_cells);
        Self {
            scratch: cells(SCRATCH),
            status_bar: cells(STATUS_BAR),
        }
    }
}

/// Which full-screen surface fills the area above the status bar.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Surface {
    Scratch,
    Harness,
}

/// Holds the whole editor: the terminal's area, the scratch, the harness surface and the overlay
/// over it, with the workspace of the documents that aren't shown.
///
/// After every public call the scratch fills what the status bar leaves of the terminal, the
/// scratch and the workspace keep their own invariants, and the editor is only out of date when
/// every frame is out being drawn. `check_invariants` checks them.
#[derive(Debug)]
pub struct Editor {
    area: Area,
    /// What the screen and then the status bar are laid out in, one after the other, so that
    /// its memory is reused.
    layout: wend_ui::Layout,
    parts: Parts,
    surface: Surface,
    workspace: Workspace,
    scratch: Scratch,
    harness: HarnessSurface,
    /// What the language servers find wrong, in the files that are open and the ones that aren't.
    diagnostics: diagnostics::Store,
    /// What the frontend last said of each language server.
    servers: BTreeMap<ServerKey, ServerState>,
    /// What the language servers wrote to their logs.
    server_logs: ServerLogs,
    /// Whether the list of the servers may say less than is known. Making it counts over every
    /// file, so it is made once for a run of inputs and not for each.
    is_server_list_stale: bool,
    docs: Docs,
    /// What the language server offered to do, while the window that lists it is open.
    offered: Option<Offered>,
    /// What is asked of the language server to complete, and what it offered.
    completion: completion::Completion,
    /// The files asked for that haven't come, which cover the text while they are waited for.
    reads: Pending,
    /// The writes asked for that haven't been answered, which the status bar says once they take
    /// long.
    saves: Pending,
    /// The annotations being made for the scratch, kept so that their memory is reused.
    annotations: AnnotationList,
    /// The revision of the diagnostics and the file the scratch's annotations were last made from.
    marked: Option<(u64, FilePath)>,
    status_bar: StatusBar,
    /// The name of the file shown as the status bar says it, kept so that its memory is reused.
    shown_name: String,
    /// Harness status note formatted into a reused buffer so `Editor::apply` allocates nothing.
    harness_status: String,
    /// Pending combo key hints filled into a reused buffer so `Editor::draw` allocates nothing.
    pending_hints: Vec<(Key, &'static str)>,
    /// The windows floating over the editor, and what it told, which is over them.
    overlays: Overlays,
    /// What the editor follows, kept for the text boxes of the windows it opens.
    config: Config,
    /// How every cell is drawn.
    theme: Theme,
    /// The root and the home, which every path the user types is read against and every path the
    /// editor says is shown by.
    places: Places,
    outputs: Vec<Output>,
    /// The time the frontend was last asked to wake the editor at, that hasn't come yet.
    asked: Option<Duration>,
    /// What the scratch asked of the editor, kept so that its memory is reused.
    requests: Vec<Action>,
    frame_pool: FramePool,
    is_stale: bool,
    /// The last frame sent, to check that a frame that is skipped would have been the same.
    #[cfg(debug_assertions)]
    sent: Option<Frame>,
}

impl Editor {
    /// Starts an editor that follows `config`.
    pub fn new(area: Area, config: &Config) -> Result<Self> {
        Self::with_loader(area, config, Loader::new()?)
    }

    /// Starts an editor that follows `config` and loads grammars with `loader`.
    fn with_loader(area: Area, config: &Config, loader: Loader) -> Result<Self> {
        let scratch = Scratch::new(Rect::new(0, 0, area), config)?;
        let harness = HarnessSurface::new(Rect::new(0, 0, area), config)?;
        let mut editor = Self {
            area,
            layout: wend_ui::Layout::new(),
            // Solved by the `fit_parts` below
            parts: Parts {
                scratch: Rect::new(0, 0, area),
                status_bar: Rect::new(0, 0, area),
            },
            surface: Surface::Scratch,
            workspace: Workspace::new(loader),
            scratch,
            harness,
            diagnostics: diagnostics::Store::default(),
            marked: None,
            servers: BTreeMap::new(),
            server_logs: ServerLogs::default(),
            is_server_list_stale: false,
            docs: Docs::new(config),
            offered: None,
            completion: completion::Completion::new(),
            reads: Pending::new(config.animation.loading_delay.duration()),
            saves: Pending::new(config.animation.saving_delay.duration()),
            annotations: AnnotationList::default(),
            status_bar: StatusBar::new(),
            shown_name: String::new(),
            harness_status: String::new(),
            pending_hints: Vec::new(),
            overlays: Overlays::new(config)?,
            config: config.clone(),
            theme: Theme::default(),
            places: Places::default(),
            outputs: vec![],
            asked: None,
            requests: vec![],
            frame_pool: FramePool::new(FRAME_COUNT, area),
            is_stale: true,
            #[cfg(debug_assertions)]
            sent: None,
        };
        editor.fit_parts();
        editor.overlays.notifications_mut().fit(area.cols);
        editor.check_invariants();
        Ok(editor)
    }

    /// Applies `input`, then draws a frame if the screen is out of date and a spare frame is
    /// in the pool. Inputs that arrive while every frame is out share the next frame.
    ///
    /// An input that fails is not an error of this call: the editor says so in a message
    /// and goes on, so a frontend can't end the editor with one.
    pub fn apply(&mut self, input: Input) {
        self.apply_one(input);
        self.finish_apply();
    }

    /// Applies every input waiting in `inputs`, in order, and empties it, so the buffer is
    /// the frontend's to fill again. The text is parsed and a frame drawn once for the whole
    /// batch, and what the editor says comes out in the order the inputs came in, ahead of the
    /// frame. The editor ends up as it does when the same inputs are applied one by one.
    pub fn apply_batch(&mut self, inputs: &mut Vec<Input>) {
        for input in inputs.drain(..) {
            self.apply_one(input);
        }
        self.finish_apply();
    }

    /// What follows the inputs of a call, once for all of them.
    fn finish_apply(&mut self) {
        self.sync_documents();
        self.list_servers_if_stale();
        self.draw_if_stale();
        // Last, since drawing can fail and so tell something
        if let Some(wake) = self.take_wake() {
            self.outputs.push(Output::Wake(wake));
        }
    }

    /// The time the editor next has to be told of with `Input::Tick`, when that isn't what was
    /// already asked for. None while nothing on screen is waiting for time. The frontend keeps
    /// only the last time it was asked for, so this is the first of what everything waits for.
    fn take_wake(&mut self) -> Option<Duration> {
        let next = [
            self.overlays.next_wake(),
            self.status_bar.next_wake(),
            self.docs.next_wake(),
            self.completion.next_wake(),
            self.reads.next_wake(),
            self.saves.next_wake(),
            self.harness.next_wake(),
        ]
        .into_iter()
        .flatten()
        .min();
        if next == self.asked {
            return None;
        }
        self.asked = next;
        next
    }

    /// Says it is `now` since the editor started, to what moves or waits for time.
    fn tick(&mut self, now: Duration) {
        self.overlays.tick(now);
        self.status_bar.tick(now);
        self.tick_docs(now);
        self.tick_completion(now);
        self.reads.tick(now);
        self.saves.tick(now);
        self.harness.tick(now);
        self.asked = self.asked.filter(|&asked| asked > now);
    }

    /// Applies `input` and leaves the drawing to the caller.
    fn apply_one(&mut self, input: Input) {
        // What changes the elements is for them to say, these change what they can't know of
        let changed = matches!(
            input,
            Input::Resize(_)
                | Input::Config(_)
                | Input::Theme(_)
                | Input::Language { .. }
                | Input::Grammar { .. }
        );
        // A key or an action may pick from the list, by the line a server is on
        if matches!(input, Input::Key(_) | Input::Action(_)) {
            self.list_servers_if_stale();
        }
        if let Err(error) = self.try_apply(input) {
            self.fail(&error);
        }
        // After every input, so a cursor that moves away and back in one batch takes it away
        self.drop_stale_docs();
        self.ask_for_preview();
        self.follow_completion();
        self.is_stale |= changed;
    }

    /// Tells the frontend of every document that changed, ahead of the frame and of anything
    /// else that is said after it.
    fn sync_documents(&mut self) {
        self.workspace
            .sync(&mut self.scratch, &mut self.diagnostics, &mut self.outputs);
    }

    /// Gives the scratch the diagnostics of the file it shows, when either may have changed.
    fn mark_diagnostics(&mut self) {
        let Some(path) = self.workspace.shown_path() else {
            return;
        };
        let revision = self.diagnostics.revision();
        if self
            .marked
            .as_ref()
            .is_some_and(|(at, of)| *at == revision && of == path)
        {
            return;
        }
        self.marked = Some((revision, path.clone()));
        self.annotate();
    }

    /// Draws a frame if the screen is out of date and a spare frame is in the pool.
    fn draw_if_stale(&mut self) {
        // Before asking what is dirty, since new annotations make the scratch so
        self.mark_diagnostics();
        self.update_status_bar();
        let is_stale = self.is_stale
            || self.status_bar.is_dirty()
            || self.scratch.is_dirty()
            || match self.surface {
                Surface::Harness => self.harness.is_dirty(),
                Surface::Scratch => self.harness.is_background_dirty(),
            }
            || self.reads.is_dirty()
            || self.overlays.is_dirty();
        if !is_stale {
            self.check_nothing_to_draw();
        } else if let Some(mut frame) = self.frame_pool.take() {
            // Cleared first, so the editor is never out of date with a frame in hand
            self.is_stale = false;
            // Parsed only when a frame is drawn, so a batch of inputs costs one parse
            match self
                .workspace
                .reparse(&mut self.scratch, &self.config.languages)
            {
                Ok(wanted) => {
                    let grammars = wanted.into_iter().map(|tag| Output::Grammar { tag });
                    self.outputs.extend(grammars);
                }
                Err(error) => {
                    self.fail(&error);
                    // Reparse failure resets the buffer to plain text, so update the status bar
                    // before drawing this frame
                    self.update_status_bar();
                }
            }
            self.draw(&mut frame);
            #[cfg(debug_assertions)]
            self.sent.clone_from(&Some(frame.clone()));
            self.outputs.push(Output::Frame(frame));
        } else {
            // Waits for a frame, even when what said so is gone by the time there is one
            self.is_stale = true;
        }
        assert!(
            !self.is_stale || self.frame_pool.is_empty(),
            "apply draws a stale editor as soon as a frame is spare"
        );
        // Checked whether or not the inputs worked, a failure leaves the editor consistent too
        self.check_invariants();
    }

    /// Gives the status bar the facts of the document shown, which makes it dirty when one of
    /// them changed.
    fn update_status_bar(&mut self) {
        if let Some(name) = self.workspace.shown_name() {
            self.places.write_shown(name, &mut self.shown_name);
        } else {
            self.shown_name.clear();
            self.shown_name.push_str("[scratch]");
        }
        let (line, column) = self.scratch.cursor_line_column();
        let buffer = self.scratch.buffer();
        let server = self
            .scratch
            .language()
            .and_then(|tag| self.config.languages.server_of(tag))
            .zip(self.workspace.shown_path())
            .and_then(|(name, path)| servers::of_file(&self.servers, name, path));
        let (errors, warnings) = self.workspace.shown_path().map_or((0, 0), |path| {
            self.diagnostics
                .reports(path)
                .iter()
                .map(diagnostics::Report::counts)
                .fold((0, 0), |(errors, warnings), counts| {
                    (errors + counts.errors, warnings + counts.warnings)
                })
        });
        if self.surface == Surface::Harness {
            let active_box = self.harness.active_text_box();
            let active_line = active_box.text().head_line() + 1;
            let active_column = active_box.text().head_column() + 1;
            let active_lines = active_box.text().buffer().rope().line_len().max(1);
            self.status_bar.update(&Facts {
                mode: self.harness.mode(),
                name: "[harness]",
                is_unsaved: false,
                saving: self.saves.frame(),
                language: None,
                line: active_line,
                column: active_column,
                lines: active_lines,
                server: None,
                errors: 0,
                warnings: 0,
                harness: None,
            });
            return;
        }
        let has_harness_note = self.harness.write_status_note(&mut self.harness_status);
        self.status_bar.update(&Facts {
            mode: self.scratch.mode(),
            name: &self.shown_name,
            is_unsaved: buffer.is_dirty(),
            saving: self.saves.frame(),
            language: self.scratch.language().map(LanguageTag::as_str),
            line,
            column,
            lines: buffer.rope().line_len().max(1),
            server,
            errors,
            warnings,
            harness: has_harness_note.then_some(self.harness_status.as_str()),
        });
    }

    /// In a debug build, draws the frame that is about to be skipped and checks it is the one
    /// last sent, so a change that no element tells of is found here and not on screen.
    #[cfg_attr(not(debug_assertions), allow(clippy::unused_self))]
    fn check_nothing_to_draw(&mut self) {
        #[cfg(debug_assertions)]
        if let Some(sent) = self.sent.take() {
            let mut frame = sent.clone();
            self.draw(&mut frame);
            assert!(
                frame.looks_like(&sent),
                "an element that changes says it is dirty, so a skipped frame is the one on screen"
            );
            self.sent = Some(sent);
        }
    }

    fn try_apply(&mut self, input: Input) -> Result<()> {
        match input {
            Input::Action(action) => self.try_perform(&action)?,
            Input::Key(key) => self.key_press(key),
            // Not `resize`, which checks the editor is drawn, and in a batch it is not yet
            Input::Resize(area) => self.fit_to(area),
            Input::File {
                path,
                name,
                bytes,
                line,
            } => {
                self.reads.answered();
                self.surface = Surface::Scratch;
                self.take_file(path, name, &bytes, line)?;
            }
            Input::Changed { path, bytes } => self.take_changed(&path, &bytes)?,
            Input::Missing { path, name, line } => {
                self.reads.answered();
                self.surface = Surface::Scratch;
                self.take_missing(path, name, line);
            }
            Input::Saved {
                path,
                name,
                from,
                rope,
            } => self.take_saved(path, name, from.as_ref(), rope),
            Input::Renamed { from, to } => self.take_renamed(&from, to)?,
            Input::Drawn(frame) => self.frame_pool.place(frame),
            Input::Language {
                tag,
                grammar,
                settings,
            } => {
                if let Err(error) =
                    self.workspace
                        .load_language(&mut self.scratch, tag, grammar, settings)
                {
                    self.fail(&error);
                }
                self.highlight_preview()?;
                self.dress_docs()?;
            }
            Input::Grammar { tag, grammar } => {
                if let Err(error) = self.workspace.load_grammar(tag, grammar) {
                    self.fail(&error);
                }
                // What a text names in another language may be this one
                self.highlight_preview()?;
                self.dress_docs()?;
            }
            Input::Start { places, is_trusted } => {
                self.places = places;
                if !is_trusted {
                    self.open_trust();
                }
            }
            Input::Config(config) => self.try_set_config(&config)?,
            Input::Theme(theme) => self.theme = *theme,
            Input::Message(Message::Failed(failure)) => self.fail(&Error::Frontend(failure)),
            Input::Tick(now) => self.tick(now),
            Input::SearchResults { id, text } => self.search_results(id, &text),
            Input::Preview { id, file } => self.take_preview(id, file)?,
            Input::DirEntries { path, entries } => {
                self.overlays
                    .take_dir_entries(&path, entries, &mut self.outputs);
                self.is_stale = true;
            }
            Input::Shell { id, event } => match event {
                ShellEvent::Output(text) => {
                    self.outputs.extend(self.overlays.shell_print(id, &text));
                }
                ShellEvent::Exit(status) => self.overlays.shell_exited(id, status),
            },
            Input::Server { key, state } => {
                let result = self.take_server(&key, state);
                self.is_server_list_stale = true;
                // A server that ended takes what it found with it
                self.refresh_diagnostics();
                result?;
            }
            Input::ServerLog { key, text } => self.take_server_log(&key, &text),
            Input::Hover { id, answer } => self.take_docs(id, answer),
            Input::Completion { id, answer } => self.take_completion(id, answer),
            Input::CompletionResolved { id, resolved } => self.take_resolved(id, resolved),
            Input::CodeActions { id, answer } => self.take_actions(id, answer),
            Input::Diagnostics {
                path,
                server,
                version,
                unit,
                items,
            } => {
                self.take_diagnostics(&path, server, version, unit, items);
                self.is_server_list_stale = true;
                self.refresh_diagnostics();
            }
            Input::Harness(input) => self.apply_harness(*input),
        }
        Ok(())
    }

    fn take_saved(
        &mut self,
        path: FilePath,
        name: Box<Path>,
        from: Option<&FilePath>,
        rope: crop::Rope,
    ) {
        self.saves.answered();
        let message = format!("saved {}", self.places.shown(&name));
        self.overlays
            .notifications_mut()
            .push(MessageKind::Info, &message);
        let file = Named { path, name };
        self.workspace.saved(&mut self.scratch, file, from, rope);
    }

    fn apply_harness(&mut self, input: HarnessInput) {
        match input {
            HarnessInput::Event {
                run,
                event: HarnessEvent::NeedsInput(request),
                ..
            } => {
                self.overlays.open_permission(run, request);
                self.is_stale = true;
            }
            HarnessInput::TaskPreview { task_id, markdown } => {
                let _ = self.overlays.show_task_preview(&task_id, &markdown);
                self.is_stale = true;
            }
            HarnessInput::Models { runner, groups } => {
                self.overlays.refresh_runners_models(&runner, &groups);
                self.harness
                    .apply_input(HarnessInput::Models { runner, groups });
                self.is_stale = true;
            }
            other => {
                let is_state = matches!(other, HarnessInput::State(_));
                let notify = self.harness_notification(&other);
                self.harness.apply_input(other);
                if is_state {
                    self.sync_harness_state();
                }
                if let Some((kind, text)) = notify {
                    self.overlays.notifications_mut().push(kind, &text);
                }
                self.is_stale = true;
            }
        }
    }

    fn sync_harness_state(&mut self) {
        let stats = self.harness.progress_stats();
        self.overlays
            .refresh_tasks(self.harness.tasks(), stats, &mut self.outputs);
        self.overlays.refresh_inbox(self.harness.inbox());
        if let Some(item_id) = self.harness.take_pending_question()
            && self.surface == Surface::Harness
            && !self.overlays.is_open()
        {
            self.overlays
                .open_inbox_question(self.harness.inbox(), &item_id);
        }
    }

    fn harness_notification(&self, input: &HarnessInput) -> Option<(MessageKind, String)> {
        if self.surface != Surface::Scratch {
            return None;
        }
        match input {
            HarnessInput::Event {
                is_orchestra: true,
                event: HarnessEvent::Finished { .. },
                ..
            } => Some((MessageKind::Info, "Orchestra finished".to_owned())),
            HarnessInput::Event {
                is_orchestra: false,
                event: HarnessEvent::Finished { .. },
                ..
            } => Some((MessageKind::Info, "Task run finished".to_owned())),
            HarnessInput::Event {
                event: HarnessEvent::Failed(why),
                ..
            } => Some((MessageKind::Error, format!("Agent failed: {why}"))),
            HarnessInput::Error(why) => Some((MessageKind::Error, format!("Harness error: {why}"))),
            HarnessInput::State(_)
            | HarnessInput::Activity { .. }
            | HarnessInput::TaskPreview { .. }
            | HarnessInput::Models { .. }
            | HarnessInput::Event {
                event:
                    HarnessEvent::Started { .. }
                    | HarnessEvent::Text(_)
                    | HarnessEvent::Thinking(_)
                    | HarnessEvent::Tool { .. }
                    | HarnessEvent::ToolResult { .. }
                    | HarnessEvent::Subagent { .. }
                    | HarnessEvent::NeedsInput(_)
                    | HarnessEvent::Usage(_),
                ..
            } => None,
        }
    }

    /// Applies the choice picked in `FlowOverlay`, if any.
    pub(super) fn apply_picked_flow(&mut self) {
        let Some(choice) = self.overlays.take_flow_choice() else {
            return;
        };
        self.surface = Surface::Harness;
        self.harness.apply_flow_choice(choice, &mut self.outputs);
        self.is_stale = true;
    }

    /// Sends a quick note submitted from `QuickNoteOverlay` to the Orchestra without leaving the
    /// current surface.
    pub(super) fn apply_picked_quick_note(&mut self) {
        let Some(prompt) = self.overlays.take_quick_note() else {
            return;
        };
        self.harness.ensure_initialized(&mut self.outputs);
        self.harness.send_quick_note(prompt, &mut self.outputs);
        self.overlays
            .notifications_mut()
            .push(MessageKind::Info, "Sent note to Orchestra");
        self.is_stale = true;
    }

    /// Follows an external rename from `from` to `to`, clearing stale diagnostics for the old path.
    fn take_renamed(&mut self, from: &FilePath, to: FilePath) -> Result<()> {
        let is_moved = *from != to;
        let was_shown = self.workspace.shown_path() == Some(from);
        self.workspace.rename(from, to, &mut self.outputs)?;
        if !is_moved {
            return Ok(());
        }
        // The server is told of the new path, and says anew what is wrong with it
        self.diagnostics.forget(from);
        if was_shown {
            if self.overlays.diagnostics_mut().is_some() {
                self.close_overlays();
            }
            self.refresh_diagnostics();
        }
        Ok(())
    }

    /// Shows the file at `path`, which holds `bytes`, and asks for its language.
    fn take_file(
        &mut self,
        path: FilePath,
        name: Box<Path>,
        bytes: &[u8],
        line: Option<usize>,
    ) -> Result<()> {
        let asked_path = name.clone();
        self.close_diagnostics_for_switch(&path);
        let file = Named { path, name };
        self.workspace.show_file(&mut self.scratch, file, bytes)?;
        self.finish_open(&asked_path, line);
        Ok(())
    }

    /// Follows the open file at `path` to what the disk holds now, or says it can't because of
    /// the edits that aren't saved. A file that isn't open is none of the editor's business.
    fn take_changed(&mut self, path: &FilePath, bytes: &[u8]) -> Result<()> {
        let Some(reload) = self.workspace.changed(&mut self.scratch, path, bytes)? else {
            return Ok(());
        };
        let name = self.places.shown(path.as_path());
        let (kind, message) = match reload {
            // The editor's own save, or a touch that changed nothing
            Reload::Same => return Ok(()),
            Reload::Replaced => (MessageKind::Info, format!("reloaded {name}")),
            Reload::Kept => (
                MessageKind::Warning,
                format!("{name} changed on disk, and you have unsaved edits"),
            ),
        };
        self.overlays.notifications_mut().push(kind, &message);
        self.refresh_diagnostics();
        Ok(())
    }

    /// Shows `path` when no file exists on disk, preserving any already-open buffer for it.
    fn take_missing(&mut self, path: FilePath, name: Box<Path>, line: Option<usize>) {
        let asked_path = name.clone();
        self.close_diagnostics_for_switch(&path);
        let file = Named { path, name };
        self.workspace.show_missing(&mut self.scratch, file);
        self.finish_open(&asked_path, line);
    }

    fn close_diagnostics_for_switch(&mut self, next: &FilePath) {
        // The window is of the file shown, so it closes when another takes its place
        if self.workspace.shown_path() != Some(next) && self.overlays.diagnostics_mut().is_some() {
            self.close_overlays();
        }
    }

    fn finish_open(&mut self, name: &Path, line: Option<usize>) {
        let language = self.config.languages.detect(name).cloned();
        if let Some(tag) = self.workspace.set_language(&mut self.scratch, language) {
            self.outputs.push(Output::Language {
                tag,
                path: name.into(),
            });
        }
        if let Some(line) = line {
            self.scratch.go_to_line(line);
        }
        self.refresh_diagnostics();
    }

    /// Keeps what `server` says of the file at `path`, unless it looked at an older version of
    /// the text than the open document has, since a newer list is then on its way.
    fn take_diagnostics(
        &mut self,
        path: &FilePath,
        server: Box<str>,
        version: Option<u64>,
        unit: Unit,
        items: Box<[Diagnostic]>,
    ) {
        if self.workspace.buffer_of(&self.scratch, path).is_some() {
            // Takes the edits made so far, which the new list is placed after
            self.sync_documents();
        }
        let buffer = self.workspace.buffer_of(&self.scratch, path);
        if let (Some(said), Some(buffer)) = (version, buffer)
            && said < buffer.version()
        {
            return;
        }
        self.diagnostics.replace(path, server, unit, items);
        if let Some(buffer) = buffer {
            self.diagnostics.place(path, buffer.rope());
        }
    }

    /// Keeps what the server `key` is doing, and tells of a task it wasn't at before. One that no
    /// longer runs takes what it found wrong with it, and one that failed is an error.
    fn take_server(&mut self, key: &ServerKey, state: ServerState) -> Result<()> {
        if let Some(task) = servers::new_task(self.servers.get(key), &state) {
            let message = format!("{}: {task}", key.name);
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, &message);
        }
        let error = match &state {
            ServerState::Failed { reason } => Some(Error::Server {
                name: key.name.clone(),
                reason: reason.clone(),
            }),
            ServerState::Starting
            | ServerState::Ready
            | ServerState::Busy { .. }
            | ServerState::Untrusted => None,
        };
        let is_running = state.is_running();
        self.servers.insert(key.clone(), state);
        if !is_running {
            let servers = &self.servers;
            self.diagnostics
                .drop_server(&key.name, |path| was_of(servers, key, path));
        }
        error.map_or(Ok(()), Err)
    }

    /// What each language server is doing.
    #[must_use]
    pub fn servers(&self) -> &BTreeMap<ServerKey, ServerState> {
        &self.servers
    }

    /// What the language servers last said is wrong with the files.
    #[must_use]
    pub fn diagnostics(&self) -> &diagnostics::Store {
        &self.diagnostics
    }

    /// Says `error` in a message and undoes what it leaves half done. It is the only place
    /// an error becomes what the user sees, so every failure that isn't a bug ends up here.
    pub(super) fn fail(&mut self, error: &Error) {
        // The grammar isn't coming, so a buffer opened later may ask for it again
        if let Error::Frontend(Failure::Language { tag, .. }) = &error {
            self.workspace.language_failed(tag);
        }
        // What was asked for is answered, though not with what it was asked for
        if let Error::Frontend(Failure::Read { .. }) = error {
            self.reads.answered();
        } else if let Error::Frontend(Failure::Write { .. }) = error {
            self.saves.answered();
        }
        if let Error::Frontend(Failure::Search { id, .. }) = error {
            self.overlays.search_failed(*id);
        }
        // The command isn't running, so there is nothing to show
        if let Error::Frontend(Failure::Shell { id, .. }) = error {
            self.overlays.shell_failed(*id, &mut self.outputs);
        }
        self.overlays
            .notifications_mut()
            .push(error.kind(), &error.describe(&self.places));
    }

    /// Shows what the frontend found for search `id` in the search, if it is still open, and
    /// does what picking asks for when the user already picked.
    fn search_results(&mut self, id: u64, text: &str) {
        self.overlays
            .found(id, text, &mut self.requests, &mut self.outputs);
        self.run_requests();
    }

    /// The newest message on screen, none when there is none.
    #[must_use]
    pub fn message(&self) -> Option<&str> {
        self.overlays.notifications().newest().map(|(_, text)| text)
    }

    /// What the editor told and keeps, on screen or not, the oldest first.
    pub fn messages(&self) -> impl Iterator<Item = (MessageKind, &str)> {
        self.overlays.notifications().history()
    }

    /// Follows `config` from now on. A config that fails leaves the editor as it was, and says
    /// so in a message.
    pub fn set_config(&mut self, config: &Config) {
        if let Err(error) = self.try_set_config(config) {
            self.fail(&error);
        }
        self.check_invariants();
    }

    fn try_set_config(&mut self, config: &Config) -> Result<()> {
        // Validate every key target upfront so a failure leaves the editor completely untouched
        config.keys.check_all_trees()?;
        self.scratch.set_config(config)?;
        self.harness.set_config(config)?;
        self.workspace.apply_settings(&mut self.scratch);
        self.overlays.set_config(config)?;
        self.docs.set_config(config);
        self.reads
            .set_delay(config.animation.loading_delay.duration());
        self.saves
            .set_delay(config.animation.saving_delay.duration());
        self.config.clone_from(config);
        // The config has one tab width, and the file in the preview may have its language's
        self.highlight_preview()?;
        // What is shown of them is the config's to say, so they are marked again
        self.marked = None;
        // The border is read at the draw, so no element knows it changed
        self.is_stale = true;
        self.ask_about_shown_language();
        Ok(())
    }

    /// Asks the frontend about the language of the file shown again, after what it said before
    /// was forgotten with the config it came from.
    fn ask_about_shown_language(&mut self) {
        self.workspace.forget_languages();
        let Some(path) = self.workspace.shown_name().map(Box::<Path>::from) else {
            return;
        };
        let language = self.config.languages.detect(&path).cloned();
        if let Some(tag) = self.workspace.set_language(&mut self.scratch, language) {
            self.outputs.push(Output::Language { tag, path });
        }
    }

    pub fn drain_outputs(&mut self) -> Drain<'_, Output> {
        self.outputs.drain(..)
    }

    #[must_use]
    pub fn scratch(&self) -> &Scratch {
        &self.scratch
    }

    #[must_use]
    pub fn mode(&self) -> Mode {
        self.scratch.mode()
    }

    /// Builds a new frame of the terminal's size, with the cursor where the head is now.
    pub fn frame(&mut self) -> Frame {
        let mut frame = Frame::new(self.area, None);
        self.update_frame(&mut frame);
        frame
    }

    /// Draws the whole editor into `frame`, reusing its cells. What it shows from before is
    /// blanked first. The frame is the caller's, so the next `apply` sends one of its own even
    /// when nothing changed.
    pub fn update_frame(&mut self, frame: &mut Frame) {
        self.update_status_bar();
        self.draw(frame);
        // The frame is the caller's and never sent, so the screen is still owed one
        self.is_stale = true;
    }

    /// Draws what the editor shows into `frame`, which leaves no element dirty.
    fn draw(&mut self, frame: &mut Frame) {
        // First, since it decides whether the scratch shows a box
        self.overlays
            .sync_hover(&mut self.scratch, &mut self.outputs);
        let bounds = Rect::new(0, 0, self.area);
        let mut canvas = Canvas::root(frame, &self.theme);
        canvas.set_border(self.config.border);
        self.status_bar
            .render(self.parts.status_bar, &mut self.layout, &mut canvas);
        if let Some(frame) = self.reads.frame() {
            // The text is as the cover leaves it, until the file is shown
            text::cover(&mut canvas, self.parts.scratch, usize::from(frame));
            self.scratch.mark_drawn();
            self.harness.mark_drawn();
        } else if self.surface == Surface::Harness {
            self.harness.render(&mut canvas);
            self.scratch.mark_drawn();
        } else {
            self.scratch.render(&mut canvas);
            self.harness.render_scratch_sidebars(
                self.parts.scratch,
                self.scratch.left_margin(),
                self.scratch.right_margin(),
                &mut canvas,
            );
        }
        self.reads.mark_drawn();
        self.saves.mark_drawn();
        if !self.overlays.is_open() {
            let active_box = match self.surface {
                Surface::Scratch => self.scratch.text_box(),
                Surface::Harness => self.harness.active_text_box(),
            };
            if let Some(prefix) = active_box.pending_hints(&mut self.pending_hints) {
                key_hints::render(
                    prefix,
                    &self.pending_hints,
                    self.config.keys.leader.0,
                    self.parts.scratch,
                    &mut canvas,
                );
            }
        }
        self.overlays
            .render(bounds, self.parts.scratch, &mut self.scratch, &mut canvas);
        frame.finish_cursor();
        self.check_invariants();
    }

    /// Fits the editor to a new terminal size.
    pub fn resize(&mut self, area: Area) {
        self.fit_to(area);
        self.check_invariants();
    }

    /// Fits the editor to `area` and leaves the checks to the caller, since the editor is out
    /// of date between the inputs of a batch.
    fn fit_to(&mut self, area: Area) {
        self.area = area;
        self.fit_parts();
        self.overlays.notifications_mut().fit(area.cols);
        self.frame_pool.resize(area);
    }

    /// Lays out the screen and gives the scratch its part of it. It is done as soon as the size
    /// is known and not at the draw, so the keys that come before the next draw already act on it.
    fn fit_parts(&mut self) {
        self.parts = Parts::of(&mut self.layout, self.area);
        self.scratch.resize(self.parts.scratch);
        self.harness.resize(self.parts.scratch);
    }

    pub fn set_mode(&mut self, mode: Mode) {
        self.scratch.set_mode(mode);
    }

    #[must_use]
    pub fn is_select(&self) -> bool {
        matches!(self.scratch.mode(), Mode::Select)
    }

    #[must_use]
    pub fn is_insert(&self) -> bool {
        matches!(self.scratch.mode(), Mode::Insert)
    }
}

impl Editor {
    /// Checks the rules every public function has to leave the editor in, and the ones of what
    /// it holds. Debug builds only.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }

        self.scratch.check_invariants();
        self.harness.check_invariants();
        self.docs.check_invariants();
        self.completion.check_invariants();
        self.reads.check_invariants();
        self.saves.check_invariants();
        self.overlays.check_invariants();
        self.workspace.check_invariants();
        self.diagnostics.check_invariants();
        self.status_bar.check_invariants();
        self.server_logs.check_invariants();

        assert_eq!(
            self.parts,
            Parts::of(&mut wend_ui::Layout::new(), self.area),
            "new and resize lay out the screen"
        );
        assert_eq!(
            self.scratch.rect(),
            self.parts.scratch,
            "new and resize give the scratch its part of the screen"
        );
    }
}

#[cfg(test)]
mod fuzz;
#[cfg(test)]
pub(crate) mod testing;

/// Whether what the server `key` said of the file at `path` is nobody else's: a file under the
/// root of a server of the same name that runs deeper is that one's.
fn was_of(servers: &BTreeMap<ServerKey, ServerState>, key: &ServerKey, path: &FilePath) -> bool {
    let path = path.as_path();
    let is_deeper = |(other, state): (&ServerKey, &ServerState)| {
        state.is_running()
            && other != key
            && other.name == key.name
            && other.root.starts_with(&key.root)
            && path.starts_with(&other.root)
    };
    path.starts_with(&key.root) && !servers.iter().any(is_deeper)
}

#[cfg(test)]
mod tests {
    use std::{iter, path::Path};

    use wend_text::TextAction;

    use super::{
        testing::{check, check_modes},
        workspace::testing::hidden_paths,
        *,
    };
    use crate::{
        FilePath,
        config::{Actions, Target},
        diagnostics::{Position, Ranges, Severity},
        input::{
            action::{Action, EditorAction, TextBoxAction},
            key::{Key, KeyCode},
        },
        probe,
    };

    fn press(editor: &mut Editor, keys: &str) {
        for c in keys.chars() {
            let code = match c {
                '\u{1b}' => KeyCode::Esc,
                '\n' => KeyCode::Enter,
                '\u{8}' => KeyCode::Backspace,
                c => KeyCode::Char(c),
            };
            editor.apply(Input::Key(Key::new(code)));
        }
    }

    fn text(editor: &Editor) -> String {
        editor.scratch().buffer().rope().to_string()
    }

    /// Applies `input` and returns the wakes it asked for.
    fn wakes(editor: &mut Editor, input: Input) -> Vec<Duration> {
        editor.apply(input);
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Wake(at) => Some(at),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_wake_is_asked_for_once_and_again_when_it_has_come() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        assert_eq!(wakes(&mut editor, Input::Tick(Duration::ZERO)), []);
        let failed = Input::Message(Message::Failed(Failure::Config {
            reason: "wrong".into(),
        }));
        let first = wakes(&mut editor, failed);
        assert_eq!(first.len(), 1, "the message slides in");
        assert_eq!(
            wakes(&mut editor, Input::Resize(Area::new(80, 24))),
            [],
            "asked for already"
        );

        let next = wakes(&mut editor, Input::Tick(first[0]));

        assert!(next.first().is_some_and(|&next| next > first[0]));
    }

    #[test]
    fn a_busy_server_of_the_file_shown_wakes_the_editor_until_it_is_ready() {
        let config =
            Config::parse("[servers.ra]\ncommand = \"ra\"\n[languages.rust]\nservers = [\"ra\"]\n")
                .unwrap();
        let mut editor = Editor::new(Area::new(80, 24), &config).unwrap();
        let path = FilePath::new(Path::new("/p/a.rs")).unwrap();
        let server = |state| Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new("/p").into(),
            },
            state,
        };
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::default(),
            line: None,
        });
        assert_eq!(wakes(&mut editor, Input::Tick(Duration::ZERO)), []);

        let busy = ServerState::Busy {
            task: "indexing".into(),
            percent: None,
        };
        let first = wakes(&mut editor, server(busy));
        assert_eq!(first.len(), 1, "the spinner has a next frame");
        let next = wakes(&mut editor, Input::Tick(first[0]));
        assert!(next.first().is_some_and(|&next| next > first[0]));

        assert_eq!(wakes(&mut editor, server(ServerState::Ready)), []);
        assert_eq!(wakes(&mut editor, Input::Tick(Duration::from_secs(60))), []);
    }

    #[test]
    fn insert_types_and_esc_leaves() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab\u{8}c\u{1b}");
        assert_eq!(text(&editor), "ac", "backspace deletes the b");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn o_opens_a_line_and_inserts() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "ia\u{1b}ob");
        assert_eq!(text(&editor), "a\nb");
        assert_eq!(editor.mode(), Mode::Insert);
    }

    #[test]
    fn a_new_config_rebinds_keys() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let mut config = Config::default();
        config.keys.normal.insert(
            "<leader>v".parse().unwrap(),
            Actions(Box::new([Action::TextBox(TextBoxAction::Text(
                TextAction::Mode(Mode::Select),
            ))])),
        );
        editor.apply(Input::Config(Box::new(config)));
        press(&mut editor, " v");
        assert_eq!(editor.mode(), Mode::Select, "space is the leader");
    }

    #[test]
    fn a_config_that_collides_leaves_the_keys_as_they_were() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let mut config = Config::default();
        config.keys.normal.insert(
            "g".parse().unwrap(),
            Actions(Box::new([Action::Editor(EditorAction::Quit)])),
        );
        editor.set_config(&config);
        let message = editor.message().expect("g also starts gs, and it is said");
        assert!(
            message.ends_with("is bound as a key and also as the start of a longer combo"),
            "the message has the cause and not only what was being done: {message}"
        );
        press(&mut editor, "gs");
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Quit)),
            "g stayed a prefix"
        );
    }

    #[test]
    fn esc_collapses_the_selection_and_leaves_select() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab cd\u{1b}gsvw\u{1b}d");
        assert_eq!(
            text(&editor),
            "abcd",
            "only the grapheme under the cursor went, not the whole word"
        );
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn changing_mode_keeps_the_selection() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab cd\u{1b}gsvwvd");
        assert_eq!(text(&editor), "cd", "v back to normal didn't drop the word");
    }

    /// Types `typed` in a fresh editor, leaves insert mode and goes to the start of the file.
    fn editor_with(typed: &str) -> Editor {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, &format!("i{typed}\u{1b}gs"));
        editor
    }

    #[test]
    fn a_appends_after_the_cursor_and_i_inserts_before_it() {
        let mut editor = editor_with("ab cd");
        press(&mut editor, "aX\u{1b}");
        assert_eq!(text(&editor), "aXb cd", "a typed after the a");

        let mut editor = editor_with("ab cd");
        press(&mut editor, "liX\u{1b}");
        assert_eq!(text(&editor), "aXb cd", "i typed before the b");
    }

    #[test]
    fn i_and_a_go_to_the_ends_of_the_selection() {
        let mut editor = editor_with("ab cd");
        press(&mut editor, "wiX\u{1b}");
        assert_eq!(
            text(&editor),
            "Xab cd",
            "w selected `ab `, i is at its start"
        );

        let mut editor = editor_with("ab cd");
        press(&mut editor, "waX\u{1b}");
        assert_eq!(text(&editor), "ab Xcd", "and a is just after it");
    }

    #[test]
    fn a_after_the_last_grapheme_of_a_line_stays_before_its_line_break() {
        let mut editor = editor_with("ab\ncd");
        press(&mut editor, "jlaX\u{1b}");
        assert_eq!(
            text(&editor),
            "ab\ncdX",
            "after the last grapheme of the file"
        );

        let mut editor = editor_with("ab\ncd");
        press(&mut editor, "lxaX\u{1b}");
        assert_eq!(
            text(&editor),
            "abX\ncd",
            "the selected row ended in a break, X is in front of it"
        );
    }

    #[test]
    fn capital_i_and_a_go_to_the_ends_of_the_line() {
        let mut editor = editor_with("ab\ncd");
        press(&mut editor, "AX\u{1b}");
        assert_eq!(text(&editor), "abX\ncd");

        let mut editor = editor_with("ab\ncd");
        press(&mut editor, "jlIX\u{1b}");
        assert_eq!(text(&editor), "ab\nXcd");
    }

    #[test]
    fn capital_o_opens_a_line_above_and_inserts() {
        let mut editor = editor_with("ab\ncd");
        press(&mut editor, "jOX\u{1b}");
        assert_eq!(text(&editor), "ab\nX\ncd", "above the second line");

        let mut editor = editor_with("ab");
        press(&mut editor, "OX\u{1b}");
        assert_eq!(text(&editor), "X\nab", "above the first line too");
    }

    #[test]
    fn c_replaces_the_selection() {
        let mut editor = editor_with("ab cd");
        press(&mut editor, "wcX\u{1b}");
        assert_eq!(
            text(&editor),
            "Xcd",
            "w selected `ab `, c deleted it and typed X"
        );
    }

    #[test]
    fn v_toggles_select() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "v");
        assert_eq!(editor.mode(), Mode::Select);
        press(&mut editor, "v");
        assert_eq!(editor.mode(), Mode::Normal);
    }

    #[test]
    fn select_then_delete_removes_the_selection() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab cd\u{1b}gsvwd");
        assert_eq!(
            text(&editor),
            "cd",
            "w selects the first word and the space after it"
        );
    }

    #[test]
    fn x_selects_the_row_the_cursor_is_on() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab\ncd\nef\u{1b}kxd");
        assert_eq!(
            text(&editor),
            "ab\nef",
            "x took the middle row and nothing else"
        );
    }

    #[test]
    fn x_grows_a_selection_over_the_next_row() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab\ncd\nef\u{1b}kxvjxd");
        assert_eq!(
            text(&editor),
            "ab\n",
            "x in select mode joined the next row to the selection"
        );
    }

    #[test]
    fn revert_drops_unsaved_edits() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "iab\u{1b}u");
        assert_eq!(text(&editor), "");
    }

    fn quit_was_asked(editor: &mut Editor) -> bool {
        editor
            .drain_outputs()
            .any(|output| matches!(output, Output::Quit))
    }

    #[test]
    fn the_command_line_quits() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, ":q\n");
        assert!(quit_was_asked(&mut editor));
    }

    #[test]
    fn q_and_s_are_unbound_by_default_and_a_config_can_bind_them() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "qs");
        assert!(!quit_was_asked(&mut editor), "q quits nothing by default");

        let config = Config::parse("[keys.scratch.normal]\nq = \"quit\"\n").unwrap();
        let mut editor = Editor::new(Area::new(80, 24), &config).unwrap();
        press(&mut editor, "q");
        assert!(quit_was_asked(&mut editor), "a config binds it");
    }

    fn diagnostics_of(path: &FilePath, version: Option<u64>, found: usize) -> Input {
        let at = Position { line: 0, column: 0 };
        let diagnostic = Diagnostic {
            start: at,
            end: at,
            severity: Severity::Error,
            message: "m".into(),
            source: None,
            code: None,
        };
        Input::Diagnostics {
            path: path.clone(),
            server: "ra".into(),
            version,
            unit: Unit::Utf8,
            items: vec![diagnostic; found].into(),
        }
    }

    /// An editor with `/a.txt` open and holding `one`, and what says that file changed.
    fn open_a() -> (Editor, FilePath, impl Fn(&FilePath, &[u8]) -> Input) {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: b"one".as_slice().into(),
            line: None,
        });
        let changed = |path: &FilePath, bytes: &[u8]| Input::Changed {
            path: path.clone(),
            bytes: bytes.into(),
        };
        (editor, path, changed)
    }

    fn last_message(editor: &Editor) -> Option<(MessageKind, String)> {
        editor
            .messages()
            .last()
            .map(|(kind, text)| (kind, text.to_owned()))
    }

    #[test]
    fn a_file_changed_on_disk_without_unsaved_edits_is_followed() {
        let (mut editor, path, changed) = open_a();
        editor.apply(changed(&path, b"two"));
        assert_eq!(text(&editor), "two");
        assert!(!editor.scratch.buffer().is_dirty());
        assert_eq!(last_message(&editor).unwrap().0, MessageKind::Info);
    }

    #[test]
    fn a_file_changed_on_disk_under_unsaved_edits_is_left_and_the_user_is_told() {
        let (mut editor, path, changed) = open_a();
        press(&mut editor, "ix\u{1b}");
        editor.apply(changed(&path, b"two"));
        assert_eq!(text(&editor), "xone", "the edits stand");
        assert!(editor.scratch.buffer().is_dirty());
        let (kind, message) = last_message(&editor).unwrap();
        assert_eq!(kind, MessageKind::Warning);
        assert!(message.contains("unsaved"), "{message}");
    }

    #[test]
    fn a_change_that_is_the_text_already_says_nothing() {
        let (mut editor, path, changed) = open_a();
        let told = editor.messages().count();
        let version = editor.scratch.buffer().version();
        editor.apply(changed(&path, b"one"));
        assert_eq!(editor.messages().count(), told, "the editor's own save");
        assert_eq!(
            editor.scratch.buffer().version(),
            version,
            "nothing replaced"
        );

        press(&mut editor, "ix\u{1b}");
        let told = editor.messages().count();
        editor.apply(changed(&path, b"one"));
        assert_eq!(editor.messages().count(), told, "unsaved edits are no news");
    }

    #[test]
    fn a_file_that_is_not_open_is_not_followed() {
        let (mut editor, _, changed) = open_a();
        let other = FilePath::new(Path::new("/b.txt")).unwrap();
        let told = editor.messages().count();
        editor.apply(changed(&other, b"two"));
        assert_eq!(editor.messages().count(), told);
        assert_eq!(text(&editor), "one");
    }

    #[test]
    fn a_hidden_file_that_changed_follows_the_disk_and_stays_hidden() {
        let (mut editor, path, changed) = open_a();
        let second = FilePath::new(Path::new("/b.txt")).unwrap();
        editor.apply(Input::File {
            path: second.clone(),
            name: second.as_path().into(),
            bytes: b"bee".as_slice().into(),
            line: None,
        });
        editor.apply(changed(&path, b"two"));
        assert_eq!(text(&editor), "bee", "b is still shown");
        let buffer = editor.workspace.buffer_of(&editor.scratch, &path).unwrap();
        assert_eq!(buffer.rope().to_string(), "two");
    }

    #[test]
    fn a_change_that_is_not_text_is_an_error_and_leaves_the_file() {
        let (mut editor, path, changed) = open_a();
        editor.apply(changed(&path, &[0xff, 0xfe]));
        assert_eq!(text(&editor), "one");
    }

    #[test]
    fn diagnostics_of_an_older_text_are_dropped_and_of_a_closed_file_kept() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let open = FilePath::new(Path::new("/a.txt")).unwrap();
        let closed = FilePath::new(Path::new("/b.txt")).unwrap();
        let file = |bytes: &[u8]| Input::File {
            path: open.clone(),
            name: open.as_path().into(),
            bytes: bytes.into(),
            line: None,
        };
        editor.apply(file(b"one"));
        editor.apply(file(b"two"));
        let buffer = editor.workspace.buffer_of(&editor.scratch, &open);
        let version = buffer.unwrap().version();
        assert!(version > 0, "the text changed");

        editor.apply(diagnostics_of(&open, Some(version), 1));
        editor.apply(diagnostics_of(&open, Some(version - 1), 3));
        assert_eq!(editor.diagnostics().total().errors, 1, "the older list");
        editor.apply(diagnostics_of(&open, None, 2));
        editor.apply(diagnostics_of(&closed, Some(0), 1));
        assert_eq!(editor.diagnostics().total().errors, 3);
    }

    fn placed(editor: &Editor, path: &FilePath) -> Ranges {
        editor.diagnostics().reports(path)[0].ranges().clone()
    }

    #[test]
    fn diagnostics_are_placed_when_their_file_is_open_and_follow_its_edits() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        let found = |column: u32| Input::Diagnostics {
            path: path.clone(),
            server: "ra".into(),
            version: None,
            unit: Unit::Utf8,
            items: Box::new([Diagnostic {
                start: Position { line: 0, column },
                end: Position {
                    line: 0,
                    column: column + 2,
                },
                severity: Severity::Error,
                message: "m".into(),
                source: None,
                code: None,
            }]),
        };
        let file = |bytes: &[u8]| Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: bytes.into(),
            line: None,
        };
        let key = |c| Input::Key(Key::new(KeyCode::Char(c)));

        editor.apply(found(2));
        assert!(
            matches!(placed(&editor, &path), Ranges::Sent { .. }),
            "not open"
        );
        editor.apply(file(b"abcdef"));
        assert_eq!(
            placed(&editor, &path),
            Ranges::Placed(iter::once(2..4).collect())
        );

        editor.apply(key('i'));
        editor.apply(key('x'));
        assert_eq!(
            placed(&editor, &path),
            Ranges::Placed(iter::once(3..5).collect()),
            "moved"
        );

        // The list is of the text with the key that is in the same batch
        editor.apply_batch(&mut vec![key('y'), found(0)]);
        assert_eq!(
            placed(&editor, &path),
            Ranges::Placed(iter::once(0..2).collect()),
            "not moved again"
        );

        editor.apply(Input::Key(Key::new(KeyCode::Esc)));
        editor.apply(Input::Action(Action::TextBox(TextBoxAction::Text(
            TextAction::Revert,
        ))));
        assert_eq!(placed(&editor, &path), Ranges::Lost);
    }

    #[test]
    fn diagnostics_that_wait_are_placed_when_a_save_names_the_text_for_their_file() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(diagnostics_of(&path, None, 1));
        assert!(
            matches!(placed(&editor, &path), Ranges::Sent { .. }),
            "no file yet"
        );

        editor.apply(Input::Saved {
            path: path.clone(),
            name: path.as_path().into(),
            from: None,
            rope: editor.scratch.buffer().rope().clone(),
        });

        assert!(matches!(placed(&editor, &path), Ranges::Placed(_)), "named");
    }

    /// Applies `input` and hands the frames back. Returns how many cells of the last one are
    /// marked, none when none is drawn.
    fn marked_cells(editor: &mut Editor, input: Input) -> Option<usize> {
        editor.apply(input);
        let mut found = None;
        let outputs: Vec<_> = editor.drain_outputs().collect();
        for output in outputs {
            let Output::Frame(frame) = output else {
                continue;
            };
            let cells = frame
                .iter()
                .filter(|(_, cell)| probe::diagnostic(cell).is_some());
            found = Some(cells.count());
            editor.apply(Input::Drawn(frame));
        }
        found
    }

    #[test]
    fn what_is_wrong_with_the_shown_file_is_drawn_when_it_changes() {
        let mut editor = Editor::new(Area::new(20, 4), &Config::default()).unwrap();
        editor.apply(Input::Theme(Box::new(probe::theme())));
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        let other = FilePath::new(Path::new("/b.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"ab"[..]),
            line: None,
        });
        let mut marked = |input| marked_cells(&mut editor, input);
        marked(Input::Resize(Area::new(20, 4)));

        assert_eq!(
            marked(diagnostics_of(&path, None, 1)),
            Some(1),
            "an empty range"
        );
        assert_eq!(marked(diagnostics_of(&other, None, 1)), None, "not shown");
        assert_eq!(marked(diagnostics_of(&path, None, 0)), Some(0), "cleared");
    }

    #[test]
    fn a_server_that_stops_running_takes_what_it_found_with_it() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let [outer, inner] =
            ["/p/a", "/p/sub/b"].map(|path| FilePath::new(Path::new(path)).unwrap());
        let server = |root: &str, state| Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new(root).into(),
            },
            state,
        };
        editor.apply(server("/p", ServerState::Ready));
        editor.apply(server("/p/sub", ServerState::Ready));
        editor.apply(diagnostics_of(&outer, None, 1));
        editor.apply(diagnostics_of(&inner, None, 1));

        let failed = ServerState::Failed {
            reason: "it exited".into(),
        };
        editor.apply(server("/p", failed));

        assert_eq!(editor.diagnostics().reports(&outer), [], "its file");
        assert_eq!(
            editor.diagnostics().total().errors,
            1,
            "the deeper server still runs"
        );
        assert_eq!(editor.message(), Some("language server ra: it exited"));
        assert_eq!(editor.servers().len(), 2, "the failed one is still listed");

        editor.apply(server("/p/sub", ServerState::Untrusted));
        assert_eq!(editor.diagnostics().total().errors, 0);
    }

    #[test]
    fn each_task_of_a_server_is_told_once() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let mut say = |state| {
            editor.apply(Input::Server {
                key: ServerKey {
                    name: "ra".into(),
                    root: Path::new("/p").into(),
                },
                state,
            });
            let told: Vec<_> = editor.messages().map(|(_, text)| text.to_owned()).collect();
            told
        };
        let busy = |task: &str, percent| ServerState::Busy {
            task: task.into(),
            percent,
        };

        assert_eq!(say(ServerState::Starting), [""; 0], "no task yet");
        assert_eq!(say(busy("indexing", None)), ["ra: indexing"]);
        assert_eq!(
            say(busy("indexing", Some(40))),
            ["ra: indexing"],
            "only further along"
        );
        assert_eq!(
            say(busy("checking", Some(5))),
            ["ra: indexing", "ra: checking"]
        );
        assert_eq!(
            say(ServerState::Ready),
            ["ra: indexing", "ra: checking"],
            "done with all of them"
        );
    }

    #[test]
    fn a_renamed_file_loses_what_was_said_of_the_old_path() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let from = FilePath::new(Path::new("/a.txt")).unwrap();
        let to = FilePath::new(Path::new("/b.txt")).unwrap();
        editor.apply(diagnostics_of(&from, None, 1));

        editor.apply(Input::Renamed {
            from: from.clone(),
            to: from.clone(),
        });
        assert_eq!(editor.diagnostics().total().errors, 1, "it didn't move");
        editor.apply(Input::Renamed {
            from: from.clone(),
            to,
        });
        assert_eq!(editor.diagnostics().reports(&from), []);
    }

    #[test]
    fn a_file_opens_and_then_updates() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        let file = |bytes: &[u8]| Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: bytes.into(),
            line: None,
        };

        editor.apply(file(b"abc"));
        assert_eq!(text(&editor), "abc");
        assert_eq!(editor.workspace.shown_path(), Some(&path));

        editor.apply(file(b"xyz"));
        assert_eq!(
            text(&editor),
            "xyz",
            "the same path updates the shown buffer"
        );
        assert!(
            hidden_paths(&editor.workspace).iter().all(Option::is_none),
            "only the empty buffer the editor started with, no second copy of the file"
        );
    }

    /// Takes the outputs and returns the frames among them.
    fn frames(editor: &mut Editor) -> Vec<Frame> {
        editor
            .drain_outputs()
            .filter_map(|output| {
                if let Output::Frame(frame) = output {
                    Some(frame)
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn a_drawn_frame_alone_draws_nothing() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        press(&mut editor, "i");
        let mut sent = frames(&mut editor);
        assert_eq!(sent.len(), 1);

        editor.apply(Input::Drawn(sent.remove(0)));
        assert!(
            frames(&mut editor).is_empty(),
            "nothing changed, so no redraw loop"
        );
    }

    #[test]
    fn inputs_while_every_frame_is_out_share_one_frame() {
        let mut editor = Editor::new(Area::new(80, 24), &Config::default()).unwrap();
        // One key for each frame, the first of them entering insert mode
        press(&mut editor, "i");
        press(&mut editor, &"a".repeat(FRAME_COUNT - 1));
        let drawing = frames(&mut editor);
        assert_eq!(drawing.len(), FRAME_COUNT, "every frame is out");

        press(&mut editor, "bcd");
        assert!(
            frames(&mut editor).is_empty(),
            "no spare frame to draw into"
        );

        for frame in drawing {
            editor.apply(Input::Drawn(frame));
        }
        let sent = frames(&mut editor);
        assert_eq!(sent.len(), 1, "the three keys show up in one frame");
        assert!(
            sent[0]
                .iter()
                .any(|(_, cell)| cell.grapheme.as_str() == "d"),
            "the frame has the latest text"
        );
    }

    #[test]
    fn shift_n_selects_the_previous_match_and_wraps() {
        check("#[a|]#b ab ab", "/ab<enter>N", "ab ab #[|ab]#");
        check("#[a|]#b ab ab", "/ab<enter>NN", "ab #[|ab]# ab");
    }

    #[test]
    fn shift_n_extends_the_selection_in_select_mode() {
        check_modes(
            (Mode::Normal, "x1 x2 #[x|]#3"),
            "/x<enter>vN",
            (Mode::Select, "x1 #[|x2 x]#3"),
        );
    }

    #[test]
    fn p_is_left_unbound() {
        let trees = Config::default().keys.trees(Target::Scratch).unwrap();
        let paste = [Key::new(KeyCode::Char('p'))];

        assert!(trees.normal.get(&paste).is_none());
        assert!(trees.select.get(&paste).is_none());
    }
}
