//! Answers the editor's searches by running the command of `[search]` for what is searched, which
//! is the one place wend finds files and text: it has no matcher or walker of its own.
//!
//! The command runs through `sh -c`, so this is Unix only for now. The query is typed text, so
//! it goes in the environment variable `WEND_QUERY` and is never written into the command line.

use std::{
    io::{self, BufRead, BufReader, Read},
    os::unix::process::CommandExt,
    process::{Child, ChildStderr, Command, ExitStatus, Stdio},
    sync::{Arc, mpsc},
    thread,
};

use wend_core::{
    config,
    input::{Failure, Input, Message, action::SearchKind},
};

use crate::process::{self, Job};

/// The most lines of an answer. The command is stopped after them, as nobody reads further
/// down than a screen, and a command that lists a whole disk would never end.
const LINE_LIMIT: usize = 1000;

/// The most bytes kept from a single result line, so a minified or binary line can't blow up
/// memory or stall wrapping.
const LINE_BYTES_LIMIT: usize = 4096;

/// The most bytes of what the command said on its error output that is kept to say why it failed.
const MESSAGE_LIMIT: u64 = 4096;

/// Runs one search at a time on a thread of its own, and stops it when a newer one is asked for.
pub(crate) struct Search {
    /// The command that finds files, and the one that finds text.
    files: Arc<str>,
    text: Arc<str>,
    input: mpsc::Sender<Input>,
    running: Option<Arc<Job>>,
}

impl Search {
    pub(crate) fn new(config: &config::Search, input: mpsc::Sender<Input>) -> Self {
        Self::with_commands(&config.files, &config.text, input)
    }

    fn with_commands(files: &str, text: &str, input: mpsc::Sender<Input>) -> Self {
        Self {
            files: files.into(),
            text: text.into(),
            input,
            running: None,
        }
    }

    /// Stops the search that is running and starts search `id` of `kind` for `query`. Its
    /// answer, or the reason it failed, is sent to the editor as input.
    pub(crate) fn start(&mut self, id: u64, kind: SearchKind, query: &str) {
        if let Some(job) = self.running.take() {
            job.cancel();
        }
        let job = Arc::new(Job::default());
        self.running = Some(Arc::clone(&job));
        let command = Arc::clone(match kind {
            SearchKind::Files => &self.files,
            SearchKind::Text => &self.text,
        });
        let query = query.to_owned();
        let input = self.input.clone();
        thread::spawn(move || {
            if let Some(answer) = run(&job, id, &command, &query) {
                // The editor is gone when this fails, and nobody is left to hear it
                drop(input.send(answer));
            }
        });
    }
}

impl Drop for Search {
    fn drop(&mut self) {
        if let Some(job) = self.running.take() {
            job.cancel_sync();
        }
    }
}

/// Runs `command` for `query` and returns what to tell the editor, nothing when the search was
/// stopped, since a newer one has taken its place.
fn run(job: &Job, id: u64, command: &str, query: &str) -> Option<Input> {
    let mut child = match Command::new("sh")
        .args(["-c", command])
        .env("WEND_QUERY", query)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        // Its own group, to stop the whole pipeline at once
        .process_group(0)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Some(failed(id, &format!("cannot run sh: {error}"))),
    };
    if !job.started(child.id()) {
        process::kill_group(child.id());
    }

    // Read while the lines are, since a command that says more than the pipe holds would wait
    // for someone to read it, and never end
    let message = child
        .stderr
        .take()
        .map(|stderr| thread::spawn(move || read_message(stderr)));
    let (text, full) = read_lines(&mut child);
    if full {
        process::kill_group(child.id());
    }
    let status = child.wait();
    job.finish();
    let message = message
        .and_then(|reader| reader.join().ok())
        .unwrap_or_default();
    if job.is_cancelled() {
        return None;
    }
    Some(match status {
        Ok(status) => answer(id, text, status, full, &message),
        Err(error) => failed(id, &error.to_string()),
    })
}

/// Reads the output of the command, up to `LINE_LIMIT` lines, capping each line at
/// `LINE_BYTES_LIMIT` bytes. Says whether it stopped at `LINE_LIMIT` with more to come.
fn read_lines(child: &mut Child) -> (String, bool) {
    let Some(stdout) = child.stdout.take() else {
        return (String::new(), false);
    };
    let mut reader = BufReader::new(stdout);
    let mut text = String::new();
    let mut line = Vec::new();
    for _ in 0..LINE_LIMIT {
        line.clear();
        let Some(ended_with_newline) = read_capped_line(&mut reader, &mut line) else {
            return (text, false);
        };
        text.push_str(&String::from_utf8_lossy(&line));
        if !ended_with_newline {
            text.push('\n');
        }
    }
    (text, true)
}

/// Reads one line into `kept` up to `LINE_BYTES_LIMIT` bytes, discarding any remainder up to
/// the next `\n`. Returns `None` on EOF, or `Some(ended_with_newline)`.
fn read_capped_line(reader: &mut impl BufRead, kept: &mut Vec<u8>) -> Option<bool> {
    let mut read_any = false;
    loop {
        let available = match reader.fill_buf() {
            Ok([]) => return read_any.then_some(false),
            Ok(available) => available,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return read_any.then_some(false),
        };
        read_any = true;
        let newline = available.iter().position(|&byte| byte == b'\n');
        let take = newline.map_or(available.len(), |at| at + 1);
        let room = LINE_BYTES_LIMIT.saturating_sub(kept.len());
        if room > 0 {
            let copy = take.min(room);
            kept.extend_from_slice(&available[..copy]);
        }
        reader.consume(take);
        if newline.is_some() {
            let ended_with_newline = kept.last() == Some(&b'\n');
            return Some(ended_with_newline);
        }
    }
}

