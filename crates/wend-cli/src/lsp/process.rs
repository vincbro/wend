//! One server as a process, with a thread that reads what it says and one that writes to it, so
//! a server that stops reading never holds up whoever talks to it.

use std::{
    io::{self, BufReader, Read, Write},
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc,
    thread,
};

use serde_json::Value;

use super::framing;
use crate::{process, shell};

/// What a server's reader found.
#[derive(Debug)]
pub(super) enum Heard {
    Message(Value),
    /// What it wrote to its error output, in whole lines.
    Log(Box<str>),
    /// Its output ended, and nothing more comes.
    Closed,
}

/// A running server. Dropping it kills it and everything it started.
#[derive(Debug)]
pub(super) struct Process {
    child: Child,
    messages: mpsc::Sender<Value>,
    exited: bool,
}

impl Process {
    /// Starts `command` in `root`. What it says is given to `heard`, on the reader's thread,
    /// until that returns false.
    pub(super) fn start(
        command: &str,
        args: &[Box<str>],
        root: &Path,
        heard: impl Fn(Heard) -> bool + Clone + Send + 'static,
    ) -> io::Result<Self> {
        let mut child = Command::new(command)
            .args(args.iter().map(|arg| &**arg))
            .current_dir(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // Its log, which is kept and not drawn over the screen
            .stderr(Stdio::piped())
            // Its own group, to end it with everything it started
            .process_group(0)
            .spawn()?;
        let stdin = child.stdin.take().expect("stdin was asked to be piped");
        let stdout = child.stdout.take().expect("stdout was asked to be piped");
        let stderr = child.stderr.take().expect("stderr was asked to be piped");
        let (messages, waiting) = mpsc::channel();
        let logged = heard.clone();
        thread::spawn(move || log(stderr, &logged));
        thread::spawn(move || write(stdin, &waiting));
        thread::spawn(move || read(stdout, &heard));
        Ok(Self {
            child,
            messages,
            exited: false,
        })
    }

    /// Queues `message`. A server that is gone is noticed by its reader.
    pub(super) fn send(&self, message: Value) {
        drop(self.messages.send(message));
    }

    /// Whether the server has ended, without waiting for it.
    pub(super) fn has_exited(&mut self) -> bool {
        if self.exited {
            return true;
        }
        self.exited = !matches!(self.child.try_wait(), Ok(None));
        self.exited
    }
}

impl Drop for Process {
    fn drop(&mut self) {
        // Only signal the group while the child has not yet been reaped, so a reused PID is
        // never killed
        if !self.exited {
            process::kill_group(self.child.id());
            drop(self.child.wait());
        }
    }
}

fn write(mut stdin: ChildStdin, waiting: &mpsc::Receiver<Value>) {
    for message in waiting {
        if stdin.write_all(&framing::frame(&message)).is_err() {
            return;
        }
    }
}

/// The most bytes of a line that is waited for the end of, past which it is passed on cut.
const MAX_PARTIAL: usize = 8 << 10;

/// Passes on what comes in `stderr` as it comes, in whole lines, so a server that writes a lot
/// is heard once for many lines.
fn log(mut stderr: impl Read, heard: &impl Fn(Heard) -> bool) {
    let mut chunk = vec![0; MAX_PARTIAL].into_boxed_slice();
    // The line that hasn't ended yet
    let mut partial = Vec::new();
    loop {
        let read = match stderr.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        partial.extend_from_slice(&chunk[..read]);
        let end = match partial.iter().rposition(|&byte| byte == b'\n') {
            Some(at) => at + 1,
            None if partial.len() >= MAX_PARTIAL => {
                // Keep any trailing incomplete UTF-8 sequence for the next read
                let keep = shell::incomplete_tail(&partial);
                if keep < partial.len() {
                    partial.len() - keep
                } else {
                    partial.len()
                }
            }
            None => continue,
        };
        let text = String::from_utf8_lossy(&partial[..end]).into();
        partial.drain(..end);
        if !heard(Heard::Log(text)) {
            return;
        }
    }
    if !partial.is_empty() {
        heard(Heard::Log(String::from_utf8_lossy(&partial).into()));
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

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    #[test]
    fn the_error_output_is_passed_on_in_whole_lines_and_the_rest_at_its_end() {
        let said = RefCell::new(Vec::new());
        let heard = |heard| {
            if let Heard::Log(text) = heard {
                said.borrow_mut().push(text);
            }
            true
        };

        log(&b"one\ntwo\nthree"[..], &heard);

        assert_eq!(said.take(), ["one\ntwo\n".into(), "three".into()]);
    }

    #[test]
    fn has_exited_marks_reaped_process_so_drop_does_not_kill_reused_pid() {
        let mut process = Process::start("true", &[], Path::new("."), |_| true).unwrap();
        while !process.has_exited() {
            thread::yield_now();
        }
        assert!(process.exited, "try_wait reaped the child and set exited");
    }

    #[test]
    fn stderr_log_does_not_split_multibyte_utf8_at_max_partial() {
        let mut bytes = vec![b'a'; MAX_PARTIAL - 1];
        bytes.extend_from_slice("é".as_bytes());
        let said = RefCell::new(String::new());
        let heard = |heard| {
            if let Heard::Log(text) = heard {
                said.borrow_mut().push_str(&text);
            }
            true
        };

        log(&bytes[..], &heard);

        assert!(
            said.borrow().ends_with('é') && !said.borrow().contains('\u{FFFD}'),
            "multi-byte UTF-8 straddling MAX_PARTIAL must not be corrupted"
        );
    }
}
