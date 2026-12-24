use std::collections::{HashMap, HashSet};

use wend_harness::{TaskRecord, TaskStatus};
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::Mode;
use wend_ui::Handled;
use wend_widgets::{divider, window::Shape};

use super::{
    Overlay, Result,
    widgets::{
        PreviewContext, PreviewPane, SplitFocus, next_guide_stack, task_badge, write_tree_guides,
    },
};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, TasksAction},
        key::{Key, KeyCode},
    },
    markdown,
    output::{HarnessOutput, Output},
    text_box::{StyledText, TextBox},
};

/// Live counts shown in the Progress overview header.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProgressStats {
    pub(crate) active_runs: usize,
    pub(crate) active_subagents: usize,
    pub(crate) worktrees_in_use: usize,
    pub(crate) context_percent: Option<u8>,
}

/// Floating Progress Overview (`<leader>p`): live agent/worker summary header, task dependency
/// tree with colored status badges, `Enter` to approve `Ready` or dispatch `Approved` unblocked
/// tasks, and a right-hand Markdown preview pane (`Tab` to focus).
///
/// After every public call `summary` and `list` are read-only and never in insert mode.
/// `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct TasksOverlay {
    summary: TextBox,
    list: TextBox,
    preview: PreviewPane,
    tasks: Box<[TaskRecord]>,
    /// Maps each visible row in `list` to its index in `tasks`.
    row_to_task: Vec<usize>,
    stats: ProgressStats,
    followed: Option<Box<str>>,
    answer: Option<Output>,
}