/// What the command said on its error output, the last of the lines that fit in `MESSAGE_LIMIT`.
/// What comes after is read and thrown away, so the command never waits on it.
fn read_message(mut stderr: ChildStderr) -> String {
    let mut bytes = vec![];
    // An error output that is cut off may end in the middle of a character
    drop((&mut stderr).take(MESSAGE_LIMIT).read_to_end(&mut bytes));
    drop(io::copy(&mut stderr, &mut io::sink()));
    String::from_utf8_lossy(&bytes)
        .lines()
        .rfind(|line| !line.trim().is_empty())
        .unwrap_or_default()
        .trim()
        .to_owned()
}

/// The editor's input for a command that ended with `status` after printing `text`. One that
/// found nothing may end with the error status 1, as `fzf --filter` does, so that alone is no
/// failure. What it said on its error output is one when it printed nothing, or ended badly.
/// A command that was stopped at the line limit failed at nothing.
fn answer(id: u64, text: String, status: ExitStatus, full: bool, message: &str) -> Input {
    if !full {
        if !message.is_empty() && (text.is_empty() || !status.success()) {
            return failed(id, message);
        }
        if !status.success() && status.code() != Some(1) {
            return failed(id, &format!("the command ended with {status}"));
        }
    }
    Input::SearchResults {
        id,
        text: text.into(),
    }
}

fn failed(id: u64, reason: &str) -> Input {
    Input::Message(Message::Failed(Failure::Search {
        id,
        reason: reason.into(),
    }))
}

#[cfg(test)]
mod tests {
    use std::{fs, time::Duration};

    use super::*;
    use crate::files::testing;

    /// Runs `command` for `query` and waits for the answer.
    fn searched(command: &str, query: &str) -> Input {
        let (sender, receiver) = mpsc::channel();
        let mut search = Search::with_commands(command, command, sender);
        search.start(1, SearchKind::Files, query);
        receiver
            .recv_timeout(Duration::from_secs(10))
            .expect("the search answers")
    }

    fn results(input: &Input) -> &str {
        match input {
            Input::SearchResults { text, .. } => text,
            other => panic!("not results: {other:?}"),
        }
    }

    #[test]
    fn the_query_reaches_the_command_in_the_environment() {
        let input = searched(r#"printf '%s\n' "$WEND_QUERY""#, "a b; echo hi");

        assert_eq!(
            results(&input),
            "a b; echo hi\n",
            "it is never part of the command"
        );
    }

    #[test]
    fn a_command_that_finds_nothing_with_an_error_status_is_no_results() {
        let input = searched("exit 1", "");

        assert_eq!(results(&input), "");
    }

    #[test]
    fn a_command_that_is_not_installed_is_a_failure_with_its_words() {
        let input = searched("wend-no-such-tool | cat", "");

        let Input::Message(Message::Failed(Failure::Search { id, reason })) = input else {
            panic!("not a failure: {input:?}");
        };
        assert_eq!(id, 1);
        assert!(reason.contains("wend-no-such-tool"), "{reason}");
    }

    #[test]
    fn a_command_that_says_a_lot_on_its_error_output_still_ends() {
        let input = searched("yes error | head -c 400000 >&2; echo found", "");

        assert_eq!(
            results(&input),
            "found\n",
            "more than a pipe holds on stderr doesn't leave the command waiting"
        );
    }

    #[test]
    fn a_command_that_never_ends_is_stopped_after_the_line_limit() {
        let input = searched("yes", "");

        assert_eq!(results(&input).lines().count(), LINE_LIMIT);
    }

    #[test]
    fn a_newer_search_stops_the_older_one() {
        let folder = testing::folder("search-stop");
        let ready = folder.join("ready");
        let (sender, receiver) = mpsc::channel();
        let first = format!("touch {}; exec sleep 30", ready.display());
        let mut search = Search::with_commands(&first, "", sender);
        search.start(1, SearchKind::Files, "");
        while !ready.exists() {
            thread::yield_now();
        }

        search.files = "echo now".into();
        search.start(2, SearchKind::Files, "");

        let input = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            matches!(input, Input::SearchResults { id: 2, .. }),
            "{input:?}"
        );
        drop(search);
        // After search 2 answered and `search` dropped, no message from search 1 arrives
        assert!(
            matches!(
                receiver.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "the first search says nothing"
        );
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_very_long_line_is_capped_and_does_not_split_into_extra_lines() {
        let input = searched("printf '%20000s\\nsecond\\n' '' | tr ' ' a", "");
        let text = results(&input);
        let lines: Vec<_> = text.lines().collect();

        assert_eq!(
            lines.len(),
            2,
            "truncating line 1 must not spill into line 2"
        );
        assert!(
            lines[0].len() <= 4096,
            "line length must be capped, got {}",
            lines[0].len()
        );
        assert_eq!(lines[1], "second");
    }
}
