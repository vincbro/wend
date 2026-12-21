//! Background worker owned by `Router` that executes `Output::Harness` commands: `DiskStore`,
//! `git` worktree leasing, and ACP subprocesses (`agy`, `opencode`) with session resume.

use std::{
    collections::HashMap,
    env,
    fmt::Write as _,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{self, ChildStdin, ExitStatus, Stdio},
    sync::mpsc::{self, Receiver, Sender},
    thread,
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use az::SaturatingAs;
use wend_core::{
    config::{Harness as HarnessConfig, Runners},
    input::{HarnessInput, HarnessState, Input},
    output::HarnessOutput,
};
use wend_harness::{
    Access, Acp, AcpModelProbe, Driver, Effect, Event, Exit, InboxOwner, InboxStatus, LoggedEvent,
    McpServer, ModelTier, Orchestra, OrchestraFlow, PermissionPolicy, ProbeOutcome, Protocol, Run,
    RunId, Session, Status, Task, TaskStatus, Usage,
};

use crate::{
    git,
    store::{self, DiskStore},
};

/// Non-blocking handle to the background harness worker thread.
pub(crate) struct HarnessWorker {
    tx: Sender<HarnessOutput>,
}

impl HarnessWorker {
    pub(crate) fn new(
        config: HarnessConfig,
        runners: Runners,
        root: PathBuf,
        input: Sender<Input>,
    ) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || run_worker(&config, runners, &root, &rx, &input));
        Self { tx }
    }

    pub(crate) fn send(&self, output: HarnessOutput) {
        drop(self.tx.send(output));
    }
}

enum PipeMessage {
    Stdout(RunId, Box<[u8]>),
    Exited(RunId, Exit, Box<[u8]>),
    Failed(RunId, Box<str>),
}

struct ActiveRun {
    protocol: Box<dyn Protocol>,
    stdin: Option<ChildStdin>,
    run_dir: Box<Path>,
    title: Box<str>,
    bound_task: Option<Box<str>>,
    in_flight: bool,
}

struct WorkerState {
    store: Option<DiskStore>,
    branch: Option<Box<str>>,
    runner: Box<str>,
    runners: Runners,
    orchestra: Orchestra,
    active: HashMap<RunId, ActiveRun>,
    warm_orchestra: Option<RunId>,
    pipe_tx: Sender<PipeMessage>,
    input_tx: Sender<Input>,
}

