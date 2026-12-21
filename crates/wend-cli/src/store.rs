//! Disk I/O for wend's external store: `project.toml`, `tasks/<id>/`, per-layer `inbox/`,
//! append-only `events.jsonl` + derived `state.md`, and wend-owned worktree pool leasing.

use std::{
    collections::BTreeMap,
    env,
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

use anyhow::{Context, Result, bail};
use wend_harness::{
    InboxItem, InboxOwner, LoggedEvent, ModelOverrides, ProjectRecord, StorePaths, TaskRecord,
    WorktreeRecord,
};

use crate::git::{self, RepositoryInfo};

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// Resolves the root folder for wend's external store (`WEND_DATA_DIR`, `XDG_DATA_HOME`, or
/// `$HOME/.local/share/wend`).
pub(crate) fn resolve_data_dir() -> Result<PathBuf> {
    if let Some(dir) = env::var_os("WEND_DATA_DIR").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(dir));
    }
    if let Some(xdg) = env::var_os("XDG_DATA_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(xdg).join("wend"));
    }
    let home = env::var_os("HOME").context("HOME is not set")?;
    Ok(PathBuf::from(home).join(".local/share/wend"))
}

/// Resolves the folder where wend places pooled worktrees for `repo_root`.
pub(crate) fn resolve_worktree_root(configured: Option<&str>, repo_root: &Path) -> PathBuf {
    if let Some(dir) = configured.map(str::trim).filter(|value| !value.is_empty()) {
        return PathBuf::from(dir);
    }
    repo_root
        .parent()
        .unwrap_or(repo_root)
        .join(".wend-worktrees")
}

/// Owns disk reads and writes for one project's external store.
#[derive(Debug, Clone)]
pub(crate) struct DiskStore {
    paths: StorePaths,
}

impl DiskStore {
    /// Opens or initializes the external store for `repo`.
    pub(crate) fn open(
        data_dir: &Path,
        worktree_root: &Path,
        repo: &RepositoryInfo,
    ) -> Result<Self> {
        let paths = StorePaths::new(data_dir, worktree_root, &repo.project_id);
        for dir in [
            paths.global_skills_dir(),
            paths.global_standards_dir(),
            paths.wisdom_dir(),
            paths.inbox_dir(&InboxOwner::User),
            paths.inbox_dir(&InboxOwner::Orchestra),
            paths.tasks_dir(),
        ] {
            fs::create_dir_all(&dir)
                .with_context(|| format!("could not create {}", dir.display()))?;
        }
        let store = Self { paths };
        if !store.paths.project_toml().exists() {
            let project = ProjectRecord {
                id: repo.project_id.clone(),
                repo_root: repo.root.clone(),
                origin_url: repo.origin_url.clone(),
                runner: None,
                model_overrides: ModelOverrides::default(),
                runner_usage: BTreeMap::new(),
                allowed_runners: ["agy".into(), "opencode".into()].into(),
                worktrees: Vec::new(),
            };
            store.save_project(&project)?;
        }
        Ok(store)
    }

    #[must_use]
    pub(crate) fn paths(&self) -> &StorePaths {
        &self.paths
    }

    pub(crate) fn load_project(&self) -> Result<ProjectRecord> {
        let path = self.paths.project_toml();
        let text = fs::read_to_string(&path)
            .with_context(|| format!("could not read {}", path.display()))?;
        wend_harness::from_toml(&text)
            .with_context(|| format!("could not parse {}", path.display()))
    }

    pub(crate) fn save_project(&self, project: &ProjectRecord) -> Result<()> {
        let text = wend_harness::to_toml(project).context("could not encode project.toml")?;
        write_atomic(&self.paths.project_toml(), text.as_bytes())
    }