impl TasksOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut summary = TextBox::new(empty, config, Target::TextBox)?;
        summary.text_mut().set_read_only(true);
        summary.set_frozen(true);
        summary.text_mut().set_growable();

        let mut list = TextBox::new(empty, config, Target::Overlay(OverlayKind::Tasks))?;
        list.text_mut().set_read_only(true);
        list.set_searchable(true);
        list.text_mut().set_growable();

        let preview = PreviewPane::new(config, "Select a task to preview its spec and result.")?;

        let overlay = Self {
            summary,
            list,
            preview,
            tasks: Box::default(),
            row_to_task: Vec::new(),
            stats: ProgressStats::default(),
            followed: None,
            answer: None,
        };
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open(&mut self, tasks: &[TaskRecord], stats: ProgressStats) {
        self.stats = stats;
        self.preview.set_focus(SplitFocus::Left);
        self.list.set_frozen(false);
        self.followed = None;
        self.answer = None;
        self.load_tasks(tasks);
        self.check_invariants();
    }

    /// Refreshes the task tree and summary in place while the overlay is open.
    pub(crate) fn refresh(&mut self, tasks: &[TaskRecord], stats: ProgressStats) {
        self.stats = stats;
        self.load_tasks(tasks);
        self.check_invariants();
    }

    /// Shows the loaded Markdown preview for `task_id` if it is still the selected task.
    /// Returns `true` when the preview text changed.
    pub(crate) fn show_preview(&mut self, task_id: &str, markdown: &str) -> bool {
        if self.followed.as_deref() != Some(task_id) {
            return false;
        }
        let mut styled = StyledText::new();
        markdown::render(markdown, &mut styled);
        self.preview
            .set_styled(&format!("task:{task_id}"), &mut styled);
        self.check_invariants();
        true
    }

    #[must_use]
    pub(crate) fn focused_preview_context(&self) -> Option<PreviewContext> {
        self.preview.focused_context()
    }

    fn load_tasks(&mut self, tasks: &[TaskRecord]) {
        let prev_selected = self.selected_task_id().map(Box::<str>::from);
        self.tasks = Box::from(tasks);
        self.row_to_task.clear();
        self.rebuild_summary();

        let mut styled = StyledText::new();
        if self.tasks.is_empty() {
            styled.push_styled(
                "(no tasks yet — use Ideas flow or `wend mcp` to propose tasks)",
                Tag::LineNumber,
            );
        } else {
            self.build_dependency_tree(&mut styled);
        }
        styled.apply(&mut self.list);

        if let Some(prev_id) = prev_selected
            && let Some(line) = self
                .row_to_task
                .iter()
                .position(|&task_index| self.tasks[task_index].id == prev_id)
        {
            self.list.text_mut().go_to_line(line + 1);
        }
        self.request_preview_if_changed();
    }

    fn rebuild_summary(&mut self) {
        let running = self
            .tasks
            .iter()
            .filter(|task| task.status == TaskStatus::Running)
            .count();
        let ready = self
            .tasks
            .iter()
            .filter(|task| matches!(task.status, TaskStatus::Ready | TaskStatus::Approved))
            .count();
        let done = self
            .tasks
            .iter()
            .filter(|task| task.status == TaskStatus::Done)
            .count();

        let mut styled = StyledText::new();
        if self.stats.active_runs > 0 {
            styled.push_styled(
                &format!("● {} active run(s)", self.stats.active_runs),
                Tag::Info,
            );
        } else {
            styled.push_styled("○ idle", Tag::LineNumber);
        }
        if self.stats.active_subagents > 0 {
            styled.push_styled(
                &format!(" · {} subagent(s)", self.stats.active_subagents),
                Tag::Info,
            );
        }
        if let Some(percent) = self.stats.context_percent {
            styled.push_styled(&format!(" · ctx:{percent}%"), Tag::Info);
        }
        styled.push_styled(
            &format!(" · wt:{}", self.stats.worktrees_in_use),
            Tag::LineNumber,
        );
        styled.push_styled("  |  ", Tag::Border);
        styled.push_styled(&format!("running:{running}"), Tag::Info);
        styled.push_styled(" · ", Tag::Border);
        styled.push_styled(&format!("ready:{ready}"), Tag::Warning);
        styled.push_styled(" · ", Tag::Border);
        styled.push_styled(&format!("done:{done}"), Tag::DiffAdded);
        styled.push_styled(&format!(" / {}", self.tasks.len()), Tag::LineNumber);
        styled.apply(&mut self.summary);
    }

    fn build_dependency_tree(&mut self, styled: &mut StyledText) {
        let id_to_index: HashMap<&str, usize> = self
            .tasks
            .iter()
            .enumerate()
            .map(|(index, task)| (task.id.as_ref(), index))
            .collect();
        let mut children: Vec<Vec<usize>> = vec![Vec::new(); self.tasks.len()];
        let mut roots = Vec::new();
        for (index, task) in self.tasks.iter().enumerate() {
            let parent = task
                .depends_on
                .iter()
                .find_map(|dependency| id_to_index.get(dependency.as_ref()).copied());
            if let Some(parent_index) = parent
                && parent_index != index
            {
                children[parent_index].push(index);
            } else {
                roots.push(index);
            }
        }
        let mut visited = HashSet::new();
        for &root in &roots {
            self.append_tree_node(root, &[], true, &children, &mut visited, styled);
        }
        // Any cycle leftovers still appear so no task is ever hidden.
        for index in 0..self.tasks.len() {
            if !visited.contains(&index) {
                self.append_tree_node(index, &[], true, &children, &mut visited, styled);
            }
        }
    }

    fn append_tree_node(
        &mut self,
        index: usize,
        guides: &[bool],
        is_last: bool,
        children: &[Vec<usize>],
        visited: &mut HashSet<usize>,
        styled: &mut StyledText,
    ) {
        if !visited.insert(index) {
            return;
        }
        if !self.row_to_task.is_empty() {
            styled.newline();
        }
        write_tree_guides(guides, is_last, styled);

        let task = &self.tasks[index];
        let (badge, color) = task_badge(task, &self.tasks);
        styled.push_styled(&format!("[{badge}] "), color);
        styled.push_styled(&task.id, Tag::Info);
        if let Some(slot) = task.bound_worktree {
            styled.push_styled(&format!(" (pool-{slot})"), Tag::LineNumber);
        }
        self.row_to_task.push(index);

        let kids = &children[index];
        for (pos, &child) in kids.iter().enumerate() {
            let next_guides = next_guide_stack(guides, is_last);
            self.append_tree_node(
                child,
                &next_guides,
                pos + 1 == kids.len(),
                children,
                visited,
                styled,
            );
        }
    }

    fn selected_task(&self) -> Option<&TaskRecord> {
        let &task_index = self.row_to_task.get(self.list.text().head_line())?;
        self.tasks.get(task_index)
    }

    fn selected_task_id(&self) -> Option<&str> {
        self.selected_task().map(|task| task.id.as_ref())
    }

    fn request_preview_if_changed(&mut self) {
        let selected = self.selected_task_id().map(Box::<str>::from);
        if selected == self.followed {
            return;
        }
        self.followed.clone_from(&selected);
        if let Some(task_id) = selected {
            self.answer = Some(Output::Harness(HarnessOutput::LoadTaskPreview(task_id)));
        } else {
            self.preview.set_text("", "No tasks in this project yet.");
        }
    }
}

