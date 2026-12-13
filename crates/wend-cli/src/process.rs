//! What the commands of the search and of the shell have in common: stopping a command and
//! everything it started.

use std::{
    mem,
    process::{Command, Stdio},
    sync::{Mutex, PoisonError},
    thread,
};

#[derive(Default)]
enum State {
    /// Not started yet.
    #[default]
    Pending,
    /// Running with this process id (also its process group id), not yet reaped.
    Running(u32),
    /// Reaped; its process id may be reused and must never be signalled.
    Finished,
    /// Cancelled before starting or while running.
    Cancelled,
}

/// A command that is running, which the next one or a stop cancels.
#[derive(Default)]
pub(crate) struct Job {
    state: Mutex<State>,
}

impl Job {
    /// Records that the command started as `process`. Returns `false` if the job was already
    /// cancelled before it started, so the caller stops it immediately before reaping.
    #[must_use]
    pub(crate) fn started(&self, process: u32) -> bool {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match *state {
            State::Pending => {
                *state = State::Running(process);
                true
            }
            State::Running(_) | State::Finished | State::Cancelled => false,
        }
    }

    /// Clears the stored process id once the child has been reaped, so a later cancel never
    /// signals a reused process id.
    pub(crate) fn finish(&self) {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match *state {
            State::Pending | State::Running(_) => *state = State::Finished,
            State::Finished | State::Cancelled => {}
        }
    }

    /// Stops the command and everything it started, so a `fd | fzf` pipe doesn't leave `fd`
    /// behind. A command that hasn't started yet is stopped by the thread that starts it, and a
    /// command that already finished is left alone so a reused process id is never signalled.
    ///
    /// The kill runs on a thread of its own, since this is called from the loop that draws the
    /// frames and waiting for `kill` there would hold up the screen on every key typed.
    pub(crate) fn cancel(&self) {
        if let Some(process) = self.take_process_to_cancel() {
            thread::spawn(move || kill_group(process));
        }
    }

    /// Same as `cancel`, but stops the group on the current thread so process exit does not cut
    /// off a detached kill thread.
    pub(crate) fn cancel_sync(&self) {
        if let Some(process) = self.take_process_to_cancel() {
            kill_group(process);
        }
    }

    fn take_process_to_cancel(&self) -> Option<u32> {
        let mut state = self.state.lock().unwrap_or_else(PoisonError::into_inner);
        match mem::replace(&mut *state, State::Cancelled) {
            State::Running(process) => Some(process),
            State::Pending | State::Finished | State::Cancelled => None,
        }
    }

    pub(crate) fn is_cancelled(&self) -> bool {
        matches!(
            *self.state.lock().unwrap_or_else(PoisonError::into_inner),
            State::Cancelled
        )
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancel_after_finish_returns_no_process() {
        let job = Job::default();
        assert!(job.started(42));
        job.finish();

        assert_eq!(
            job.take_process_to_cancel(),
            None,
            "a reaped process must never be signalled after finish"
        );
    }

    #[test]
    fn cancel_takes_the_process_at_most_once() {
        let job = Job::default();
        assert!(job.started(42));

        assert_eq!(job.take_process_to_cancel(), Some(42));
        assert_eq!(job.take_process_to_cancel(), None);
        assert!(job.is_cancelled());
    }

    #[test]
    fn started_after_cancel_tells_caller_to_stop_immediately() {
        let job = Job::default();
        assert_eq!(job.take_process_to_cancel(), None);

        assert!(!job.started(42));
        assert_eq!(job.take_process_to_cancel(), None);
    }
}
