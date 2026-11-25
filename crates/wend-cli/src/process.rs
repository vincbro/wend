//! What the commands of the search and of the shell have in common: stopping a command and
//! everything it started.

use std::{
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, AtomicU32, Ordering},
    thread,
};

/// A command that is running, which the next one or a stop cancels.
#[derive(Default)]
pub(crate) struct Job {
    cancelled: AtomicBool,
    /// The process id of the command, which is also the id of its process group. Zero until it
    /// has started.
    process: AtomicU32,
}

impl Job {
    /// Says the command started as process `process`, which `cancel` stops from now on.
    pub(crate) fn started(&self, process: u32) {
        self.process.store(process, Ordering::SeqCst);
    }

    /// Stops the command and everything it started, so a `fd | fzf` pipe doesn't leave `fd`
    /// behind. A command that hasn't started yet is stopped by the thread that starts it.
    ///
    /// The kill runs on a thread of its own, since this is called from the loop that draws the
    /// frames and waiting for `kill` there would hold up the screen on every key typed.
    pub(crate) fn cancel(&self) {
        self.cancelled.store(true, Ordering::SeqCst);
        let process = self.process.load(Ordering::SeqCst);
        if process != 0 {
            thread::spawn(move || kill_group(process));
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

/// Stops the process group `process`. It goes through `kill`, as signaling a group takes
/// `unsafe` code that the project doesn't allow.
pub(crate) fn kill_group(process: u32) {
    drop(
        Command::new("kill")
            .args(["-KILL", "--"])
            .arg(format!("-{process}"))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status(),
    );
}
