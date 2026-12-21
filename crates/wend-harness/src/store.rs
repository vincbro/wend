//! Pure sans-IO data formats, path layout, dependency tree, and inbox rules for the external
//! store. All disk I/O lives in `wend-cli`.

use std::{
    collections::{BTreeMap, HashSet},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use toml_edit::{de, ser};

use crate::{Error, Result};

/// Computes every path in wend's external store for one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StorePaths {
    data_dir: Box<Path>,
    worktree_root: Box<Path>,
    project_id: Box<str>,
}

impl StorePaths {
    #[must_use]
    pub fn new(data_dir: &Path, worktree_root: &Path, project_id: &str) -> Self {
        Self {
            data_dir: data_dir.into(),
            worktree_root: worktree_root.into(),
            project_id: project_id.into(),
        }
    }

    #[must_use]
    pub fn global_skills_dir(&self) -> PathBuf {
        self.data_dir.join("skills")
    }

    #[must_use]
    pub fn global_standards_dir(&self) -> PathBuf {
        self.data_dir.join("standards")
    }

    #[must_use]
    pub fn project_dir(&self) -> PathBuf {
        self.data_dir.join("projects").join(&*self.project_id)
    }

    #[must_use]
    pub fn project_toml(&self) -> PathBuf {
        self.project_dir().join("project.toml")
    }

    #[must_use]
    pub fn project_skills_dir(&self) -> PathBuf {
        self.project_dir().join("skills")
    }

    #[must_use]
    pub fn project_standards_dir(&self) -> PathBuf {
        self.project_dir().join("standards")
    }

    #[must_use]
    pub fn vision_md(&self) -> PathBuf {
        self.project_dir().join("vision.md")
    }

    #[must_use]
    pub fn wisdom_dir(&self) -> PathBuf {
        self.project_dir().join("wisdom")
    }

    #[must_use]
    pub fn wisdom_index(&self) -> PathBuf {
        self.wisdom_dir().join("index.md")
    }

    #[must_use]
    pub fn wisdom_node(&self, slug: &str) -> PathBuf {
        self.wisdom_dir().join(format!("{slug}.md"))
    }

    #[must_use]
    pub fn inbox_dir(&self, owner: &InboxOwner) -> PathBuf {
        match owner {
            InboxOwner::User => self.project_dir().join("inbox"),
            InboxOwner::Orchestra => self.project_dir().join("orchestra").join("inbox"),
            InboxOwner::Task(task_id) => self.task_dir(task_id).join("inbox"),
        }
    }

    #[must_use]
    pub fn inbox_item_path(&self, owner: &InboxOwner, item_id: &str) -> PathBuf {
        self.inbox_dir(owner).join(format!("{item_id}.toml"))
    }

    #[must_use]
    pub fn orchestra_run_dir(&self, run_id: &str) -> PathBuf {
        self.project_dir()
            .join("orchestra")
            .join("runs")
            .join(run_id)
    }

    #[must_use]
    pub fn tasks_dir(&self) -> PathBuf {
        self.project_dir().join("tasks")
    }

    #[must_use]
    pub fn task_dir(&self, task_id: &str) -> PathBuf {
        self.tasks_dir().join(task_id)
    }

    #[must_use]
    pub fn task_toml(&self, task_id: &str) -> PathBuf {
        self.task_dir(task_id).join("task.toml")
    }

    #[must_use]
    pub fn task_spec(&self, task_id: &str) -> PathBuf {
        self.task_dir(task_id).join("spec.md")
    }

    #[must_use]
    pub fn task_result(&self, task_id: &str) -> PathBuf {
        self.task_dir(task_id).join("result.md")
    }

    #[must_use]
    pub fn task_notes(&self, task_id: &str) -> PathBuf {
        self.task_dir(task_id).join("notes.jsonl")
    }

    #[must_use]
    pub fn task_run_dir(&self, task_id: &str, run_id: &str) -> PathBuf {
        self.task_dir(task_id).join("runs").join(run_id)
    }

    /// Location of a wend-owned pooled worktree slot under the configured `worktree_root`.
    #[must_use]
    pub fn worktree_slot(&self, slot: usize) -> PathBuf {
        self.worktree_root
            .join(&*self.project_id)
            .join(format!("pool-{slot}"))
    }
}

/// Cumulative token usage and run count recorded per runner profile in `project.toml`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunnerUsage {
    #[serde(default)]
    pub input_tokens: u64,
    #[serde(default)]
    pub output_tokens: u64,
    #[serde(default)]
    pub runs: u64,
}

impl RunnerUsage {
    /// Formats token counts compactly for UI display (for example `12.4k in / 3.1k out · 4 runs`).
    #[must_use]
    pub fn summary(self) -> String {
        format!(
            "{} in / {} out · {} runs",
            compact_tokens(self.input_tokens),
            compact_tokens(self.output_tokens),
            self.runs
        )
    }
}

