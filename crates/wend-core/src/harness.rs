//! The agent harness surface (`Surface::Harness`), built directly on `wend-core`'s `TextBox`,
//! `Canvas`, `Theme`, and `wend-ui`'s `Layout`.
//!
//! Centered 100-column chat + modal `prompt` `TextBox` layout (matching `Scratch`), flanked on
//! wide terminals by the docked `Progress` sidebar on the left and the docked `Inbox` sidebar on
//! the right.

use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write as _,
    iter,
    num::NonZeroU16,
    time::Duration,
};

use az::SaturatingAs;
use wend_harness::{
    Event as HarnessEvent, InboxItem, InboxStatus, ModelGroup, ModelOverrides, OrchestraFlow,
    ProjectRecord, RunId, RunnerUsage, TaskRecord, TaskStatus, Usage,
};
use wend_term::{
    canvas::{Canvas, Element},
    cover as spinner,
    frame::{Area, Rect},
    theme::{Look, Tag},
    units,
};
use wend_text::{Mode, TextAction, buffer::Buffer};
use wend_ui::{Align, Animator, Fixed, Id, Layout, Size, Spec};
use wend_widgets::{outline, text};

use crate::{
    config::{Config, Target},
    input::{
        HarnessInput,
        action::{Action, EditorAction, TextBoxAction},
        key::{Key, KeyCode},
    },
    markdown,
    output::{HarnessOutput, Output},
    overlay::{
        FlowChoice, ProgressStats,
        widgets::{Side, SidePanel},
    },
    text_box,
    text_box::{StyledText, TextBox},
};

const ROOT: Id = Id::new(100);
const MAIN: Id = Id::new(105);
const OUTPUT: Id = Id::new(101);
const PROMPT: Id = Id::new(102);
const SPINNER: Id = Id::new(103);
const OWNER: Id = Id::new(104);

