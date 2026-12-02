//! One server as a process, with a thread that reads what it says and one that writes to it, so
//! a server that stops reading never holds up whoever talks to it.

use std::{
    io::{self, BufReader, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
};

use serde_json::Value;

use super::framing;
use crate::process::kill_group;

/// What a server's reader found.
#[derive(Debug)]
pub(super) enum Heard {
    Message(Value),
    /// Its output ended, and nothing more comes.
    Closed,
}

/// A running server. Dropping it kills it and everything it started.
#[derive(Debug)]
pub(super) struct Process {
    child: Child,
    messages: mpsc::Sender<Value>,
}

impl Process {
    /// Starts `command` in `root`. What it says is given to `heard`, on the reader's thread,
    /// until that returns false.
    pub(super) fn start(
        command: &str,
        args: &[Box<str>],
        root: &Path,
        heard: impl Fn(Heard) -> bool + Send + 'static,
    ) -> io::Result<Self> {
        let mut child = Command::new(command)
            .args(args.iter().map(|arg| &**arg))
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Its log, which would be drawn over the screen
            .stderr(Stdio::null())
            // Its own group, to end it with everything it started
            .process_group(0)
            .spawn()?;
        let stdin = child.stdin.take().expect("stdin was asked to be piped");
        let stdout = child.stdout.take().expect("stdout was asked to be piped");
        let (messages, waiting) = mpsc::channel();
        thread::spawn(move || write(stdin, &waiting));
        thread::spawn(move || read(stdout, &heard));
        Ok(Self { child, messages })
    }

    /// Queues `message`. A server that is gone is noticed by its reader.
    pub(super) fn send(&self, message: Value) {
        drop(self.messages.send(message));
    }

    /// Whether the server has ended, without waiting for it.
    pub(super) fn has_exited(&mut self) -> bool {
        !matches!(self.child.try_wait(), Ok(None))
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Also for a server that ended, since what it started may not have
        kill_group(self.child.id());
        drop(self.child.wait());
    }
}

fn write(mut stdin: ChildStdin, waiting: &mpsc::Receiver<Value>) {
    for message in waiting {
        if stdin.write_all(&framing::frame(&message)).is_err() {
            return;
        }
    }
}

fn read(stdout: ChildStdout, heard: &impl Fn(Heard) -> bool) {
    let mut reader = BufReader::new(stdout);
    while let Ok(Some(message)) = framing::read(&mut reader) {
        if !heard(Heard::Message(message)) {
            return;
        }
    }
    heard(Heard::Closed);
}
