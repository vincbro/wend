//! `wend agent`: runs a task on an agent CLI, through the orchestra.
//!
//! This is the frontend's half of `wend-orchestra` and `wend-harness`, which run nothing: it
//! does what the orchestra asks (start this task on that runner), runs the command of the
//! runner's driver, and gives what the command prints to the driver's parser and its events to
//! the orchestra. It decides nothing, so a decision that comes up here belongs in the orchestra.
//!
//! The agent is left in wend's process group, so Ctrl-C in the terminal stops both.

use std::{
    env,
    io::{self, Read, Write},
    process::{self, ExitStatus, Stdio},
    sync::{
        Arc,
        mpsc::{self, Sender},
    },
    thread,
};

use anyhow::{Context, Result, anyhow, bail};
use wend_claude::Claude;
use wend_harness::{Access, Driver, Event, Exit, Task};
use wend_orchestra::{Effect, Orchestra, Run, RunId, Status};

/// What `wend agent` was asked.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Request {
    pub(crate) prompt: Box<str>,
    pub(crate) model: Option<Box<str>>,
    pub(crate) access: Access,
}

type Drivers = [Arc<dyn Driver + Send + Sync>];

/// Runs the request in the folder wend was started in, and writes what the agent says to the
/// output as it says it.
pub(crate) fn run(request: &Request) -> Result<()> {
    let drivers: [Arc<dyn Driver + Send + Sync>; 1] = [Arc::new(Claude::default())];
    let mut task = Task::new(
        &request.prompt,
        &env::current_dir().context("could not tell which folder wend is in")?,
    );
    task.model.clone_from(&request.model);
    task.access = request.access;

    let orchestra = execute(&drivers, "claude", task, &mut io::stdout().lock())?;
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
    let (tx, rx) = mpsc::channel();

    orchestra.submit(runner, task, &mut effects);
    for effect in effects.drain(..) {
        start(effect, drivers, &tx);
    }
    // Every run ends by sending an event that says so, and nothing starts a run later, so what
    // is left of the channel closing is a thread that ended without it
    drop(tx);

    while !orchestra.is_idle() {
        let (run, event) = rx
            .recv()
            .map_err(|_| anyhow!("an agent stopped without saying so"))?;
        show(out, &event)?;
        orchestra.event(run, event);
    }
    Ok(orchestra)
}

/// Starts the run on a thread of its own, which sends the events of it back.
fn start(effect: Effect, drivers: &Drivers, tx: &Sender<(RunId, Event)>) {
    let Effect::Start { run, runner, task } = effect;
    let driver = drivers
        .iter()
        .find(|driver| driver.name() == &*runner)
        .cloned();
    let tx = tx.clone();
    thread::spawn(move || {
        let failed = match driver {
            None => Some(anyhow!("there is no runner named {runner}")),
            Some(driver) => drive(&*driver, &task, &mut |event| {
                // The receiver is gone when wend is ending, and there is nobody to tell
                drop(tx.send((run, event)));
            })
            .err(),
        };
        if let Some(error) = failed {
            drop(tx.send((run, Event::Failed(format!("{error:#}").into()))));
        }
    });
}

/// Runs the driver's command for `task` to the end, and calls `emit` with each event as the
/// parser makes it. It ends with an event that says how the run ended, unless it returns an
/// error, which says why it could not run it.
fn drive(driver: &dyn Driver, task: &Task, emit: &mut impl FnMut(Event)) -> Result<()> {
    let command = driver.command(task)?;
    let mut child = process::Command::new(&*command.program)
        .args(command.arguments.iter().map(|argument| &**argument))
        .envs(
            command
                .environment
                .iter()
                .map(|(name, value)| (&**name, &**value)),
        )
        .current_dir(&command.directory)
        .stdin(if command.input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .with_context(|| format!("could not start {}", command.program))?;
    let mut stdout = child.stdout.take().context("its output is piped")?;
    let mut stderr = child.stderr.take().context("its error output is piped")?;
    // Read on a thread of its own, so a full pipe never holds the command up
    let errors = thread::spawn(move || {
        let mut text = Vec::new();
        stderr.read_to_end(&mut text).map(|_| text)
    });
    if let (Some(input), Some(mut stdin)) = (&command.input, child.stdin.take()) {
        // Written and then dropped, so the CLI sees where what it was given ends
        stdin.write_all(input.as_bytes())?;
    }

    let mut parser = driver.parser();
    let mut events = Vec::new();
    let mut buf = [0; 4096];
    loop {
        let read = match stdout.read(&mut buf) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) => {
                drop(child.kill());
                drop(child.wait());
                return Err(error).context("could not read the agent's output");
            }
        };
        parser.feed(&buf[..read], &mut events);
        events.drain(..).for_each(&mut *emit);
    }
    let status = child.wait()?;
    let errors = errors
        .join()
        .map_err(|_| anyhow!("reading the error output panicked"))?
        .context("could not read the agent's error output")?;
    parser.finish(exit(status), &errors, &mut events);
    events.drain(..).for_each(&mut *emit);
    Ok(())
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
        // Said by `run` once the run has ended, and nothing a user needs of the rest
        Event::Started { .. }
        | Event::Thinking(_)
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
    use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf};

    use super::*;

    const REPLY: &str = "../wend-claude/tests/fixtures/reply.jsonl";

    /// A program that stands in for Claude Code, which runs `body` as a shell script.
    fn fake(name: &str, body: &str) -> Arc<dyn Driver + Send + Sync> {
        let folder = env::temp_dir().join(format!("wend-agent-{name}-{}", process::id()));
        fs::create_dir_all(&folder).unwrap();
        let program = folder.join("claude");
        fs::write(&program, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        Arc::new(Claude {
            program: program.to_str().unwrap().into(),
        })
    }

    fn fixture() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(REPLY)
    }

    fn task() -> Task {
        Task::new("hi", &env::temp_dir())
    }

    fn run_on(driver: Arc<dyn Driver + Send + Sync>) -> (Orchestra, String) {
        let mut out = Vec::new();
        let orchestra = execute(&[driver], "claude", task(), &mut out).unwrap();
        (orchestra, String::from_utf8(out).unwrap())
    }

    #[test]
    fn a_recorded_run_is_streamed_and_ends_finished() {
        let driver = fake("recorded", &format!("cat '{}'", fixture().display()));
        let (orchestra, shown) = run_on(driver);

        let run = &orchestra.runs()[0];
        assert_eq!(run.status(), &Status::Finished);
        assert_eq!(run.reply(), "hello from claude");
        assert!(run.session().is_some(), "the CLI named its session");
        assert!(shown.contains("hello from claude"), "{shown}");
    }

    #[test]
    fn a_command_that_dies_before_it_answers_fails_with_what_it_said() {
        let driver = fake("dies", "echo 'not logged in' >&2; exit 3");
        let (orchestra, _) = run_on(driver);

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
        let driver = Arc::new(Claude {
            program: "/no/such/program".into(),
        });
        let (orchestra, _) = run_on(driver);

        let Status::Failed(why) = orchestra.runs()[0].status() else {
            panic!("it failed");
        };
        assert!(why.contains("could not start /no/such/program"), "{why}");
    }

    #[test]
    fn a_runner_that_is_not_known_fails_the_run() {
        let mut out = Vec::new();
        let orchestra = execute(&[], "claude", task(), &mut out).unwrap();

        assert_eq!(
            orchestra.runs()[0].status(),
            &Status::Failed("there is no runner named claude".into())
        );
    }
}
