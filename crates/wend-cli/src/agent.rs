//! `wend agent`: runs a task on an ACP agent, through the orchestra.
//!
//! This is the frontend's half of `wend-harness`, which runs nothing: it
//! does what the orchestra asks (start a task on a driver, send a reply), pipes the process's
//! stdin and stdout through the driver's [`Protocol`], and feeds the resulting events back to
//! the orchestra. It decides nothing, so a decision that comes up here belongs in the orchestra.
//!
//! The agent is left in wend's process group, so Ctrl-C in the terminal stops both.

use std::{
    collections::HashMap,
    env,
    io::{self, Read, Write},
    process::{self, ChildStdin, ExitStatus, Stdio},
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread,
};

use anyhow::{Context, Result, anyhow, bail};
use wend_harness::{
    Access, Acp, Driver, Effect, Event, Exit, Orchestra, Protocol, Run, RunId, Status, Task,
};

/// What `wend agent` was asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) runner: Box<str>,
    pub(crate) prompt: Box<str>,
    pub(crate) model: Option<Box<str>>,
    pub(crate) access: Access,
}

type Drivers = [Arc<dyn Driver + Send + Sync>];

enum PipeMessage {
    Stdout(RunId, Box<[u8]>),
    Exited(RunId, Exit, Box<[u8]>),
    Failed(RunId, Box<str>),
}

struct ActiveRun {
    protocol: Box<dyn Protocol>,
    stdin: Option<ChildStdin>,
}

/// Runs the request in the folder wend was started in, and writes what the agent says to the
/// output as it says it.
pub(crate) fn run(request: &Request) -> Result<()> {
    let drivers: [Arc<dyn Driver + Send + Sync>; 2] =
        [Arc::new(Acp::agy()), Arc::new(Acp::opencode())];
    let mut task = Task::new(
        &request.prompt,
        &env::current_dir().context("could not tell which folder wend is in")?,
    );
    task.model.clone_from(&request.model);
    task.access = request.access;

    let orchestra = execute(&drivers, &request.runner, task, &mut io::stdout().lock())?;
    match orchestra.runs().first().map(Run::status) {
        Some(Status::Failed(why)) => bail!("the agent failed: {why}"),
        Some(Status::Finished) => Ok(()),
        Some(Status::Running) | None => Err(anyhow!("the agent did not say how it ended")),
    }
}

/// Submits `task` to the orchestra and does what it asks until every run has ended, showing the
/// events of each as they come.
fn execute(drivers: &Drivers, runner: &str, task: Task, out: &mut impl Write) -> Result<Orchestra> {
    let mut orchestra = Orchestra::new();
    let mut effects = Vec::new();
    let mut active: HashMap<RunId, ActiveRun> = HashMap::new();
    let (tx, rx) = mpsc::channel();

    orchestra.submit(runner, task, &mut effects);
    run_effects(&mut effects, drivers, &mut active, &tx);

    let mut events = Vec::new();
    let mut outgoing = Vec::new();
    while !orchestra.is_idle() {
        let message = rx
            .recv()
            .map_err(|_| anyhow!("an agent stopped without saying so"))?;
        handle_pipe(
            message,
            &mut orchestra,
            drivers,
            &mut active,
            &tx,
            &mut events,
            &mut outgoing,
            out,
        )?;
    }
    Ok(orchestra)
}