    pub(crate) fn load_tasks(&self) -> Result<Vec<TaskRecord>> {
        let mut tasks = Vec::new();
        let entries = match fs::read_dir(self.paths.tasks_dir()) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(tasks),
            Err(err) => return Err(err).context("could not read tasks folder"),
        };
        for entry in entries {
            let entry = entry?;
            let path = entry.path().join("task.toml");
            if !path.is_file() {
                continue;
            }
            let text = fs::read_to_string(&path)
                .with_context(|| format!("could not read {}", path.display()))?;
            let task: TaskRecord = wend_harness::from_toml(&text)
                .with_context(|| format!("could not parse {}", path.display()))?;
            tasks.push(task);
        }
        tasks.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(tasks)
    }

    pub(crate) fn save_task(&self, task: &TaskRecord) -> Result<()> {
        let dir = self.paths.task_dir(&task.id);
        fs::create_dir_all(dir.join("inbox"))
            .with_context(|| format!("could not create {}", dir.display()))?;
        let text = wend_harness::to_toml(task).context("could not encode task.toml")?;
        write_atomic(&self.paths.task_toml(&task.id), text.as_bytes())
    }

    pub(crate) fn write_task_spec(&self, task_id: &str, spec: &str) -> Result<()> {
        let dir = self.paths.task_dir(task_id);
        fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        write_atomic(&self.paths.task_spec(task_id), spec.as_bytes())
    }

    pub(crate) fn load_inbox(&self, owner: &InboxOwner) -> Result<Vec<InboxItem>> {
        let mut items = Vec::new();
        let dir = self.paths.inbox_dir(owner);
        let entries = match fs::read_dir(&dir) {
            Ok(entries) => entries,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(items),
            Err(err) => {
                return Err(err).with_context(|| format!("could not read {}", dir.display()));
            }
        };
        for entry in entries {
            let path = entry?.path();
            if path.extension().and_then(|extension| extension.to_str()) != Some("toml") {
                continue;
            }
            let text = fs::read_to_string(&path)
                .with_context(|| format!("could not read {}", path.display()))?;
            let mut item: InboxItem = wend_harness::from_toml(&text)
                .with_context(|| format!("could not parse {}", path.display()))?;
            if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
                item.id = stem.into();
            }
            items.push(item);
        }
        items.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(items)
    }

    pub(crate) fn save_inbox_item(&self, owner: &InboxOwner, item: &InboxItem) -> Result<()> {
        let dir = self.paths.inbox_dir(owner);
        fs::create_dir_all(&dir).with_context(|| format!("could not create {}", dir.display()))?;
        let text = wend_harness::to_toml(item).context("could not encode inbox item")?;
        write_atomic(
            &self.paths.inbox_item_path(owner, &item.id),
            text.as_bytes(),
        )
    }

    /// Atomically writes a wisdom proposal Markdown file under `wisdom/inbox/<id>.md`.
    pub(crate) fn save_wisdom_proposal(&self, id: &str, content: &str) -> Result<PathBuf> {
        let path = self
            .paths
            .wisdom_dir()
            .join("inbox")
            .join(format!("{id}.md"));
        write_atomic(&path, content.as_bytes())?;
        Ok(path)
    }

    /// Allocates the next unused `run-<n>` folder under `runs_dir` so restarts never collide on
    /// existing `events.jsonl` logs.
    pub(crate) fn next_run_dir(runs_dir: &Path) -> PathBuf {
        let highest = fs::read_dir(runs_dir)
            .ok()
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let name = entry.file_name().into_string().ok()?;
                name.strip_prefix("run-")?.parse::<u64>().ok()
            })
            .max()
            .unwrap_or(0);
        runs_dir.join(format!("run-{}", highest + 1))
    }

    /// Appends one event line to `run_dir/events.jsonl`.
    pub(crate) fn append_event(run_dir: &Path, entry: &LoggedEvent) -> Result<()> {
        fs::create_dir_all(run_dir)
            .with_context(|| format!("could not create {}", run_dir.display()))?;
        let path = run_dir.join("events.jsonl");
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("could not open {}", path.display()))?;
        let line = wend_harness::format_event_line(entry);
        file.write_all(line.as_bytes())
            .with_context(|| format!("could not append to {}", path.display()))?;
        file.flush()
            .with_context(|| format!("could not flush {}", path.display()))
    }

    /// Replays `run_dir/events.jsonl` and atomically writes the derived `run_dir/state.md` view.
    pub(crate) fn refresh_state_md(run_dir: &Path, title: &str) -> Result<String> {
        let events_path = run_dir.join("events.jsonl");
        let raw = fs::read_to_string(&events_path).unwrap_or_default();
        let events = wend_harness::parse_events_jsonl(&raw);
        let rendered = wend_harness::render_state_md(title, &events);
        write_atomic(&run_dir.join("state.md"), rendered.as_bytes())?;
        Ok(rendered)
    }

    /// Binds `task_id` to a free pooled worktree (reusing an existing slot if available, or
    /// creating a new one under `worktree_root` and recording it in `project.toml`).
    pub(crate) fn acquire_worktree(&self, task_id: &str) -> Result<(usize, PathBuf)> {
        let mut project = self.load_project()?;
        if let Some(slot) = project.next_free_slot() {
            let record = project
                .worktrees
                .iter_mut()
                .find(|entry| entry.slot == slot)
                .context("free slot disappeared from project.toml")?;
            git::reset_worktree(&record.path, "HEAD")?;
            record.bound_task = Some(task_id.into());
            let path = record.path.to_path_buf();
            self.save_project(&project)?;
            return Ok((slot, path));
        }

        let slot = project.next_new_slot();
        let path = self.paths.worktree_slot(slot);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .with_context(|| format!("could not create {}", parent.display()))?;
        }
        git::create_worktree(&project.repo_root, &path, "HEAD")?;
        project.worktrees.push(WorktreeRecord {
            slot,
            path: path.as_path().into(),
            bound_task: Some(task_id.into()),
        });
        self.save_project(&project)?;
        Ok((slot, path))
    }

    /// Resets the worktree bound to `task_id` and returns it to the free pool in `project.toml`.
    pub(crate) fn release_worktree(&self, task_id: &str) -> Result<()> {
        let mut project = self.load_project()?;
        let Some(record) = project
            .worktrees
            .iter_mut()
            .find(|entry| entry.bound_task.as_deref() == Some(task_id))
        else {
            bail!("no worktree is bound to task {task_id}");
        };
        git::reset_worktree(&record.path, "HEAD")?;
        record.bound_task = None;
        self.save_project(&project)
    }
}