const MAX_HARNESS_WIDTH: u16 = 100;
const MAX_PROMPT_ROWS: u16 = 5;
/// Maximum consecutive tool calls shown in full before collapsing older ones into `+N earlier`.
const MAX_VISIBLE_TOOLS: usize = 5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FocusPane {
    Prompt,
    Output,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScrollMode {
    Follow,
    Manual,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ToolStatus {
    Running,
    Done,
    Failed(Box<str>),
}

#[derive(Debug, Clone)]
struct ToolEntry {
    id: Box<str>,
    label: Box<str>,
    status: ToolStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NoticeKind {
    Info,
    Error,
}

#[derive(Debug, Clone)]
enum ChatEntry {
    User {
        text: Box<str>,
        flow: OrchestraFlow,
        is_note: bool,
    },
    Assistant(String),
    Tools(Vec<ToolEntry>),
    Notice {
        kind: NoticeKind,
        text: Box<str>,
    },
}

/// The main harness surface inside `Editor`, shown when `Surface::Harness` is active.
///
/// Invariants:
/// - `output` is always read-only and never in insert mode.
/// - `animator.is_moving()` matches `is_working()`.
#[derive(Debug)]
pub(crate) struct HarnessSurface {
    area: Rect,
    layout: Layout,
    main_box: Rect,
    output_box: Rect,
    prompt_box: Rect,
    output: TextBox,
    prompt: TextBox,
    entries: Vec<ChatEntry>,
    styled_scratch: StyledText,
    text_scratch: String,
    focus: FocusPane,
    scroll: ScrollMode,
    flow: OrchestraFlow,
    project: Option<ProjectRecord>,
    branch: Option<Box<str>>,
    runner: Box<str>,
    models: BTreeMap<Box<str>, Box<[ModelGroup]>>,
    tasks: Box<[TaskRecord]>,
    inbox: Box<[InboxItem]>,
    seen_open_inbox: Option<HashSet<Box<str>>>,
    pending_question: Option<Box<str>>,
    active_runs: usize,
    active_subagents: usize,
    active_tool: Option<Box<str>>,
    active_session: Option<Box<str>>,
    last_usage: Option<Usage>,
    pending_submit: bool,
    animator: Animator,
    is_dirty: bool,
    initialized: bool,
}

impl HarnessSurface {
    pub(crate) fn new(area: Rect, config: &Config) -> text_box::Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut output = TextBox::new(empty, config, Target::Scratch)?;
        output.text_mut().set_read_only(true);
        output.set_searchable(true);

        let mut prompt = TextBox::new(empty, config, Target::Scratch)?;
        prompt.text_mut().set_growable();
        let mut animator = Animator::new();
        animator.own(SPINNER, OWNER);
        let mut surface = Self {
            area,
            layout: Layout::new(),
            main_box: empty,
            output_box: empty,
            prompt_box: empty,
            output,
            prompt,
            entries: Vec::new(),
            styled_scratch: StyledText::new(),
            text_scratch: String::new(),
            focus: FocusPane::Prompt,
            scroll: ScrollMode::Follow,
            flow: OrchestraFlow::Ideas,
            project: None,
            branch: None,
            runner: config.harness.runner.clone(),
            models: BTreeMap::new(),
            tasks: Box::default(),
            inbox: Box::default(),
            seen_open_inbox: None,
            pending_question: None,
            active_runs: 0,
            active_subagents: 0,
            active_tool: None,
            active_session: None,
            last_usage: None,
            pending_submit: false,
            animator,
            is_dirty: true,
            initialized: false,
        };
        surface.rebuild_output();
        surface.resize(area);
        surface.check_invariants();
        Ok(surface)
    }

    /// Requests initial store state from the frontend the first time Harness is opened.
    pub(crate) fn ensure_initialized(&mut self, outputs: &mut Vec<Output>) {
        if !self.initialized {
            self.initialized = true;
            outputs.push(Output::Harness(HarnessOutput::Init));
        }
    }

    pub(crate) fn is_dirty(&self) -> bool {
        self.is_dirty
            || self.animator.is_dirty(OWNER)
            || self.output.is_dirty()
            || self.prompt.is_dirty()
    }

    /// Whether the harness's background indicators (spinner / sidebar / status bar) changed while
    /// `Surface::Scratch` is active.
    pub(crate) fn is_background_dirty(&self) -> bool {
        self.is_dirty || self.animator.is_dirty(OWNER)
    }

    /// Marks the surface's background indicators as drawn when another cover took the frame.
    pub(crate) fn mark_drawn(&mut self) {
        self.is_dirty = false;
        self.animator.clear_dirty();
    }

    pub(crate) fn tick(&mut self, now: Duration) {
        let before = self.spinner_frame();
        self.animator.step(now, Fixed::ONE);
        if self.is_working() && self.spinner_frame() != before {
            self.rebuild_output();
        }
        self.check_invariants();
    }

    pub(crate) fn next_wake(&self) -> Option<Duration> {
        self.animator.next_wake()
    }

    pub(crate) fn is_working(&self) -> bool {
        self.pending_submit || self.active_runs > 0
    }

    pub(crate) fn progress_stats(&self) -> ProgressStats {
        let worktrees_in_use = self.project.as_ref().map_or(0, |project| {
            project
                .worktrees
                .iter()
                .filter(|worktree| worktree.bound_task.is_some())
                .count()
        });
        ProgressStats {
            active_runs: self.active_runs.max(usize::from(self.pending_submit)),
            active_subagents: self.active_subagents,
            worktrees_in_use,
            context_percent: self.last_usage.and_then(Usage::context_percent),
        }
    }

    pub(crate) fn open_inbox_count(&self) -> usize {
        self.inbox
            .iter()
            .filter(|item| item.status == InboxStatus::Open)
            .count()
    }

    /// Replaces the contents of `out` with a compact summary for the `StatusBar` while editing in
    /// `Scratch`, returning `true` if anything was written.
    pub(crate) fn write_status_note(&self, out: &mut String) -> bool {
        out.clear();
        if self.is_working() {
            let spin = self.spinner_frame();
            let runs = self.active_runs.max(1);
            if self.active_subagents > 0 {
                let _ = write!(out, "{spin} {runs} run · {} sub", self.active_subagents);
            } else {
                let _ = write!(out, "{spin} {runs} run");
            }
            return true;
        }
        let open_inbox = self.open_inbox_count();
        if open_inbox > 0 {
            let _ = write!(out, "inbox:{open_inbox}");
            return true;
        }
        false
    }

    /// Renders docked `Progress` (left) and `Inbox` (right) sidebars in the spare margins of
    /// `Scratch`. `Progress` shows when there is active work or a task, and `Inbox` always shows,
    /// saying so when it has no open question.
    pub(crate) fn render_scratch_sidebars(
        &mut self,
        scratch_area: Rect,
        left_margin: u16,
        right_margin: u16,
        canvas: &mut Canvas<'_>,
    ) {
        self.is_dirty = false;
        self.animator.clear_dirty();
        self.render_progress_sidebar(scratch_area, left_margin, false, canvas);
        self.render_inbox_sidebar(scratch_area, right_margin, true, canvas);
    }

    fn render_progress_sidebar(
        &mut self,
        area: Rect,
        left_margin: u16,
        always_show: bool,
        canvas: &mut Canvas<'_>,
    ) {
        if !always_show && !self.is_working() && self.tasks.is_empty() {
            return;
        }
        let panel = SidePanel::new(Side::Left, "Progress", Tag::Info, Some("<leader>p"));
        let Some(content) = panel.draw(area, left_margin, canvas) else {
            return;
        };
        let mut line = 0u16;
        self.text_scratch.clear();
        if self.is_working() {
            let _ = write!(
                self.text_scratch,
                "{} {}",
                self.spinner_frame(),
                self.runner
            );
        } else {
            let _ = write!(self.text_scratch, "● {}", self.runner);
        }
        if let Some(percent) = self.last_usage.and_then(Usage::context_percent) {
            let _ = write!(self.text_scratch, " · {percent}%");
        }
        let status_color = if self.is_working() {
            Tag::Info
        } else {
            Tag::DiffAdded
        };
        let _ = text::write(
            canvas,
            content,
            line,
            0,
            &self.text_scratch,
            Look::from(status_color),
        );
        line += 1;

        let stats = self.progress_stats();
        let has_activity =
            stats.active_runs > 0 || stats.active_subagents > 0 || stats.worktrees_in_use > 0;
        if line < content.area.rows && has_activity {
            self.text_scratch.clear();
            let mut sep = "";
            if stats.active_runs > 0 {
                let _ = write!(self.text_scratch, "{sep}{} run", stats.active_runs);
                sep = " · ";
            }
            if stats.active_subagents > 0 {
                let _ = write!(self.text_scratch, "{sep}{} sub", stats.active_subagents);
                sep = " · ";
            }
            if stats.worktrees_in_use > 0 {
                let _ = write!(self.text_scratch, "{sep}{} wt", stats.worktrees_in_use);
            }
            let _ = text::write(
                canvas,
                content,
                line,
                0,
                &self.text_scratch,
                Look::from(Tag::LineNumber),
            );
            line += 1;
        }
        if line < content.area.rows {
            self.text_scratch.clear();
            self.text_scratch
                .extend(iter::repeat_n('─', usize::from(content.area.cols)));
            let _ = text::write(
                canvas,
                content,
                line,
                0,
                &self.text_scratch,
                Look::from(Tag::Border),
            );
            line += 1;
        }
        self.draw_sidebar_tasks(content, line, canvas);
    }

    /// Renders a docked Inbox window filling all spare columns on the **right** margin when
    /// wide enough.
    fn render_inbox_sidebar(
        &mut self,
        area: Rect,
        right_margin: u16,
        always_show: bool,
        canvas: &mut Canvas<'_>,
    ) {
        let open_count = self.open_inbox_count();
        if !always_show && open_count == 0 {
            return;
        }
        let header_color = if open_count > 0 {
            Tag::Warning
        } else {
            Tag::Info
        };
        let title = if open_count > 0 {
            format!("Inbox ({open_count})")
        } else {
            String::from("Inbox")
        };
        let panel = SidePanel::new(Side::Right, &title, header_color, Some("<leader>i"));
        let Some(content) = panel.draw(area, right_margin, canvas) else {
            return;
        };
        let body_rows = content.area.rows;
        if open_count == 0 {
            self.draw_inbox_sidebar_empty(content, body_rows, canvas);
        } else {
            self.draw_inbox_sidebar_open(content, body_rows, canvas);
        }
    }

    fn draw_inbox_sidebar_empty(&mut self, content: Rect, body_rows: u16, canvas: &mut Canvas<'_>) {
        let _ = text::write(
            canvas,
            content,
            0,
            0,
            "No open questions",
            Look::from(Tag::LineNumber),
        );
        let mut line = 1u16;
        let has_answered = self
            .inbox
            .iter()
            .any(|item| item.status == InboxStatus::Answered);
        if !has_answered || line + 1 >= body_rows {
            return;
        }
        self.text_scratch.clear();
        self.text_scratch
            .extend(iter::repeat_n('─', usize::from(content.area.cols)));
        let _ = text::write(
            canvas,
            content,
            line,
            0,
            &self.text_scratch,
            Look::from(Tag::Border),
        );
        line += 1;
        for item in self
            .inbox
            .iter()
            .filter(|item| item.status == InboxStatus::Answered)
            .take(usize::from(body_rows.saturating_sub(line)))
        {
            let _ = text::write(canvas, content, line, 0, "✓", Look::from(Tag::DiffAdded));
            let _ = text::write(
                canvas,
                content,
                line,
                2,
                item.summary(),
                Look::from(Tag::LineNumber),
            );
            line += 1;
        }
    }

    fn draw_inbox_sidebar_open(&mut self, content: Rect, body_rows: u16, canvas: &mut Canvas<'_>) {
        let mut line = 0u16;
        for index in 0..self.inbox.len() {
            if line >= body_rows {
                break;
            }
            if self.inbox[index].status != InboxStatus::Open {
                continue;
            }
            let _ = text::write(canvas, content, line, 0, "●", Look::from(Tag::Warning));
            self.text_scratch.clear();
            let option_count = self.inbox[index].options.len();
            if option_count == 0 {
                let _ = write!(self.text_scratch, "{}", self.inbox[index].from);
            } else {
                let _ = write!(
                    self.text_scratch,
                    "{} [{option_count}]",
                    self.inbox[index].from
                );
            }
            let _ = text::write(
                canvas,
                content,
                line,
                2,
                &self.text_scratch,
                Look::from(Tag::Info),
            );
            line += 1;
            if line < body_rows {
                let _ = text::write(
                    canvas,
                    content,
                    line,
                    2,
                    self.inbox[index].summary(),
                    Look::from(Tag::Plain),
                );
                line += 1;
            }
            line = line.saturating_add(1);
        }
    }

    fn draw_sidebar_tasks(&self, content: Rect, mut line: u16, canvas: &mut Canvas<'_>) {
        if self.tasks.is_empty() && line < content.area.rows {
            let _ = text::write(
                canvas,
                content,
                line,
                0,
                "No tasks",
                Look::from(Tag::LineNumber),
            );
            return;
        }
        for task in self
            .tasks
            .iter()
            .take(usize::from(content.area.rows.saturating_sub(line)))
        {
            let (dot, color) = match task.status {
                TaskStatus::Running => ("●", Tag::Info),
                TaskStatus::Done | TaskStatus::Approved => ("✓", Tag::DiffAdded),
                TaskStatus::NeedsSplit => ("!", Tag::Error),
                TaskStatus::InReview => ("◐", Tag::Warning),
                TaskStatus::Ready | TaskStatus::Draft => ("○", Tag::LineNumber),
            };
            let _ = text::write(canvas, content, line, 0, dot, Look::from(color));
            let _ = text::write(canvas, content, line, 2, &task.id, Look::from(Tag::Plain));
            line += 1;
        }
    }

    pub(crate) fn cancel_pending(&mut self) {
        self.pending_submit = false;
        self.active_tool = None;
        self.sync_spinner();
        self.is_dirty = true;
        self.check_invariants();
    }

    pub(crate) fn active_text_box(&self) -> &TextBox {
        match self.focus {
            FocusPane::Prompt => &self.prompt,
            FocusPane::Output => &self.output,
        }
    }

    /// Sends a formatted quick-note prompt to the Orchestra from anywhere in the editor.
    pub(crate) fn send_quick_note(&mut self, prompt_text: Box<str>, outputs: &mut Vec<Output>) {
        self.scroll = ScrollMode::Follow;
        self.pending_submit = true;
        self.sync_spinner();
        self.is_dirty = true;
        self.entries.push(ChatEntry::User {
            text: prompt_text.clone(),
            flow: self.flow,
            is_note: true,
        });
        self.rebuild_output();
        outputs.push(Output::Harness(HarnessOutput::SendPrompt {
            flow: self.flow,
            prompt: prompt_text,
            resume: self.active_session.clone(),
        }));
        self.check_invariants();
    }

    pub(crate) fn mode(&self) -> Mode {
        match self.focus {
            FocusPane::Prompt => self.prompt.text().mode(),
            FocusPane::Output => self.output.text().mode(),
        }
    }

    pub(crate) fn active_runner(&self) -> &str {
        &self.runner
    }

    pub(crate) fn models_for(&self, runner: &str) -> &[ModelGroup] {
        self.models.get(runner).map_or(&[], |groups| groups)
    }

    pub(crate) fn flow(&self) -> OrchestraFlow {
        self.flow
    }

    pub(crate) fn tasks(&self) -> &[TaskRecord] {
        &self.tasks
    }

    pub(crate) fn inbox(&self) -> &[InboxItem] {
        &self.inbox
    }

    /// Takes the ID of a newly arrived open inbox question so `Editor` can auto-popup the
    /// question overlay when `Surface::Harness` is active.
    pub(crate) fn take_pending_question(&mut self) -> Option<Box<str>> {
        self.pending_question.take()
    }

    pub(crate) fn model_overrides(&self) -> ModelOverrides {
        self.project
            .as_ref()
            .map(|project| project.model_overrides.clone())
            .unwrap_or_default()
    }

    pub(crate) fn runner_usage(&self) -> BTreeMap<Box<str>, RunnerUsage> {
        self.project
            .as_ref()
            .map(|project| project.runner_usage.clone())
            .unwrap_or_default()
    }

    pub(crate) fn set_config(&mut self, config: &Config) -> text_box::Result<()> {
        let result = self
            .output
            .set_config(config)
            .and_then(|()| self.prompt.set_config(config));
        self.check_invariants();
        result
    }

    pub(crate) fn resize(&mut self, area: Rect) {
        self.area = area;
        self.solve_layout();
        self.output.text_mut().resize(inner(self.output_box));
        self.prompt.text_mut().resize(inner(self.prompt_box));
        self.check_invariants();
    }

    /// Applies the user's choice from `FlowOverlay`.
    pub(crate) fn apply_flow_choice(&mut self, choice: FlowChoice, outputs: &mut Vec<Output>) {
        match choice {
            FlowChoice::SetFlow(flow) => {
                self.flow = flow;
                self.focus = FocusPane::Prompt;
                self.prompt.text_mut().set_mode(Mode::Insert);
            }
            FlowChoice::CircleBack => {
                self.flow = OrchestraFlow::CircleBack;
                self.active_session = None;
                self.pending_submit = true;
                self.sync_spinner();
                self.is_dirty = true;
                self.entries.push(ChatEntry::Notice {
                    kind: NoticeKind::Info,
                    text: "Circle Back — synthesizing project learnings...".into(),
                });
                self.rebuild_output();
                outputs.push(Output::Harness(HarnessOutput::SendPrompt {
                    flow: OrchestraFlow::CircleBack,
                    prompt: "Synthesize all current project learnings (vision, wisdom, recurring feedback) into a clear summary for review.".into(),
                    resume: None,
                }));
            }
            FlowChoice::NewSession => {
                self.active_session = None;
                self.active_tool = None;
                self.pending_submit = false;
                self.sync_spinner();
                self.is_dirty = true;
                self.entries.push(ChatEntry::Notice {
                    kind: NoticeKind::Info,
                    text: "Started a fresh Orchestra session.".into(),
                });
                self.rebuild_output();
                outputs.push(Output::Harness(HarnessOutput::NewSession));
                self.focus = FocusPane::Prompt;
            }
        }
        self.check_invariants();
    }

    /// Applies an event or state update from the frontend's harness worker.
    pub(crate) fn apply_input(&mut self, input: HarnessInput) {
        match input {
            HarnessInput::State(state) => {
                self.project = Some(state.project);
                self.branch = state.branch;
                self.runner = state.runner;
                self.tasks = state.tasks;
                self.record_inbox_updates(&state.inbox);
                self.inbox = state.inbox;
                self.is_dirty = true;
            }
            HarnessInput::Event {
                run,
                is_orchestra,
                event,
            } => {
                if is_orchestra {
                    let _ = self.apply_harness_event(run, event);
                }
            }
            HarnessInput::Activity {
                active_runs,
                active_subagents,
            } => {
                self.active_runs = active_runs;
                self.active_subagents = active_subagents;
                if active_runs > 0 {
                    self.pending_submit = false;
                } else {
                    self.active_tool = None;
                }
                self.sync_spinner();
                self.is_dirty = true;
            }
            HarnessInput::TaskPreview { .. } => {}
            HarnessInput::Models { runner, groups } => {
                self.models.insert(runner, groups);
                self.is_dirty = true;
            }
            HarnessInput::Error(why) => {
                self.pending_submit = false;
                self.active_tool = None;
                self.sync_spinner();
                self.is_dirty = true;
                self.entries.push(ChatEntry::Notice {
                    kind: NoticeKind::Error,
                    text: why,
                });
                self.rebuild_output();
            }
        }
        self.check_invariants();
    }

    /// Handles a key press while `Surface::Harness` is active and no overlay is open.
    pub(crate) fn key_press(
        &mut self,
        key: Key,
        requests: &mut Vec<Action>,
        outputs: &mut Vec<Output>,
    ) {
        if self.focus == FocusPane::Prompt && self.prompt.text().mode() == Mode::Insert {
            self.prompt.key_press(key, requests);
            let mut insert_newline = false;
            let mut insert_tab = false;
            requests.retain(|action| match action {
                Action::Editor(EditorAction::CompleteAcceptOrNewline) => {
                    insert_newline = true;
                    false
                }
                Action::Editor(EditorAction::CompleteNextOrTab) => {
                    insert_tab = true;
                    false
                }
                _ => true,
            });
            if insert_newline {
                self.prompt
                    .perform(TextBoxAction::Text(TextAction::Insert('\n')));
            }
            if insert_tab {
                self.prompt
                    .perform(TextBoxAction::Text(TextAction::Insert('\t')));
            }
            self.sync_prompt_height();
            self.check_invariants();
            return;
        }
        if key.code == KeyCode::Tab && !key.modifiers.control && !key.modifiers.alt {
            self.focus = match self.focus {
                FocusPane::Prompt => FocusPane::Output,
                FocusPane::Output => FocusPane::Prompt,
            };
            self.is_dirty = true;
            self.check_invariants();
            return;
        }
        match self.focus {
            FocusPane::Prompt => {
                let _ = self.prompt_normal_key(key, requests, outputs);
                self.sync_prompt_height();
            }
            FocusPane::Output => {
                if key == Key::new(KeyCode::Char('i'))
                    && self.output.text().mode() == Mode::Normal
                    && !self.output.is_combo_pending()
                {
                    self.focus = FocusPane::Prompt;
                    self.prompt.text_mut().set_mode(Mode::Insert);
                    self.is_dirty = true;
                    self.check_invariants();
                    return;
                }
                self.output.key_press(key, requests);
                if self.output.text().mode() == Mode::Insert {
                    self.output.text_mut().set_mode(Mode::Normal);
                }
                self.update_follow_state();
            }
        }
        self.check_invariants();
    }

    pub(crate) fn render(&mut self, canvas: &mut Canvas<'_>) {
        self.is_dirty = false;
        self.animator.clear_dirty();
        self.draw_output(canvas);
        self.draw_prompt(canvas);
        let left_margin = self.main_box.col.saturating_sub(self.area.col);
        let right_margin = (self.area.col + self.area.area.cols)
            .saturating_sub(self.main_box.col + self.main_box.area.cols);
        self.render_progress_sidebar(self.area, left_margin, true, canvas);
        self.render_inbox_sidebar(self.area, right_margin, true, canvas);
    }

    fn record_inbox_updates(&mut self, incoming: &[InboxItem]) {
        let open_ids: HashSet<Box<str>> = incoming
            .iter()
            .filter(|item| item.status == InboxStatus::Open)
            .map(|item| item.id.clone())
            .collect();
        let Some(seen) = &mut self.seen_open_inbox else {
            self.seen_open_inbox = Some(open_ids);
            return;
        };
        seen.retain(|id| open_ids.contains(id));
        for item in incoming
            .iter()
            .filter(|item| item.status == InboxStatus::Open)
        {
            if seen.insert(item.id.clone()) && self.pending_question.is_none() {
                self.pending_question = Some(item.id.clone());
            }
        }
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.output.check_invariants();
        self.prompt.check_invariants();
        assert!(
            self.output.text().is_read_only(),
            "harness output is read-only"
        );
        assert!(
            self.output.text().mode() != Mode::Insert,
            "harness output never enters insert mode"
        );
        assert_eq!(
            self.animator.is_moving(),
            self.is_working(),
            "spinner animation matches working state"
        );
    }

    fn prompt_normal_key(
        &mut self,
        key: Key,
        requests: &mut Vec<Action>,
        outputs: &mut Vec<Output>,
    ) -> bool {
        if key.code == KeyCode::Enter {
            return self.submit_prompt(outputs);
        }
        self.prompt.key_press(key, requests);
        false
    }

    fn submit_prompt(&mut self, outputs: &mut Vec<Output>) -> bool {
        let raw = self.prompt.text().buffer().rope().to_string();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return false;
        }
        let prompt_text: Box<str> = trimmed.into();
        drop(self.prompt.open_buffer(Buffer::new()));
        self.prompt.text_mut().set_mode(Mode::Normal);

        self.scroll = ScrollMode::Follow;
        self.pending_submit = true;
        self.sync_spinner();
        self.is_dirty = true;
        self.entries.push(ChatEntry::User {
            text: prompt_text.clone(),
            flow: self.flow,
            is_note: false,
        });
        self.rebuild_output();
        outputs.push(Output::Harness(HarnessOutput::SendPrompt {
            flow: self.flow,
            prompt: prompt_text,
            resume: self.active_session.clone(),
        }));
        true
    }

    fn apply_harness_event(&mut self, _run: RunId, event: HarnessEvent) -> bool {
        match event {
            HarnessEvent::Started { session } => {
                self.active_session = Some(session);
                false
            }
            HarnessEvent::Text(chunk) => {
                self.active_tool = None;
                if let Some(ChatEntry::Assistant(existing)) = self.entries.last_mut() {
                    existing.push_str(&chunk);
                } else {
                    self.entries.push(ChatEntry::Assistant(chunk.into()));
                }
                self.rebuild_output();
                true
            }
            HarnessEvent::Tool { id, name, .. } => {
                let summary: Box<str> = compact_tool_label(&name).into();
                self.active_tool = Some(summary.clone());
                let entry = ToolEntry {
                    id,
                    label: summary,
                    status: ToolStatus::Running,
                };
                if let Some(ChatEntry::Tools(group)) = self.entries.last_mut() {
                    group.push(entry);
                } else {
                    self.entries.push(ChatEntry::Tools(vec![entry]));
                }
                self.rebuild_output();
                true
            }
            HarnessEvent::ToolResult {
                id,
                is_error,
                output,
            } => {
                self.active_tool = None;
                let status = tool_result_status(is_error, &output);
                self.finish_tool(&id, status);
                self.rebuild_output();
                true
            }
            HarnessEvent::Finished { .. } => {
                self.pending_submit = false;
                self.active_tool = None;
                self.finish_all_running_tools();
                self.sync_spinner();
                self.is_dirty = true;
                self.rebuild_output();
                true
            }
            HarnessEvent::Failed(why) => {
                self.pending_submit = false;
                self.active_tool = None;
                self.finish_all_running_tools();
                self.sync_spinner();
                self.is_dirty = true;
                self.entries.push(ChatEntry::Notice {
                    kind: NoticeKind::Error,
                    text: why,
                });
                self.rebuild_output();
                true
            }
            HarnessEvent::Usage(usage) => {
                self.last_usage = Some(usage);
                self.is_dirty = true;
                false
            }
            HarnessEvent::Thinking(_)
            | HarnessEvent::Subagent { .. }
            | HarnessEvent::NeedsInput(_) => false,
        }
    }

    fn finish_tool(&mut self, id: &str, status: ToolStatus) {
        for entry in self.entries.iter_mut().rev() {
            if let ChatEntry::Tools(group) = entry
                && let Some(tool) = group.iter_mut().rev().find(|tool| &*tool.id == id)
            {
                tool.status = status;
                return;
            }
        }
    }

    fn finish_all_running_tools(&mut self) {
        for entry in &mut self.entries {
            let ChatEntry::Tools(group) = entry else {
                continue;
            };
            group
                .iter_mut()
                .filter(|tool| tool.status == ToolStatus::Running)
                .for_each(|tool| tool.status = ToolStatus::Done);
        }
    }

    fn has_running_tool(&self) -> bool {
        self.entries.iter().any(|entry| {
            matches!(entry, ChatEntry::Tools(group) if group.iter().any(|tool| tool.status == ToolStatus::Running))
        })
    }

    fn rebuild_output(&mut self) {
        let prev_line = self.output.text().head_line();
        self.styled_scratch.clear();
        let spin = self.spinner_frame();
        let working = self.is_working() && !self.has_running_tool();
        render_transcript(&self.entries, spin, working, &mut self.styled_scratch);
        self.styled_scratch.apply(&mut self.output);
        if self.scroll == ScrollMode::Follow {
            self.scroll_output_to_bottom();
        } else {
            self.output.text_mut().go_to_line(prev_line + 1);
        }
        self.is_dirty = true;
    }

    fn scroll_output_to_bottom(&mut self) {
        self.output.text_mut().scroll_to_bottom();
    }

    fn update_follow_state(&mut self) {
        let total_lines = self.output.text().buffer().rope().line_len().max(1);
        self.scroll = if self.output.text().head_line() + 1 >= total_lines {
            ScrollMode::Follow
        } else {
            ScrollMode::Manual
        };
    }

    fn sync_prompt_height(&mut self) {
        let prev_prompt = self.prompt_box;
        self.solve_layout();
        if self.prompt_box != prev_prompt {
            self.output.text_mut().resize(inner(self.output_box));
            self.prompt.text_mut().resize(inner(self.prompt_box));
            self.is_dirty = true;
        }
    }

    fn solve_layout(&mut self) {
        let area = self.area;
        let inner_cols = area.area.cols.min(MAX_HARNESS_WIDTH).saturating_sub(2);
        let content_rows = if inner_cols > 0 {
            self.prompt.rows(inner_cols, MAX_PROMPT_ROWS).max(1)
        } else {
            1
        };
        let desired = i32::from(content_rows.saturating_add(2));
        let prompt_rows = desired.min(i32::from(area.area.rows / 2).max(3));
        let layout = &mut self.layout;
        layout.clear();
        let units_area = units::to_units(area);
        layout.open(
            Some(ROOT),
            Spec::row()
                .size(
                    Size::Fixed(units_area.width),
                    Size::Fixed(units_area.height),
                )
                .main(Align::Center),
        );
        layout.open(
            Some(MAIN),
            Spec::column().size(Size::grow_to(i32::from(MAX_HARNESS_WIDTH)), Size::GROW),
        );
        layout.leaf(OUTPUT, Spec::column().size(Size::GROW, Size::GROW));
        layout.leaf(
            PROMPT,
            Spec::column().size(Size::GROW, Size::units(prompt_rows)),
        );
        layout.close();
        layout.close();
        layout.solve(units_area, &mut ());

        self.main_box = self.rect_of(MAIN);
        self.output_box = self.rect_of(OUTPUT);
        self.prompt_box = self.rect_of(PROMPT);
    }

    fn rect_of(&self, id: Id) -> Rect {
        self.layout
            .rect(id)
            .map_or(Rect::new(0, 0, Area::new(0, 0)), units::to_cells)
    }

    fn sync_spinner(&mut self) {
        let should_spin = self.is_working();
        if should_spin == self.animator.is_moving() {
            return;
        }
        if !should_spin {
            self.animator.stop(SPINNER);
            return;
        }
        let frames =
            NonZeroU16::new(spinner::FRAMES.len().saturating_as()).unwrap_or(NonZeroU16::MIN);
        let now = self.animator.now();
        self.animator.spin(now, SPINNER, frames, spinner::EACH);
    }

    fn spinner_frame(&self) -> &'static str {
        let frame: usize = self.animator.value(SPINNER).floor().saturating_as();
        spinner::FRAMES.get(frame).copied().unwrap_or("⠋")
    }

    fn draw_output(&mut self, canvas: &mut Canvas<'_>) {
        let border = if self.focus == FocusPane::Output {
            Tag::Info
        } else {
            Tag::Border
        };
        outline::draw_outline(self.output_box, border, canvas);

        self.text_scratch.clear();
        let project_name = self
            .project
            .as_ref()
            .map_or("project", |project| project.id.as_ref());
        let branch = self.branch.as_deref().unwrap_or("-");
        let _ = write!(
            self.text_scratch,
            " {project_name} ({branch}) · {}",
            self.runner
        );
        if let Some(percent) = self.last_usage.and_then(Usage::context_percent) {
            let _ = write!(self.text_scratch, " · {percent}%");
        }
        if self.is_working() {
            let spin = self.spinner_frame();
            if let Some(tool) = &self.active_tool {
                let _ = write!(self.text_scratch, " · {spin} {tool}");
            } else if self.active_subagents > 0 {
                let _ = write!(
                    self.text_scratch,
                    " · {spin} {} run, {} sub",
                    self.active_runs.max(1),
                    self.active_subagents
                );
            } else {
                let _ = write!(self.text_scratch, " · {spin} working");
            }
        } else if self.scroll == ScrollMode::Manual {
            self.text_scratch.push_str(" · scrolled");
        }
        self.text_scratch.push(' ');
        draw_header(self.output_box, &self.text_scratch, border, canvas);

        canvas.child(&mut self.output, inner(self.output_box));
    }

    fn draw_prompt(&mut self, canvas: &mut Canvas<'_>) {
        let border = if self.focus == FocusPane::Prompt {
            Tag::Info
        } else {
            Tag::Border
        };
        outline::draw_outline(self.prompt_box, border, canvas);
        self.text_scratch.clear();
        let _ = write!(self.text_scratch, " Prompt · {:?} ", self.flow);
        draw_header(self.prompt_box, &self.text_scratch, border, canvas);

        canvas.child(&mut self.prompt, inner(self.prompt_box));
    }
}