fn compact_tokens(count: u64) -> String {
    if count >= 1_000_000 {
        format!("{}.{}M", count / 1_000_000, (count % 1_000_000) / 100_000)
    } else if count >= 1_000 {
        format!("{}.{}k", count / 1_000, (count % 1_000) / 100)
    } else {
        count.to_string()
    }
}

/// Which model tier to override for a project.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelTier {
    Orchestra,
    Task,
    Worker,
}

/// Per-project overrides over the active runner profile's three model tiers.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOverrides {
    #[serde(default)]
    pub orchestra: Option<Box<str>>,
    #[serde(default)]
    pub task: Option<Box<str>>,
    #[serde(default)]
    pub worker: Option<Box<str>>,
}

impl ModelOverrides {
    pub fn set(&mut self, tier: ModelTier, model: Option<Box<str>>) {
        match tier {
            ModelTier::Orchestra => self.orchestra = model,
            ModelTier::Task => self.task = model,
            ModelTier::Worker => self.worker = model,
        }
    }

    #[must_use]
    pub fn get(&self, tier: ModelTier) -> Option<&str> {
        match tier {
            ModelTier::Orchestra => self.orchestra.as_deref(),
            ModelTier::Task => self.task.as_deref(),
            ModelTier::Worker => self.worker.as_deref(),
        }
    }
}

/// Stored in `project.toml`: repo identity, runner/model overrides, per-runner usage, and the
/// authoritative list of wend-owned worktrees.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRecord {
    pub id: Box<str>,
    pub repo_root: Box<Path>,
    pub origin_url: Option<Box<str>>,
    /// Active runner profile from `[runners.<name>]` in `config.toml` for this project.
    #[serde(default)]
    pub runner: Option<Box<str>>,
    /// Per-project model overrides over the active runner profile's tiers.
    #[serde(default)]
    pub model_overrides: ModelOverrides,
    /// Cumulative token usage and run counts keyed by runner profile name.
    #[serde(default)]
    pub runner_usage: BTreeMap<Box<str>, RunnerUsage>,
    #[serde(default)]
    pub allowed_runners: Box<[Box<str>]>,
    #[serde(default)]
    pub worktrees: Vec<WorktreeRecord>,
}

impl ProjectRecord {
    /// Returns an unbound worktree slot, or `None` if every slot is bound.
    #[must_use]
    pub fn next_free_slot(&self) -> Option<usize> {
        self.worktrees
            .iter()
            .find(|worktree| worktree.bound_task.is_none())
            .map(|worktree| worktree.slot)
    }

    /// The slot number to assign when growing the worktree pool by one.
    #[must_use]
    pub fn next_new_slot(&self) -> usize {
        self.worktrees
            .iter()
            .map(|worktree| worktree.slot + 1)
            .max()
            .unwrap_or(0)
    }
}

/// One wend-owned worktree recorded in `project.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorktreeRecord {
    pub slot: usize,
    pub path: Box<Path>,
    pub bound_task: Option<Box<str>>,
}

/// Stored in `tasks/<task-id>/task.toml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskRecord {
    pub id: Box<str>,
    pub title: Box<str>,
    pub status: TaskStatus,
    #[serde(default)]
    pub depends_on: Box<[Box<str>]>,
    #[serde(default)]
    pub owned_modules: Box<[Box<str>]>,
    #[serde(default)]
    pub hand_written: bool,
    pub branch: Option<Box<str>>,
    pub runner: Option<Box<str>>,
    pub model: Option<Box<str>>,
    pub bound_worktree: Option<usize>,
}

/// Lifecycle state of a task. Only user sign-off moves a task from `Ready` to `Approved`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskStatus {
    Draft,
    Ready,
    Approved,
    Running,
    InReview,
    NeedsSplit,
    Done,
}

/// Each layer owns its own inbox: task → orchestra → user.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "layer", content = "id", rename_all = "snake_case")]
pub enum InboxOwner {
    Task(Box<str>),
    Orchestra,
    User,
}

fn default_true() -> bool {
    true
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires &T"
)]
fn is_true(value: &bool) -> bool {
    *value
}

#[expect(
    clippy::trivially_copy_pass_by_ref,
    reason = "serde skip_serializing_if requires &T"
)]
fn is_false(value: &bool) -> bool {
    !*value
}

fn is_empty_slice<T>(slice: &[T]) -> bool {
    slice.is_empty()
}