impl Overlay for TasksOverlay {
    fn title(&self) -> &'static str {
        "Progress"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter approve/dispatch · Tab preview · Esc close")
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if key.code == KeyCode::Tab && !key.modifiers.control && !key.modifiers.alt {
            self.preview.toggle_focus();
            self.list
                .set_frozen(self.preview.focus() != SplitFocus::Left);
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        if self.preview.focus() == SplitFocus::Preview {
            let handled = self.preview.key_press(key, requests);
            self.check_invariants();
            return Ok(handled);
        }

        let handled = self.list.key_press(key, requests);
        if self.list.text().mode() == Mode::Insert {
            self.list.text_mut().set_mode(Mode::Normal);
        }
        let picked = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Tasks(TasksAction::Pick))
            )
        });
        if !picked {
            self.request_preview_if_changed();
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| {
            !matches!(
                action,
                Action::Overlay(OverlayAction::Tasks(TasksAction::Pick))
            )
        });
        let Some(task) = self.selected_task() else {
            self.check_invariants();
            return Ok(Handled::Consumed);
        };
        match task.status {
            TaskStatus::Ready => {
                self.answer = Some(Output::Harness(HarnessOutput::ApproveTask(task.id.clone())));
                self.check_invariants();
                Ok(Handled::Close)
            }
            TaskStatus::Approved if wend_harness::can_dispatch(task, &self.tasks) => {
                self.answer = Some(Output::Harness(HarnessOutput::DispatchTask(
                    task.id.clone(),
                )));
                self.check_invariants();
                Ok(Handled::Close)
            }
            TaskStatus::Draft
            | TaskStatus::Approved
            | TaskStatus::Running
            | TaskStatus::InReview
            | TaskStatus::NeedsSplit
            | TaskStatus::Done => {
                self.request_preview_if_changed();
                self.check_invariants();
                Ok(Handled::Consumed)
            }
        }
    }

    fn close(&mut self) -> Option<Output> {
        self.list.close_find();
        self.preview.close_find();
        self.check_invariants();
        None
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.summary.set_config(config)?;
        self.list.set_config(config)?;
        self.preview.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn take_output(&mut self) -> Option<Output> {
        self.answer.take()
    }

    fn shape(&self) -> Option<Shape> {
        None
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.summary.check_invariants();
        self.list.check_invariants();
        self.preview.check_invariants();
        assert!(
            self.summary.text().is_read_only(),
            "progress summary is read-only"
        );
        assert!(
            self.list.text().is_read_only(),
            "progress list is read-only"
        );
        assert!(
            self.summary.text().mode() != Mode::Insert && self.list.text().mode() != Mode::Insert,
            "progress boxes never enter insert mode"
        );
        assert!(
            self.row_to_task
                .iter()
                .all(|&index| index < self.tasks.len()),
            "every visible row index points into tasks"
        );
    }
}