/// Writes `bytes` to a sibling temporary file and renames it into place so crashes never leave a
/// half-written TOML or Markdown file.
fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let parent = path
        .parent()
        .context("target path has no parent directory")?;
    fs::create_dir_all(parent).with_context(|| format!("could not create {}", parent.display()))?;
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("target path has no file name")?;
    let sequence = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let staged = parent.join(format!(".{name}.{}.{sequence}.tmp", process::id()));
    fs::write(&staged, bytes).with_context(|| format!("could not write {}", staged.display()))?;
    fs::rename(&staged, path).with_context(|| format!("could not replace {}", path.display()))
}

#[cfg(test)]
mod tests {
    use std::{env, process};

    use wend_harness::{Event, InboxStatus, TaskStatus};

    use super::*;

    fn temp_root(name: &str) -> PathBuf {
        let dir = env::temp_dir().join(format!("wend-store-{name}-{}", process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn init_repo(dir: &Path) -> RepositoryInfo {
        fs::create_dir_all(dir).unwrap();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "wend-test"],
            &["config", "user.email", "wend@example.com"],
        ] {
            let status = process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(status.success());
        }
        fs::write(dir.join(".gitignore"), "target/\n").unwrap();
        fs::write(dir.join("README.md"), "hi\n").unwrap();
        for args in [&["add", "."][..], &["commit", "-m", "init"]] {
            let status = process::Command::new("git")
                .args(args)
                .current_dir(dir)
                .status()
                .unwrap();
            assert!(status.success());
        }
        git::inspect(dir).unwrap()
    }

    #[test]
    fn store_persists_tasks_inboxes_events_and_reuses_pooled_worktrees() {
        let root = temp_root("roundtrip");
        let repo_dir = root.join("repo");
        let data_dir = root.join("data");
        let worktree_dir = root.join("worktrees");
        let repo = init_repo(&repo_dir);

        let store = DiskStore::open(&data_dir, &worktree_dir, &repo).unwrap();

        let task = TaskRecord {
            id: "t1".into(),
            title: "Add store".into(),
            status: TaskStatus::Approved,
            depends_on: Box::default(),
            owned_modules: ["store".into()].into(),
            hand_written: false,
            branch: Some("wend/t1".into()),
            runner: Some("agy".into()),
            model: None,
            bound_worktree: None,
        };
        store.save_task(&task).unwrap();
        store.write_task_spec("t1", "# Spec\nBuild it.\n").unwrap();
        assert_eq!(store.load_tasks().unwrap(), [task]);

        let item = InboxItem {
            id: "q1".into(),
            from: "worker:t1".into(),
            status: InboxStatus::Open,
            question: "Should we pin gix 0.90?".into(),
            options: ["Yes".into(), "No".into()].into(),
            multi: false,
            free_text: true,
            selected: Box::default(),
            answer: None,
        };
        store
            .save_inbox_item(&InboxOwner::Orchestra, &item)
            .unwrap();
        assert_eq!(store.load_inbox(&InboxOwner::Orchestra).unwrap(), [item]);

        let run_dir = store.paths().task_run_dir("t1", "run-1");
        DiskStore::append_event(
            &run_dir,
            &LoggedEvent {
                timestamp_ms: 10,
                event: Event::Started {
                    session: "s1".into(),
                },
            },
        )
        .unwrap();
        DiskStore::append_event(
            &run_dir,
            &LoggedEvent {
                timestamp_ms: 20,
                event: Event::Finished {
                    reply: "Done".into(),
                },
            },
        )
        .unwrap();
        let state = DiskStore::refresh_state_md(&run_dir, "t1").unwrap();
        assert!(state.contains("**Status:** finished"));
        assert!(state.contains("Done"));

        // Worktree pool starts at 0, allocates pool-0 on first task, reuses it after release
        let (slot_a, path_a) = store.acquire_worktree("t1").unwrap();
        assert_eq!(slot_a, 0);
        assert!(path_a.starts_with(&worktree_dir));
        fs::create_dir_all(path_a.join("target")).unwrap();
        fs::write(path_a.join("target/cached"), "warm").unwrap();

        let (slot_b, _) = store.acquire_worktree("t2").unwrap();
        assert_eq!(slot_b, 1, "parallel task grows the pool");

        store.release_worktree("t1").unwrap();
        let (slot_c, path_c) = store.acquire_worktree("t3").unwrap();
        assert_eq!(slot_c, 0, "reuses freed pool-0");
        assert!(path_c.join("target/cached").exists(), "target/ stayed warm");

        drop(fs::remove_dir_all(&root));
    }
}