fn tool_result_status(is_error: bool, output: &str) -> ToolStatus {
    if !is_error {
        return ToolStatus::Done;
    }
    let trimmed = output.trim();
    let first = trimmed.lines().next().unwrap_or(trimmed);
    let message: Box<str> = if first.is_empty() {
        "failed".into()
    } else {
        first.into()
    };
    ToolStatus::Failed(message)
}

fn render_transcript(entries: &[ChatEntry], spin: &str, working: bool, out: &mut StyledText) {
    if entries.is_empty() && !working {
        render_welcome(out);
        return;
    }
    for (index, entry) in entries.iter().enumerate() {
        if index > 0 {
            out.newline();
            out.newline();
        }
        render_chat_entry(entry, spin, out);
    }
    if working {
        if !entries.is_empty() {
            out.newline();
        }
        out.push_styled(&format!("{spin} "), Tag::Info);
    }
}

fn render_welcome(out: &mut StyledText) {
    out.push_styled("wend harness", Tag::Info);
}

fn render_chat_entry(entry: &ChatEntry, spin: &str, out: &mut StyledText) {
    match entry {
        ChatEntry::User {
            text,
            flow,
            is_note,
        } => {
            let bar_color = if *is_note { Tag::DiffAdded } else { Tag::Info };
            let tag = if *is_note {
                "note".to_owned()
            } else {
                format!("{flow:?}")
            };
            out.push_styled("┃ ", bar_color);
            out.push_styled(&tag, Tag::LineNumber);
            for line in text.lines() {
                out.newline();
                out.push_styled("┃ ", bar_color);
                out.push(line);
            }
        }
        ChatEntry::Assistant(text) => {
            markdown::render(text.trim_end(), out);
        }
        ChatEntry::Tools(group) => {
            let hidden = group.len().saturating_sub(MAX_VISIBLE_TOOLS);
            if hidden > 0 {
                out.push_styled(&format!("  … +{hidden} earlier tool call(s)"), Tag::Border);
            }
            for (index, tool) in group[hidden..].iter().enumerate() {
                if hidden > 0 || index > 0 {
                    out.newline();
                }
                match &tool.status {
                    ToolStatus::Running => {
                        out.push_styled(&format!("  {spin} {}", tool.label), Tag::LineNumber);
                    }
                    ToolStatus::Done => {
                        out.push_styled(&format!("  ✓ {}", tool.label), Tag::LineNumber);
                    }
                    ToolStatus::Failed(why) => {
                        out.push_styled(&format!("  ✗ {} — {why}", tool.label), Tag::Error);
                    }
                }
            }
        }
        ChatEntry::Notice { kind, text } => {
            let color = match kind {
                NoticeKind::Info => Tag::LineNumber,
                NoticeKind::Error => Tag::Error,
            };
            out.push_styled("│ ", color);
            out.push_styled(text, color);
        }
    }
}