impl Element for TasksOverlay {
    fn is_dirty(&self) -> bool {
        self.summary.is_dirty() || self.list.is_dirty() || self.preview.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let body_max = max.saturating_sub(2);
        let list_rows = self.list.rows(cols, body_max).max(1);
        let target = body_max.min(20).max(list_rows);
        target.saturating_add(2).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let title = self.title();
        let hint = self.footer_hint();
        let mut left = ProgressLeft {
            summary: &mut self.summary,
            list: &mut self.list,
        };
        self.preview
            .render_two_windows(rect, title, hint, &mut left, canvas);
    }
}

struct ProgressLeft<'a> {
    summary: &'a mut TextBox,
    list: &'a mut TextBox,
}

impl Element for ProgressLeft<'_> {
    fn is_dirty(&self) -> bool {
        self.summary.is_dirty() || self.list.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let list_rows = self.list.rows(cols, max.saturating_sub(2)).max(1);
        list_rows.saturating_add(2).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        if rect.area.rows <= 2 {
            canvas.child(self.list, rect);
            // Drawn in no room, so its dirty flag is cleared and the editor doesn't redraw forever
            canvas.child(self.summary, Rect::new(0, 0, Area::new(0, 0)));
            return;
        }
        let (top, below) = rect.split_top(1);
        let (div, body) = below.split_top(1);
        canvas.child(self.summary, top);
        divider::draw(div, canvas);
        canvas.child(self.list, body);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use wend_term::{frame::Frame, theme::Theme};

    use super::*;

    #[test]
    fn dependency_cycle_still_renders_every_task() {
        let config = Config::default();
        let mut overlay = TasksOverlay::new(&config).unwrap();
        let tasks = [
            TaskRecord {
                id: "t1".into(),
                title: "First".into(),
                status: TaskStatus::Ready,
                depends_on: ["t2".into()].into(),
                owned_modules: Box::default(),
                hand_written: false,
                branch: None,
                runner: None,
                model: None,
                bound_worktree: None,
            },
            TaskRecord {
                id: "t2".into(),
                title: "Second".into(),
                status: TaskStatus::Ready,
                depends_on: ["t1".into()].into(),
                owned_modules: Box::default(),
                hand_written: false,
                branch: None,
                runner: None,
                model: None,
                bound_worktree: None,
            },
        ];
        overlay.open(&tasks, ProgressStats::default());
        assert_eq!(overlay.row_to_task.len(), 2, "cycle hides no tasks");
    }

    #[test]
    fn tree_omits_task_title_next_to_id() {
        let config = Config::default();
        let mut overlay = TasksOverlay::new(&config).unwrap();
        let tasks = [TaskRecord {
            id: "task-1".into(),
            title: "Short task description".into(),
            status: TaskStatus::Ready,
            depends_on: Box::default(),
            owned_modules: Box::default(),
            hand_written: false,
            branch: None,
            runner: None,
            model: None,
            bound_worktree: None,
        }];
        overlay.open(&tasks, ProgressStats::default());
        let text = overlay.list.text().buffer().rope().to_string();
        assert!(text.contains("task-1"), "tree shows task id");
        assert!(
            !text.contains("Short task description"),
            "tree leaves short description to the preview pane"
        );
    }

    #[test]
    fn drawing_in_no_room_leaves_nothing_dirty() {
        let config = Config::default();
        let mut overlay = TasksOverlay::new(&config).unwrap();
        overlay.open(&[], ProgressStats::default());
        assert!(overlay.is_dirty(), "opening changes what is shown");

        let mut frame = Frame::new(Area::new(0, 0), None);
        let mut canvas = Canvas::root(&mut frame, &Theme::PLAIN);
        overlay.render(Rect::new(0, 0, Area::new(0, 0)), &mut canvas);

        assert!(
            !overlay.is_dirty(),
            "a drawn overlay is not dirty, or the editor redraws forever"
        );
    }
}