fn run_worker(
    config: &HarnessConfig,
    runners: Runners,
    root: &Path,
    commands: &Receiver<HarnessOutput>,
    input_tx: &Sender<Input>,
) {
    let (pipe_tx, pipe_rx) = mpsc::channel();
    let mut state = WorkerState {
        store: None,
        branch: None,
        runner: config.runner.clone(),
        runners,
        orchestra: Orchestra::with_policy(PermissionPolicy::Interactive),
        active: HashMap::new(),
        warm_orchestra: None,
        pipe_tx,
        input_tx: input_tx.clone(),
    };
    let mut events = Vec::new();
    let mut outgoing = Vec::new();
    let mut effects = Vec::new();

    loop {
        drain_pipes(
            &pipe_rx,
            &mut state,
            &mut events,
            &mut outgoing,
            &mut effects,
        );
        let received = if state.active.is_empty() {
            commands
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            commands.recv_timeout(Duration::from_millis(20))
        };
        match received {
            Ok(command) => {
                if let Err(err) = handle_command(command, config, root, &mut state) {
                    send_input(
                        &state.input_tx,
                        HarnessInput::Error(format!("{err:#}").into()),
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
}

fn handle_command(
    command: HarnessOutput,
    config: &HarnessConfig,
    root: &Path,
    state: &mut WorkerState,
) -> Result<()> {
    match command {
        HarnessOutput::Init | HarnessOutput::RefreshState => {
            ensure_store(config, root, state)?;
            emit_state(state)?;
        }
        HarnessOutput::LoadTaskPreview(task_id) => {
            ensure_store(config, root, state)?;
            emit_task_preview(state, &task_id)?;
        }
        HarnessOutput::SendPrompt {
            flow,
            prompt,
            resume,
        } => handle_send_prompt(flow, &prompt, resume, config, root, state)?,
        HarnessOutput::ApproveTask(task_id) => {
            let store = state.store.as_ref().context("harness store unavailable")?;
            let mut tasks = store.load_tasks()?;
            if let Some(task) = tasks.iter_mut().find(|entry| entry.id == task_id) {
                task.status = TaskStatus::Approved;
                store.save_task(task)?;
            }
            emit_state(state)?;
        }
        HarnessOutput::DispatchTask(task_id) => dispatch_task(&task_id, state)?,
        HarnessOutput::ReplyPermission { run, reply } => {
            state.orchestra.record_reply(run, &reply);
            if let Some(entry) = state.active.get_mut(&run) {
                let mut outgoing = Vec::new();
                entry.protocol.reply(reply, &mut outgoing);
                send_outgoing(run, entry, &outgoing, &state.pipe_tx);
            }
        }
        HarnessOutput::SelectRunner(name) => {
            ensure_store(config, root, state)?;
            drop_warm_orchestra(state);
            state.runner = name.clone();
            if let Some(store) = &state.store {
                let mut project = store.load_project()?;
                project.runner = Some(name);
                store.save_project(&project)?;
            }
            emit_state(state)?;
        }
        HarnessOutput::SetModelOverride { tier, model } => {
            ensure_store(config, root, state)?;
            if tier == ModelTier::Orchestra {
                drop_warm_orchestra(state);
            }
            if let Some(store) = &state.store {
                let mut project = store.load_project()?;
                project.model_overrides.set(tier, model);
                store.save_project(&project)?;
            }
            emit_state(state)?;
        }
        HarnessOutput::AnswerInbox {
            item_id,
            selected,
            answer,
        } => {
            let store = state.store.as_ref().context("harness store unavailable")?;
            let mut items = store.load_inbox(&InboxOwner::User)?;
            if let Some(item) = items.iter_mut().find(|entry| entry.id == item_id) {
                item.selected = selected;
                item.answer = answer;
                item.status = InboxStatus::Answered;
                store.save_inbox_item(&InboxOwner::User, item)?;
            }
            emit_state(state)?;
        }
        HarnessOutput::CancelRun => {
            let mut outgoing = Vec::new();
            for (&run_id, entry) in &mut state.active {
                if entry.in_flight {
                    entry.protocol.cancel(&mut outgoing);
                    send_outgoing(run_id, entry, &outgoing, &state.pipe_tx);
                    outgoing.clear();
                }
            }
        }
        HarnessOutput::NewSession => {
            drop_warm_orchestra(state);
            emit_activity(state);
        }
        HarnessOutput::FetchModels { runner } => {
            spawn_model_probe(&runner, &state.runners, root, &state.input_tx);
        }
    }
    Ok(())
}

fn spawn_model_probe(runner_name: &str, runners: &Runners, root: &Path, input_tx: &Sender<Input>) {
    let (program, args): (Box<str>, Box<[Box<str>]>) =
        if let Some(profile) = runners.get(runner_name) {
            (profile.command.clone(), profile.args.clone())
        } else if runner_name == "opencode" {
            (Box::from("opencode"), Box::from([Box::from("acp")]))
        } else {
            (
                Box::from("agy"),
                Box::from([Box::from("acp"), Box::from("--stdio")]),
            )
        };
    let runner: Box<str> = runner_name.into();
    let dir = root.to_path_buf();
    let tx = input_tx.clone();
    thread::spawn(move || run_model_probe(&program, &args, &dir, runner, &tx));
}

fn run_model_probe(
    program: &str,
    args: &[Box<str>],
    dir: &Path,
    runner: Box<str>,
    tx: &Sender<Input>,
) {
    let Ok(mut child) = process::Command::new(program)
        .args(args.iter().map(AsRef::as_ref))
        .current_dir(dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    let (Some(mut stdin), Some(mut stdout)) = (child.stdin.take(), child.stdout.take()) else {
        drop(child.kill());
        drop(child.wait());
        return;
    };
    let mut probe = AcpModelProbe::new(dir);
    let mut outgoing = Vec::new();
    probe.start(&mut outgoing);
    if write_all_and_flush(&mut stdin, &outgoing) {
        outgoing.clear();
        let mut buf = [0u8; 4096];
        while let Ok(read) = stdout.read(&mut buf) {
            if read == 0 {
                break;
            }
            let outcome = probe.feed(&buf[..read], &mut outgoing);
            if !outgoing.is_empty() && !write_all_and_flush(&mut stdin, &outgoing) {
                break;
            }
            outgoing.clear();
            match outcome {
                ProbeOutcome::Pending => {}
                ProbeOutcome::Ready(groups) => {
                    send_input(tx, HarnessInput::Models { runner, groups });
                    break;
                }
                ProbeOutcome::Failed(_) => break,
            }
        }
    }
    drop(child.kill());
    drop(child.wait());
}

fn write_all_and_flush(stdin: &mut ChildStdin, bytes: &[u8]) -> bool {
    stdin.write_all(bytes).is_ok() && stdin.flush().is_ok()
}

fn handle_send_prompt(
    flow: OrchestraFlow,
    prompt: &str,
    resume: Option<Box<str>>,
    config: &HarnessConfig,
    root: &Path,
    state: &mut WorkerState,
) -> Result<()> {
    ensure_store(config, root, state)?;
    if resume.is_some() && try_send_warm_prompt(state, prompt) {
        emit_activity(state);
        return Ok(());
    }
    drop_warm_orchestra(state);
    let store = state.store.as_ref().context("harness store unavailable")?;
    let project = store.load_project()?;
    let mut task = Task::new(prompt, &project.repo_root);
    task.access = Access::ReadOnly;
    task.mcp_servers = wend_mcp_servers(&project.repo_root);
    task.model = resolve_tier_model(
        project.model_overrides.get(ModelTier::Orchestra),
        state
            .runners
            .get(&state.runner)
            .and_then(|profile| profile.orchestra_model()),
    );
    if let Some(session_id) = resume {
        task.session = Session::Resume(session_id);
    }
    let runs_root = store.paths().project_dir().join("orchestra").join("runs");
    let run_dir = DiskStore::next_run_dir(&runs_root);
    let run_id = launch_run(state, task, &run_dir, &format!("Orchestra {flow:?}"), None);
    state.warm_orchestra = Some(run_id);
    Ok(())
}

fn dispatch_task(task_id: &str, state: &mut WorkerState) -> Result<()> {
    let store = state.store.as_ref().context("harness store unavailable")?;
    let (slot, worktree_path) = store.acquire_worktree(task_id)?;
    let mut tasks = store.load_tasks()?;
    let mut task_model = None;
    if let Some(record) = tasks.iter_mut().find(|entry| &*entry.id == task_id) {
        record.status = TaskStatus::Running;
        record.bound_worktree = Some(slot);
        task_model.clone_from(&record.model);
        store.save_task(record)?;
    }
    let project = store.load_project()?;
    let mut spec = fs::read_to_string(store.paths().task_spec(task_id))
        .unwrap_or_else(|_| format!("Work on task {task_id}."));
    if let Some(worker_model) = resolve_tier_model(
        project.model_overrides.get(ModelTier::Worker),
        state
            .runners
            .get(&state.runner)
            .and_then(|profile| profile.worker_model()),
    ) {
        let _ = write!(
            spec,
            "\n\nPreferred subagent worker model: `{worker_model}`.\n"
        );
    }
    let mut task = Task::new(&spec, &worktree_path);
    task.access = Access::Full;
    task.mcp_servers = wend_mcp_servers(&project.repo_root);
    task.model = task_model.or_else(|| {
        resolve_tier_model(
            project.model_overrides.get(ModelTier::Task),
            state
                .runners
                .get(&state.runner)
                .and_then(|profile| profile.task_model()),
        )
    });
    let runs_root = store.paths().task_dir(task_id).join("runs");
    let run_dir = DiskStore::next_run_dir(&runs_root);
    launch_run(
        state,
        task,
        &run_dir,
        &format!("Task {task_id}"),
        Some(task_id),
    );
    emit_state(state)
}

fn ensure_store(config: &HarnessConfig, root: &Path, state: &mut WorkerState) -> Result<()> {
    if state.store.is_some() {
        return Ok(());
    }
    let repo = git::inspect(root)?;
    let data_dir = store::resolve_data_dir()?;
    let worktree_root = store::resolve_worktree_root(config.worktree_dir.as_deref(), &repo.root);
    let store = DiskStore::open(&data_dir, &worktree_root, &repo)?;
    if let Ok(project) = store.load_project()
        && let Some(saved_runner) = project.runner
    {
        state.runner = saved_runner;
    }
    state.branch = repo.head_branch;
    state.store = Some(store);
    Ok(())
}

fn emit_state(state: &WorkerState) -> Result<()> {
    let Some(store) = &state.store else {
        return Ok(());
    };
    send_input(
        &state.input_tx,
        HarnessInput::State(Box::new(HarnessState {
            project: store.load_project()?,
            branch: state.branch.clone(),
            runner: state.runner.clone(),
            tasks: store.load_tasks()?.into_boxed_slice(),
            inbox: store.load_inbox(&InboxOwner::User)?.into_boxed_slice(),
        })),
    );
    Ok(())
}

fn launch_run(
    state: &mut WorkerState,
    task: Task,
    run_dir: &Path,
    title: &str,
    bound_task: Option<&str>,
) -> RunId {
    let mut effects = Vec::new();
    let run = state.orchestra.submit(&state.runner, task, &mut effects);
    for effect in effects.drain(..) {
        if let Effect::Start {
            run: effect_run,
            runner,
            task,
        } = effect
        {
            debug_assert_eq!(effect_run, run, "submit returns the id of its start effect");
            spawn_acp(state, run, &runner, &task, run_dir, title, bound_task);
        }
    }
    emit_activity(state);
    run
}

fn spawn_acp(
    state: &mut WorkerState,
    run: RunId,
    runner: &str,
    task: &Task,
    run_dir: &Path,
    title: &str,
    bound_task: Option<&str>,
) {
    let Some(profile) = state.runners.get(runner) else {
        drop(state.pipe_tx.send(PipeMessage::Failed(
            run,
            format!("no runner profile named `{runner}` in [runners]").into(),
        )));
        return;
    };
    let driver = Acp::from_profile(runner, &profile.command, &profile.args);
    let command = match driver.command(task) {
        Ok(command) => command,
        Err(err) => {
            drop(
                state
                    .pipe_tx
                    .send(PipeMessage::Failed(run, err.to_string().into())),
            );
            return;
        }
    };
    let mut child = match process::Command::new(&*command.program)
        .args(command.arguments.iter().map(|arg| &**arg))
        .envs(
            command
                .environment
                .iter()
                .map(|(name, value)| (&**name, &**value)),
        )
        .current_dir(&command.directory)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(child) => child,
        Err(err) => {
            drop(state.pipe_tx.send(PipeMessage::Failed(
                run,
                format!("could not start {}: {err}", command.program).into(),
            )));
            return;
        }
    };
    let stdin = child.stdin.take();
    let (Some(stdout), Some(stderr)) = (child.stdout.take(), child.stderr.take()) else {
        drop(
            state
                .pipe_tx
                .send(PipeMessage::Failed(run, "pipes unavailable".into())),
        );
        return;
    };

    let mut protocol = driver.protocol(task);
    let mut outgoing = Vec::new();
    protocol.start(&mut outgoing);
    let mut entry = ActiveRun {
        protocol,
        stdin,
        run_dir: run_dir.into(),
        title: title.into(),
        bound_task: bound_task.map(Box::from),
        in_flight: true,
    };
    send_outgoing(run, &mut entry, &outgoing, &state.pipe_tx);
    state.active.insert(run, entry);

    let tx = state.pipe_tx.clone();
    thread::spawn(move || read_child(run, child, stdout, stderr, &tx));
}

fn drain_pipes(
    rx: &Receiver<PipeMessage>,
    state: &mut WorkerState,
    events: &mut Vec<Event>,
    outgoing: &mut Vec<u8>,
    effects: &mut Vec<Effect>,
) {
    let mut changed = false;

    while let Ok(message) = rx.try_recv() {
        changed = true;
        let run_id = match message {
            PipeMessage::Stdout(run_id, bytes) => {
                if let Some(entry) = state.active.get_mut(&run_id) {
                    entry.protocol.feed(&bytes, events, outgoing);
                    send_outgoing(run_id, entry, outgoing, &state.pipe_tx);
                }
                run_id
            }
            PipeMessage::Exited(run_id, exit, stderr) => {
                if state.warm_orchestra == Some(run_id) {
                    state.warm_orchestra = None;
                }
                if let Some(mut entry) = state.active.remove(&run_id) {
                    entry.protocol.finish(exit, &stderr, events);
                    let succeeded = exit == Exit::Code(0);
                    finish_bound_task(state, &entry, succeeded);
                }
                run_id
            }
            PipeMessage::Failed(run_id, why) => {
                if state.warm_orchestra == Some(run_id) {
                    state.warm_orchestra = None;
                }
                if let Some(entry) = state.active.remove(&run_id) {
                    finish_bound_task(state, &entry, false);
                }
                events.clear();
                events.push(Event::Failed(why));
                run_id
            }
        };

        for event in events.drain(..) {
            handle_run_event(run_id, event, state, effects, outgoing);
        }
        if state.orchestra.run(run_id).is_some_and(Run::is_over) {
            finalize_run(state, run_id);
        }
    }

    if changed {
        emit_activity(state);
    }
}

fn finalize_run(state: &mut WorkerState, run_id: RunId) {
    let succeeded = state
        .orchestra
        .run(run_id)
        .is_some_and(|run| *run.status() == Status::Finished);
    if state.warm_orchestra == Some(run_id) {
        if let Some(entry) = state.active.get(&run_id)
            && let Err(err) = DiskStore::refresh_state_md(&entry.run_dir, &entry.title)
        {
            send_input(
                &state.input_tx,
                HarnessInput::Error(format!("{err:#}").into()),
            );
        }
        return;
    }
    if let Some(entry) = state.active.remove(&run_id) {
        if let Err(err) = DiskStore::refresh_state_md(&entry.run_dir, &entry.title) {
            send_input(
                &state.input_tx,
                HarnessInput::Error(format!("{err:#}").into()),
            );
        }
        finish_bound_task(state, &entry, succeeded);
    }
}

fn handle_run_event(
    run_id: RunId,
    event: Event,
    state: &mut WorkerState,
    effects: &mut Vec<Effect>,
    outgoing: &mut Vec<u8>,
) {
    if let Some(entry) = state.active.get(&run_id) {
        let logged = LoggedEvent {
            timestamp_ms: now_millis(),
            event: event.clone(),
        };
        if let Err(err) = DiskStore::append_event(&entry.run_dir, &logged) {
            send_input(
                &state.input_tx,
                HarnessInput::Error(format!("{err:#}").into()),
            );
        }
    }
    let is_orchestra = state
        .active
        .get(&run_id)
        .is_some_and(|entry| entry.bound_task.is_none());
    let refresh_store = matches!(event, Event::ToolResult { .. } | Event::Finished { .. });
    if !matches!(event, Event::NeedsInput(_)) {
        send_input(
            &state.input_tx,
            HarnessInput::Event {
                run: run_id,
                is_orchestra,
                event: event.clone(),
            },
        );
    }
    if let Event::Usage(usage) = &event {
        record_usage(state, run_id, Some(*usage), false);
    } else if matches!(event, Event::Finished { .. } | Event::Failed(_)) {
        if let Some(entry) = state.active.get_mut(&run_id) {
            entry.in_flight = false;
        }
        if matches!(event, Event::Finished { .. }) {
            record_usage(state, run_id, None, true);
        }
    }
    state.orchestra.event(run_id, event, effects);
    for effect in effects.drain(..) {
        match effect {
            Effect::Reply { run, reply } => {
                if let Some(entry) = state.active.get_mut(&run) {
                    entry.protocol.reply(reply, outgoing);
                    send_outgoing(run, entry, outgoing, &state.pipe_tx);
                }
            }
            Effect::AskUser { run, request } => {
                send_input(
                    &state.input_tx,
                    HarnessInput::Event {
                        run,
                        is_orchestra,
                        event: Event::NeedsInput(request),
                    },
                );
            }
            Effect::Start { .. } => {}
        }
    }
    if refresh_store {
        drop(emit_state(state));
    }
}

fn resolve_tier_model(
    override_model: Option<&str>,
    profile_model: Option<&str>,
) -> Option<Box<str>> {
    override_model.or(profile_model).map(Box::from)
}

fn record_usage(state: &WorkerState, run_id: RunId, usage: Option<Usage>, finished: bool) {
    let (Some(store), Some(run)) = (&state.store, state.orchestra.run(run_id)) else {
        return;
    };
    let Ok(mut project) = store.load_project() else {
        return;
    };
    let entry = project
        .runner_usage
        .entry(Box::from(run.runner()))
        .or_default();
    if let Some(usage) = usage {
        entry.input_tokens = entry.input_tokens.saturating_add(usage.input_tokens);
        entry.output_tokens = entry.output_tokens.saturating_add(usage.output_tokens);
    }
    if finished {
        entry.runs = entry.runs.saturating_add(1);
    }
    if store.save_project(&project).is_ok() {
        drop(emit_state(state));
    }
}

fn finish_bound_task(state: &WorkerState, entry: &ActiveRun, succeeded: bool) {
    let (Some(store), Some(task_id)) = (&state.store, entry.bound_task.as_deref()) else {
        return;
    };
    if let Err(err) = store.release_worktree(task_id) {
        send_input(
            &state.input_tx,
            HarnessInput::Error(format!("{err:#}").into()),
        );
    }
    if let Ok(mut tasks) = store.load_tasks()
        && let Some(record) = tasks.iter_mut().find(|task| &*task.id == task_id)
    {
        record.status = if succeeded {
            TaskStatus::InReview
        } else {
            TaskStatus::Approved
        };
        record.bound_worktree = None;
        if let Err(err) = store.save_task(record) {
            send_input(
                &state.input_tx,
                HarnessInput::Error(format!("{err:#}").into()),
            );
        }
    }
    drop(emit_state(state));
}

fn emit_activity(state: &WorkerState) {
    let active_runs = state
        .active
        .values()
        .filter(|entry| entry.in_flight)
        .count();
    let active_subagents: usize = state
        .orchestra
        .runs()
        .iter()
        .filter(|run| !run.is_over())
        .map(Run::active_subagents)
        .sum();
    send_input(
        &state.input_tx,
        HarnessInput::Activity {
            active_runs,
            active_subagents,
        },
    );
}

fn try_send_warm_prompt(state: &mut WorkerState, prompt: &str) -> bool {
    let Some(run_id) = state.warm_orchestra else {
        return false;
    };
    let Some(entry) = state.active.get_mut(&run_id) else {
        state.warm_orchestra = None;
        return false;
    };
    if entry.in_flight || entry.stdin.is_none() {
        return false;
    }
    let mut outgoing = Vec::new();
    if !entry.protocol.send_prompt(prompt, &mut outgoing) {
        return false;
    }
    entry.in_flight = true;
    send_outgoing(run_id, entry, &outgoing, &state.pipe_tx);
    state.orchestra.reopen(run_id);
    true
}

fn drop_warm_orchestra(state: &mut WorkerState) {
    if let Some(run_id) = state.warm_orchestra.take()
        && let Some(mut entry) = state.active.remove(&run_id)
    {
        let mut outgoing = Vec::new();
        entry.protocol.cancel(&mut outgoing);
        send_outgoing(run_id, &mut entry, &outgoing, &state.pipe_tx);
    }
}

fn emit_task_preview(state: &WorkerState, task_id: &str) -> Result<()> {
    let Some(store) = &state.store else {
        return Ok(());
    };
    let tasks = store.load_tasks()?;
    let Some(task) = tasks.iter().find(|entry| &*entry.id == task_id) else {
        send_input(
            &state.input_tx,
            HarnessInput::TaskPreview {
                task_id: task_id.into(),
                markdown: format!("# {task_id}\n\n_Task not found on disk._\n").into(),
            },
        );
        return Ok(());
    };
    let mut markdown = String::new();
    let _ = writeln!(markdown, "# {}\n", task.id);
    if !task.title.trim().is_empty() {
        let _ = writeln!(markdown, "{}\n", task.title.trim());
    }
    let _ = writeln!(markdown, "- **Status:** `{:?}`", task.status);
    if !task.depends_on.is_empty() {
        let _ = writeln!(markdown, "- **Depends on:** {}", task.depends_on.join(", "));
    }
    if !task.owned_modules.is_empty() {
        let _ = writeln!(
            markdown,
            "- **Owned modules:** {}",
            task.owned_modules.join(", ")
        );
    }
    if let Some(slot) = task.bound_worktree {
        let _ = writeln!(markdown, "- **Worktree slot:** `pool-{slot}`");
    }
    if task.hand_written {
        let _ = writeln!(markdown, "- **Mode:** hand-written");
    }
    let spec = fs::read_to_string(store.paths().task_spec(task_id)).unwrap_or_default();
    if !spec.trim().is_empty() {
        let _ = write!(markdown, "\n---\n\n## Spec\n\n{}\n", spec.trim());
    }
    let result = fs::read_to_string(store.paths().task_result(task_id)).unwrap_or_default();
    if !result.trim().is_empty() {
        let _ = write!(markdown, "\n---\n\n## Result\n\n{}\n", result.trim());
    }
    send_input(
        &state.input_tx,
        HarnessInput::TaskPreview {
            task_id: task_id.into(),
            markdown: markdown.into(),
        },
    );
    Ok(())
}

fn wend_mcp_servers(repo_root: &Path) -> Box<[McpServer]> {
    let Ok(executable) = env::current_exe() else {
        return Box::default();
    };
    let Some(command) = executable.to_str() else {
        return Box::default();
    };
    let Some(root) = repo_root.to_str() else {
        return Box::default();
    };
    [McpServer {
        name: "wend".into(),
        command: command.into(),
        args: ["mcp".into(), "--root".into(), root.into()].into(),
    }]
    .into()
}

fn send_input(tx: &Sender<Input>, input: HarnessInput) {
    drop(tx.send(Input::Harness(Box::new(input))));
}

fn read_child(
    run: RunId,
    mut child: process::Child,
    mut stdout: process::ChildStdout,
    mut stderr: process::ChildStderr,
    tx: &Sender<PipeMessage>,
) {
    let errors = thread::spawn(move || {
        let mut text = Vec::new();
        stderr.read_to_end(&mut text).map(|_| text)
    });
    let mut buf = [0; 4096];
    loop {
        match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => {
                if tx
                    .send(PipeMessage::Stdout(run, buf[..read].into()))
                    .is_err()
                {
                    drop(child.kill());
                    drop(child.wait());
                    return;
                }
            }
            Err(err) => {
                drop(child.kill());
                drop(child.wait());
                drop(tx.send(PipeMessage::Failed(
                    run,
                    format!("read error: {err}").into(),
                )));
                return;
            }
        }
    }
    let status = match child.wait() {
        Ok(status) => status,
        Err(err) => {
            drop(tx.send(PipeMessage::Failed(
                run,
                format!("wait error: {err}").into(),
            )));
            return;
        }
    };
    let stderr_bytes = errors.join().ok().and_then(Result::ok).unwrap_or_default();
    drop(tx.send(PipeMessage::Exited(
        run,
        exit(status),
        stderr_bytes.into_boxed_slice(),
    )));
}

fn send_outgoing(
    run_id: RunId,
    entry: &mut ActiveRun,
    outgoing: &[u8],
    pipe_tx: &Sender<PipeMessage>,
) {
    if outgoing.is_empty() {
        return;
    }
    if let Some(stdin) = entry.stdin.as_mut()
        && let Err(err) = stdin.write_all(outgoing).and_then(|()| stdin.flush())
    {
        entry.stdin = None;
        entry.in_flight = false;
        drop(pipe_tx.send(PipeMessage::Failed(
            run_id,
            format!("failed to write to agent stdin: {err}").into(),
        )));
    }
}

fn exit(status: ExitStatus) -> Exit {
    status.code().map_or(Exit::Killed, Exit::Code)
}

fn now_millis() -> u64 {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |duration| duration.as_millis());
    millis.saturating_as()
}