fn compact_tool_label(name: &str) -> String {
    let first = name.lines().next().unwrap_or(name).trim();
    if first.chars().count() <= 72 {
        first.to_owned()
    } else {
        let truncated: String = first.chars().take(69).collect();
        format!("{truncated}...")
    }
}

fn inner(rect: Rect) -> Rect {
    Rect::new(
        rect.col.saturating_add(1),
        rect.row.saturating_add(1),
        Area::new(
            rect.area.cols.saturating_sub(2),
            rect.area.rows.saturating_sub(2),
        ),
    )
}

fn draw_header(rect: Rect, title: &str, color: Tag, canvas: &mut Canvas<'_>) {
    if rect.area.cols <= 4 || rect.area.rows == 0 {
        return;
    }
    let title_rect = Rect::new(
        rect.col.saturating_add(2),
        rect.row,
        Area::new(rect.area.cols.saturating_sub(4), 1),
    );
    let look = Look {
        content: color,
        ..Look::default()
    };
    let _ = text::write(canvas, title_rect, 0, 0, title, look);
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wend_term::{frame::Frame, theme::Theme};

    use super::*;
    use crate::input::HarnessState;

    #[test]
    fn prompt_enter_in_normal_mode_submits_and_tab_switches_focus() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(100, 30)), &config).expect("builds");
        let mut requests = Vec::new();
        let mut outputs = Vec::new();

        harness.key_press(Key::new(KeyCode::Char('i')), &mut requests, &mut outputs);
        assert_eq!(harness.mode(), Mode::Insert);
        for c in "hello".chars() {
            harness.key_press(Key::new(KeyCode::Char(c)), &mut requests, &mut outputs);
        }
        harness.key_press(Key::new(KeyCode::Esc), &mut requests, &mut outputs);
        assert_eq!(harness.mode(), Mode::Normal);

        harness.key_press(Key::new(KeyCode::Enter), &mut requests, &mut outputs);
        assert!(matches!(
            outputs.last(),
            Some(Output::Harness(HarnessOutput::SendPrompt { prompt, .. })) if &**prompt == "hello"
        ));

        assert_eq!(harness.focus, FocusPane::Prompt);
        harness.key_press(Key::new(KeyCode::Tab), &mut requests, &mut outputs);
        assert_eq!(harness.focus, FocusPane::Output);
        harness.key_press(Key::new(KeyCode::Tab), &mut requests, &mut outputs);
        assert_eq!(harness.focus, FocusPane::Prompt);
    }

    fn dummy_run_id() -> RunId {
        let mut orchestra = wend_harness::Orchestra::new();
        let mut effects = Vec::new();
        orchestra.submit(
            "agy",
            wend_harness::Task::new("test", Path::new(".")),
            &mut effects,
        )
    }

    #[test]
    fn sticky_auto_scroll_pauses_when_scrolling_up_and_resumes_at_bottom() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(80, 14)), &config).expect("builds");
        let mut requests = Vec::new();
        let mut outputs = Vec::new();
        let run = dummy_run_id();

        for index in 0..20 {
            harness.apply_input(HarnessInput::Event {
                run,
                is_orchestra: true,
                event: HarnessEvent::Text(format!("line {index}\n").into()),
            });
        }
        assert_eq!(harness.scroll, ScrollMode::Follow);
        let bottom_line = harness.output.text().head_line();
        assert!(bottom_line >= 19);

        harness.key_press(Key::new(KeyCode::Tab), &mut requests, &mut outputs);
        harness.key_press(Key::new(KeyCode::Char('k')), &mut requests, &mut outputs);
        assert_eq!(harness.scroll, ScrollMode::Manual);
        let paused_line = harness.output.text().head_line();

        harness.apply_input(HarnessInput::Event {
            run,
            is_orchestra: true,
            event: HarnessEvent::Text("new line\n".into()),
        });
        assert_eq!(harness.output.text().head_line(), paused_line);
    }

    #[test]
    fn consecutive_tool_calls_collapse_to_last_five() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(80, 24)), &config).expect("builds");
        let run = dummy_run_id();

        for num in 1..=7 {
            harness.apply_input(HarnessInput::Event {
                run,
                is_orchestra: true,
                event: HarnessEvent::Tool {
                    id: format!("t{num}").into(),
                    name: format!("read file-{num}.rs").into(),
                    input: "".into(),
                },
            });
            harness.apply_input(HarnessInput::Event {
                run,
                is_orchestra: true,
                event: HarnessEvent::ToolResult {
                    id: format!("t{num}").into(),
                    output: "ok".into(),
                    is_error: false,
                },
            });
        }

        let rendered = harness.output.text().buffer().rope().to_string();
        assert!(rendered.contains("+2 earlier tool call(s)"));
        assert!(!rendered.contains("file-1.rs"));
        assert!(!rendered.contains("file-2.rs"));
        assert!(rendered.contains("file-3.rs"));
        assert!(rendered.contains("file-7.rs"));
    }

    #[test]
    fn flow_choice_new_session_emits_new_session_output() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(80, 24)), &config).expect("builds");
        harness.active_session = Some("sess-1".into());
        let mut outputs = Vec::new();
        harness.apply_flow_choice(FlowChoice::NewSession, &mut outputs);
        assert!(harness.active_session.is_none());
        assert!(matches!(
            outputs.as_slice(),
            [Output::Harness(HarnessOutput::NewSession)]
        ));
    }

    #[test]
    fn wide_harness_centers_main_column_and_draws_progress_and_inbox_sidebars() {
        let config = Config::default();
        let area = Rect::new(0, 0, Area::new(160, 24));
        let mut harness = HarnessSurface::new(area, &config).expect("builds");

        assert_eq!(harness.main_box.area.cols, MAX_HARNESS_WIDTH);
        assert_eq!(harness.main_box.col, (160 - MAX_HARNESS_WIDTH) / 2);

        let mut frame = Frame::new(area.area, None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        harness.render(&mut canvas);

        let row_text = |row: u16| -> String {
            frame
                .row(row)
                .iter()
                .map(|cell| cell.grapheme.as_str_sanitize())
                .collect()
        };
        let top_bar = row_text(0);
        let bottom_bar = row_text(23);
        assert!(top_bar.contains("Progress"), "left sidebar header drawn");
        assert!(top_bar.contains("Inbox"), "right sidebar header drawn");
        assert!(
            bottom_bar.contains("<leader>p"),
            "left sidebar shows matching footer hint: {bottom_bar}"
        );
        assert!(
            bottom_bar.contains("<leader>i"),
            "right sidebar shows matching footer hint: {bottom_bar}"
        );
    }

    #[test]
    fn prompt_starts_at_one_row_grows_to_five_and_shrinks_on_submit() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(100, 30)), &config).expect("builds");
        // 1 content row + 2 border rows = 3
        assert_eq!(harness.prompt_box.area.rows, 3);

        let mut requests = Vec::new();
        let mut outputs = Vec::new();
        // Enter insert mode and type 6 lines
        harness.key_press(Key::new(KeyCode::Char('i')), &mut requests, &mut outputs);
        for line in 1..=6 {
            harness.key_press(Key::new(KeyCode::Char('a')), &mut requests, &mut outputs);
            let expected_content = u16::try_from(line).unwrap().min(MAX_PROMPT_ROWS);
            assert_eq!(
                harness.prompt_box.area.rows,
                expected_content + 2,
                "after {line} lines"
            );
            if line < 6 {
                harness.key_press(Key::new(KeyCode::Enter), &mut requests, &mut outputs);
            }
        }
        // Leave insert mode and submit -> shrinks back to 1 content row (3 total)
        harness.key_press(Key::new(KeyCode::Esc), &mut requests, &mut outputs);
        harness.key_press(Key::new(KeyCode::Enter), &mut requests, &mut outputs);
        assert_eq!(harness.prompt_box.area.rows, 3);
    }

    #[test]
    fn only_newly_arrived_open_inbox_items_queue_pending_question() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(100, 24)), &config).expect("builds");
        let make_state = |items: Vec<InboxItem>| {
            HarnessInput::State(Box::new(HarnessState {
                project: ProjectRecord {
                    id: "p".into(),
                    repo_root: Path::new(".").into(),
                    origin_url: None,
                    runner: None,
                    model_overrides: ModelOverrides::default(),
                    runner_usage: BTreeMap::new(),
                    allowed_runners: Box::default(),
                    worktrees: Vec::new(),
                },
                branch: None,
                runner: "agy".into(),
                tasks: Box::default(),
                inbox: items.into_boxed_slice(),
            }))
        };
        let q1 = InboxItem {
            id: "q-001".into(),
            from: "worker:t1".into(),
            status: InboxStatus::Open,
            question: "Initial?".into(),
            options: Box::default(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        };
        let q2 = InboxItem {
            id: "q-002".into(),
            from: "orchestra".into(),
            status: InboxStatus::Open,
            question: "Follow-up?".into(),
            options: ["A".into(), "B".into()].into(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        };

        // Initial seed does not force a popup on launch
        harness.apply_input(make_state(vec![q1.clone()]));
        assert_eq!(harness.take_pending_question(), None);

        // New open item queues a popup
        harness.apply_input(make_state(vec![q1.clone(), q2.clone()]));
        assert_eq!(harness.take_pending_question().as_deref(), Some("q-002"));

        // Repeating the same state does not re-queue
        harness.apply_input(make_state(vec![q1, q2]));
        assert_eq!(harness.take_pending_question(), None);
    }

    #[test]
    fn the_second_key_of_a_combo_is_not_the_surfaces() {
        let config = Config::default();
        let mut harness =
            HarnessSurface::new(Rect::new(0, 0, Area::new(100, 30)), &config).expect("builds");
        let mut requests = Vec::new();
        let mut outputs = Vec::new();

        for code in [KeyCode::Tab, KeyCode::Char('f'), KeyCode::Char('i')] {
            harness.key_press(Key::new(code), &mut requests, &mut outputs);
        }
        assert_eq!(harness.focus, FocusPane::Output, "`fi` went to the prompt");
    }
}