#[allow(
    clippy::too_many_arguments,
    reason = "reuses event/outgoing scratch buffers in the single event loop"
)]
fn handle_pipe(
    message: PipeMessage,
    orchestra: &mut Orchestra,
    drivers: &Drivers,
    active: &mut HashMap<RunId, ActiveRun>,
    tx: &Sender<PipeMessage>,
    events: &mut Vec<Event>,
    outgoing: &mut Vec<u8>,
    out: &mut impl Write,
) -> Result<()> {
    let run_id = match message {
        PipeMessage::Stdout(run_id, bytes) => {
            if let Some(entry) = active.get_mut(&run_id) {
                entry.protocol.feed(&bytes, events, outgoing);
                send_outgoing(entry, outgoing);
            }
            run_id
        }
        PipeMessage::Exited(run_id, exit, stderr) => {
            if let Some(mut entry) = active.remove(&run_id) {
                entry.protocol.finish(exit, &stderr, events);
            }
            run_id
        }
        PipeMessage::Failed(run_id, why) => {
            active.remove(&run_id);
            events.clear();
            events.push(Event::Failed(why));
            run_id
        }
    };

    let mut effects = Vec::new();
    for event in events.drain(..) {
        show(out, &event)?;
        orchestra.event(run_id, event, &mut effects);
        run_effects(&mut effects, drivers, active, tx);
    }
    if orchestra.run(run_id).is_some_and(Run::is_over) {
        // Closing stdin tells the ACP server to shut down cleanly once the turn ends
        active.remove(&run_id);
    }
    Ok(())
}

fn run_effects(
    effects: &mut Vec<Effect>,
    drivers: &Drivers,
    active: &mut HashMap<RunId, ActiveRun>,
    tx: &Sender<PipeMessage>,
) {
    let mut outgoing = Vec::new();
    for effect in effects.drain(..) {
        match effect {
            Effect::Start { run, runner, task } => {
                start_run(run, &runner, &task, drivers, active, tx);
            }
            Effect::Reply { run, reply } => {
                if let Some(entry) = active.get_mut(&run) {
                    entry.protocol.reply(reply, &mut outgoing);
                    send_outgoing(entry, &outgoing);
                }
            }
            Effect::AskUser { .. } => {}
        }
    }
}

fn start_run(
    run: RunId,
    runner: &str,
    task: &Task,
    drivers: &Drivers,
    active: &mut HashMap<RunId, ActiveRun>,
    tx: &Sender<PipeMessage>,
) {
    let Some(driver) = drivers.iter().find(|driver| driver.name() == runner) else {
        drop(tx.send(PipeMessage::Failed(
            run,
            format!("there is no runner named {runner}").into(),
        )));
        return;
    };
    let command = match driver.command(task) {
        Ok(command) => command,
        Err(err) => {
            drop(tx.send(PipeMessage::Failed(run, err.to_string().into())));
            return;
        }
    };
    let mut child = match process::Command::new(&*command.program)
        .args(command.arguments.iter().map(|argument| &**argument))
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
            drop(tx.send(PipeMessage::Failed(
                run,
                format!("could not start {}: {err}", command.program).into(),
            )));
            return;
        }
    };

    let stdin = child.stdin.take();
    let Some(stdout) = child.stdout.take() else {
        drop(tx.send(PipeMessage::Failed(run, "its output is not piped".into())));
        return;
    };
    let Some(stderr) = child.stderr.take() else {
        drop(tx.send(PipeMessage::Failed(
            run,
            "its error output is not piped".into(),
        )));
        return;
    };

    let mut protocol = driver.protocol(task);
    let mut outgoing = Vec::new();
    protocol.start(&mut outgoing);
    let mut entry = ActiveRun { protocol, stdin };
    send_outgoing(&mut entry, &outgoing);
    active.insert(run, entry);

    let tx = tx.clone();
    thread::spawn(move || read_child(run, child, stdout, stderr, &tx));
}