/// One item in a task, orchestra, or user inbox (`<owner>/inbox/<id>.toml`).
///
/// Kept intentionally minimal so both humans and other agents can read and answer it directly.
/// `id` is populated from the filename stem on load and omitted from the TOML file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InboxItem {
    #[serde(default, skip_serializing)]
    pub id: Box<str>,
    pub from: Box<str>,
    #[serde(default)]
    pub status: InboxStatus,
    pub question: Box<str>,
    #[serde(default, skip_serializing_if = "is_empty_slice")]
    pub options: Box<[Box<str>]>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub multi: bool,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub free_text: bool,
    #[serde(default, skip_serializing_if = "is_empty_slice")]
    pub selected: Box<[usize]>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<Box<str>>,
}

impl InboxItem {
    /// First non-empty line of the question for compact single-line summaries.
    #[must_use]
    pub fn summary(&self) -> &str {
        self.question
            .lines()
            .map(str::trim)
            .find(|line| !line.is_empty())
            .unwrap_or_else(|| self.question.trim())
    }

    /// Formats the recorded answer (selected options and/or free-text reply) for compact display.
    #[must_use]
    pub fn answer_summary(&self) -> Option<String> {
        let mut parts = Vec::new();
        for &index in &self.selected {
            if let Some(label) = self.options.get(index) {
                parts.push(label.as_ref());
            }
        }
        let chosen = (!parts.is_empty()).then(|| parts.join(", "));
        let text = self
            .answer
            .as_deref()
            .map(str::trim)
            .filter(|text| !text.is_empty());
        match (chosen, text) {
            (Some(chosen), Some(text)) => Some(format!("{chosen} — {text}")),
            (Some(chosen), None) => Some(chosen),
            (None, Some(text)) => Some(text.to_owned()),
            (None, None) => None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum InboxStatus {
    #[default]
    Open,
    Answered,
    Escalated,
    Dismissed,
}

/// The focused, disposable flows an Orchestra session can run (no long-running chats).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OrchestraFlow {
    /// A: Answer user questions about anything in the project until resolved.
    Ask,
    /// B: Review ready tasks and inbox, sign off on work to dispatch.
    StartWork,
    /// C: Brain-dump scattered ideas/feedback, iron out kinks, update vision/wisdom/tasks.
    Ideas,
    /// Synthesize all current project learnings so the user can inspect and edit memory.
    CircleBack,
    /// Stateless inbox-reader run to answer or escalate pending orchestra inbox items.
    DrainInbox,
}

/// Serializes any store record (`ProjectRecord`, `TaskRecord`, `InboxItem`) to TOML.
pub fn to_toml<T: Serialize>(value: &T) -> Result<String> {
    ser::to_string_pretty(value).map_err(|err| Error::StoreFormat(err.to_string().into()))
}

/// Parses a store record (`ProjectRecord`, `TaskRecord`, `InboxItem`) from TOML.
pub fn from_toml<T: for<'de> Deserialize<'de>>(text: &str) -> Result<T> {
    de::from_str(text).map_err(|err| Error::StoreFormat(err.to_string().into()))
}

/// Returns all `Ready` tasks whose dependencies are all `Done` (candidates for user sign-off).
#[must_use]
pub fn unblocked_ready_tasks(tasks: &[TaskRecord]) -> Vec<&TaskRecord> {
    let done: HashSet<&str> = tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Done)
        .map(|task| &*task.id)
        .collect();
    tasks
        .iter()
        .filter(|task| task.status == TaskStatus::Ready)
        .filter(|task| {
            task.depends_on
                .iter()
                .all(|dependency| done.contains(&**dependency))
        })
        .collect()
}

/// Whether `task` may be dispatched to a worker: it must be explicitly `Approved` by the user
/// and all of its `depends_on` tasks must be `Done`.
#[must_use]
pub fn can_dispatch(task: &TaskRecord, all_tasks: &[TaskRecord]) -> bool {
    if task.status != TaskStatus::Approved || task.hand_written {
        return false;
    }
    task.depends_on.iter().all(|dependency| {
        all_tasks
            .iter()
            .any(|entry| entry.status == TaskStatus::Done && entry.id == *dependency)
    })
}

/// Whether an inbox-reader run should be spawned right now for `owner`.
///
/// The user's inbox never spawns an agent. For a task or the orchestra, if the owner already has
/// an active run we leave the items queued so it reads them when its current turn finishes;
/// otherwise we spawn a stateless inbox reader.
#[must_use]
pub fn should_spawn_inbox_reader(
    owner: &InboxOwner,
    owner_has_active_run: bool,
    open_items: usize,
) -> bool {
    if open_items == 0 || owner_has_active_run {
        return false;
    }
    match owner {
        InboxOwner::User => false,
        InboxOwner::Orchestra | InboxOwner::Task(_) => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_task(id: &str, status: TaskStatus, dependencies: &[&str]) -> TaskRecord {
        TaskRecord {
            id: id.into(),
            title: format!("Task {id}").into(),
            status,
            depends_on: dependencies
                .iter()
                .map(|&dependency| Box::from(dependency))
                .collect(),
            owned_modules: Box::default(),
            hand_written: false,
            branch: None,
            runner: None,
            model: None,
            bound_worktree: None,
        }
    }

    #[test]
    fn project_task_and_inbox_records_round_trip_through_toml() {
        let project = ProjectRecord {
            id: "github.com-vincbro-wend".into(),
            repo_root: Path::new("/Volumes/X9/Projects/wend").into(),
            origin_url: Some("git@github.com:vincbro/wend.git".into()),
            runner: Some("opencode-work".into()),
            model_overrides: ModelOverrides::default(),
            runner_usage: BTreeMap::new(),
            allowed_runners: ["agy".into(), "opencode".into()].into(),
            worktrees: vec![WorktreeRecord {
                slot: 0,
                path: Path::new("/Volumes/X9/worktrees/github.com-vincbro-wend/pool-0").into(),
                bound_task: Some("t1".into()),
            }],
        };
        let encoded = to_toml(&project).unwrap();
        let decoded: ProjectRecord = from_toml(&encoded).unwrap();
        assert_eq!(decoded, project);

        let task = sample_task("t1", TaskStatus::Approved, &["t0"]);
        let decoded_task: TaskRecord = from_toml(&to_toml(&task).unwrap()).unwrap();
        assert_eq!(decoded_task, task);

        let item = InboxItem {
            id: "".into(),
            from: "worker:t1".into(),
            status: InboxStatus::Open,
            question: "Should we update gix?".into(),
            options: ["Yes".into(), "No".into()].into(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        };
        let encoded_item = to_toml(&item).unwrap();
        assert!(
            !encoded_item.contains("free_text"),
            "default free_text=true is omitted to keep TOML minimal"
        );
        assert!(
            !encoded_item.contains("multi"),
            "default multi=false is omitted to keep TOML minimal"
        );
        let decoded_item: InboxItem = from_toml(&encoded_item).unwrap();
        assert_eq!(decoded_item, item);
    }

    #[test]
    fn only_approved_unblocked_non_hand_written_tasks_can_dispatch() {
        let tasks = [
            sample_task("t0", TaskStatus::Done, &[]),
            sample_task("t1", TaskStatus::Ready, &["t0"]),
            sample_task("t2", TaskStatus::Approved, &["t0"]),
            sample_task("t3", TaskStatus::Approved, &["t1"]),
        ];
        assert_eq!(unblocked_ready_tasks(&tasks).len(), 1);
        assert!(
            !can_dispatch(&tasks[1], &tasks),
            "Ready needs user sign-off"
        );
        assert!(can_dispatch(&tasks[2], &tasks), "Approved + deps Done");
        assert!(!can_dispatch(&tasks[3], &tasks), "blocked on t1");
    }

    #[test]
    fn inbox_reader_spawns_only_when_owner_is_idle_and_not_user() {
        assert!(should_spawn_inbox_reader(&InboxOwner::Orchestra, false, 1));
        assert!(
            !should_spawn_inbox_reader(&InboxOwner::Orchestra, true, 1),
            "active session will drain it when done"
        );
        assert!(!should_spawn_inbox_reader(&InboxOwner::Orchestra, false, 0));
        assert!(
            !should_spawn_inbox_reader(&InboxOwner::User, false, 3),
            "user inbox never spawns an agent"
        );
    }

    #[test]
    fn runner_usage_summary_formats_compact_counts() {
        let usage = RunnerUsage {
            input_tokens: 12_400,
            output_tokens: 1_500_000,
            runs: 3,
        };
        assert_eq!(usage.summary(), "12.4k in / 1.5M out · 3 runs");
        assert_eq!(RunnerUsage::default().summary(), "0 in / 0 out · 0 runs");
    }

    #[test]
    fn worktree_slots_find_free_or_next_new_slot() {
        let mut project = ProjectRecord {
            id: "p".into(),
            repo_root: Path::new("/repo").into(),
            origin_url: None,
            runner: None,
            model_overrides: ModelOverrides::default(),
            runner_usage: BTreeMap::new(),
            allowed_runners: Box::default(),
            worktrees: Vec::new(),
        };
        assert_eq!(project.next_free_slot(), None);
        assert_eq!(project.next_new_slot(), 0);
        project.worktrees.push(WorktreeRecord {
            slot: 2,
            path: Path::new("/wt/2").into(),
            bound_task: Some("t1".into()),
        });
        assert_eq!(project.next_free_slot(), None);
        assert_eq!(project.next_new_slot(), 3);
        project.worktrees[0].bound_task = None;
        assert_eq!(project.next_free_slot(), Some(2));
    }
}