fn read_child(
    run: RunId,
    mut child: process::Child,
    mut stdout: process::ChildStdout,
    mut stderr: process::ChildStderr,
    tx: &Sender<PipeMessage>,
) {
    // Read on a thread of its own, so a full pipe never holds the command up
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
                    format!("could not read the agent's output: {err}").into(),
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
                format!("could not wait for the agent: {err}").into(),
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

fn send_outgoing(entry: &mut ActiveRun, outgoing: &[u8]) {
    if outgoing.is_empty() {
        return;
    }
    if let Some(stdin) = entry.stdin.as_mut()
        && (stdin.write_all(outgoing).is_err() || stdin.flush().is_err())
    {
        entry.stdin = None;
    }
}

fn exit(status: ExitStatus) -> Exit {
    status.code().map_or(Exit::Killed, Exit::Code)
}

/// Writes what the user is shown of an event: the text as it comes, and a line for each tool and
/// for what the run used.
fn show(out: &mut impl Write, event: &Event) -> io::Result<()> {
    match event {
        Event::Text(text) => write!(out, "{text}")?,
        Event::Tool { name, input, .. } => writeln!(out, "\n[{name} {input}]")?,
        Event::ToolResult { is_error: true, .. } => writeln!(out, "[the tool failed]")?,
        Event::NeedsInput(request) => writeln!(out, "\n[input requested: {}]", request.prompt)?,
        // Said by `run` once the run has ended, and nothing a user needs of the rest
        Event::Started { .. }
        | Event::Thinking(_)
        | Event::Subagent { .. }
        | Event::ToolResult {
            is_error: false, ..
        }
        | Event::Failed(_) => {}
        Event::Usage(usage) => writeln!(
            out,
            "\n[{} tokens in, {} out]",
            usage.input_tokens, usage.output_tokens
        )?,
        Event::Finished { .. } => writeln!(out)?,
    }
    out.flush()
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::PermissionsExt};

    use super::*;

    /// A shell script that stands in for an ACP agent.
    fn fake(name: &str, body: &str) -> Arc<dyn Driver + Send + Sync> {
        let folder = env::temp_dir().join(format!("wend-agent-{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join("acp-agent");
        fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Arc::new(Acp::new("agy", program.to_str().unwrap(), &[]))
    }

    fn task() -> Task {
        Task::new("hi", &env::temp_dir())
    }

    fn run_on(driver: Arc<dyn Driver + Send + Sync>, task: Task) -> (Orchestra, String) {
        let mut out = Vec::new();
        let orchestra = execute(&[driver], "agy", task, &mut out).unwrap();
        (orchestra, String::from_utf8(out).unwrap())
    }

    #[test]
    fn an_acp_turn_with_a_permission_request_completes() {
        let script = r#"
read -r _init
printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _new
printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}'
read -r _prompt
printf '%s\n' '{"jsonrpc":"2.0","id":9,"method":"session/request_permission","params":{"sessionId":"s1","toolCall":{"toolCallId":"c1","title":"Edit main.rs"},"options":[{"optionId":"allow-1","name":"Allow once","kind":"allow_once"}]}}'
read -r reply
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"hello from acp"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
"#;
        let driver = fake("acp-turn", script);
        let mut task = task();
        task.access = Access::Full;
        let (orchestra, shown) = run_on(driver, task);

        let run = &orchestra.runs()[0];
        assert_eq!(run.status(), &Status::Finished);
        assert_eq!(run.reply(), "hello from acp");
        assert_eq!(run.session(), Some("s1"));
        assert!(shown.contains("hello from acp"), "{shown}");
    }

    #[test]
    fn a_command_that_dies_before_it_answers_fails_with_what_it_said() {
        let driver = fake("dies", "echo 'not logged in' >&2; exit 3");
        let (orchestra, _) = run_on(driver, task());

        let Status::Failed(why) = orchestra.runs()[0].status() else {
            panic!("it failed");
        };
        assert!(
            why.contains("code 3") && why.contains("not logged in"),
            "{why}"
        );
    }

    #[test]
    fn a_program_that_is_not_there_fails_the_run() {
        let driver = Arc::new(Acp::new("agy", "/no/such/program", &[]));
        let (orchestra, _) = run_on(driver, task());

        let Status::Failed(why) = orchestra.runs()[0].status() else {
            panic!("it failed");
        };
        assert!(why.contains("could not start /no/such/program"), "{why}");
    }

    #[test]
    fn a_runner_that_is_not_known_fails_the_run() {
        let mut out = Vec::new();
        let orchestra = execute(&[], "agy", task(), &mut out).unwrap();

        assert_eq!(
            orchestra.runs()[0].status(),
            &Status::Failed("there is no runner named agy".into())
        );
    }
}
