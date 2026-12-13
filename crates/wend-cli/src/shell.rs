//! Runs the commands the editor's shell window shows, and streams what they print back to it.
//!
//! A command runs through `sh -c`, so this is Unix only for now, as the search is. Its output
//! and its error output share one pipe, so they come back in the order they were written. Its
//! input is closed, so a command that waits for the user to type sees the end of the input.

use std::{
    io::{self, Read},
    mem,
    os::unix::process::CommandExt,
    process::{Command, Stdio},
    sync::{Arc, mpsc},
    thread,
};

use wend_core::{
    input::{Failure, Input, Message, ShellEvent},
    output::SHELL_OUTPUT_LIMIT,
};

use crate::process::{self, Job};

/// How many bytes are read from the command at once, and so the most one `ShellEvent::Output`
/// carries.
const READ_SIZE: usize = 64 * 1024;

/// Runs one command at a time on a thread of its own. The editor asks for the next one only
/// after it stopped the last, and a command still running when it does is stopped here.
pub(crate) struct Shell {
    input: mpsc::Sender<Input>,
    running: Option<(u64, Arc<Job>)>,
}

impl Shell {
    pub(crate) fn new(input: mpsc::Sender<Input>) -> Self {
        Self {
            input,
            running: None,
        }
    }

    /// Starts command `id`. What it prints and how it ends are sent to the editor as input.
    pub(crate) fn start(&mut self, id: u64, command: &str) {
        if let Some((_, job)) = self.running.take() {
            job.cancel();
        }
        let job = Arc::new(Job::default());
        self.running = Some((id, Arc::clone(&job)));
        let command = command.to_owned();
        let input = self.input.clone();
        thread::spawn(move || run(&job, id, &command, &input));
    }

    /// Stops command `id` and what it started, if it is the one running. It says nothing more.
    pub(crate) fn stop(&mut self, id: u64) {
        if let Some((_, job)) = self.running.take_if(|(running, _)| *running == id) {
            job.cancel();
        }
    }
}

impl Drop for Shell {
    fn drop(&mut self) {
        if let Some((_, job)) = self.running.take() {
            job.cancel_sync();
        }
    }
}

/// Runs `command` and sends what it prints, in pieces, then how it ended. A command that was
/// stopped says nothing more. The editor is gone when a send fails, and nobody is left to hear it.
fn run(job: &Job, id: u64, command: &str, input: &mpsc::Sender<Input>) {
    let (mut reader, writer) = match io::pipe().and_then(|(reader, writer)| {
        let copy = writer.try_clone()?;
        Ok((reader, (writer, copy)))
    }) {
        Ok((reader, writers)) => (reader, writers),
        Err(error) => return failed(input, id, &error.to_string()),
    };
    let mut child = match Command::new("sh")
        .args(["-c", command])
        .stdin(Stdio::null())
        .stdout(writer.0)
        .stderr(writer.1)
        // Its own group, to stop the whole pipeline at once
        .process_group(0)
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return failed(input, id, &format!("cannot run sh: {error}")),
    };
    if !job.started(child.id()) {
        process::kill_group(child.id());
    }

    let mut printed = Printed::default();
    let mut bytes = vec![0; READ_SIZE];
    let mut text = String::new();
    loop {
        let read = match reader.read(&mut bytes) {
            Ok(0) => break,
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => break,
        };
        text.clear();
        printed.decode(&bytes[..read], &mut text);
        let full = printed.limit(&mut text);
        if !text.is_empty() && !job.is_cancelled() {
            let sent = input.send(Input::Shell {
                id,
                event: ShellEvent::Output(text.as_str().into()),
            });
            if sent.is_err() {
                process::kill_group(child.id());
                break;
            }
        }
        if full {
            process::kill_group(child.id());
            break;
        }
    }
    text.clear();
    printed.finish(&mut text);
    let _ = printed.limit(&mut text);
    if !text.is_empty() && !job.is_cancelled() {
        drop(input.send(Input::Shell {
            id,
            event: ShellEvent::Output(text.as_str().into()),
        }));
    }

    let status = child.wait();
    job.finish();
    if job.is_cancelled() {
        return;
    }
    let status = status.ok().and_then(|status| status.code());
    let event = ShellEvent::Exit(status);
    drop(input.send(Input::Shell { id, event }));
}

fn failed(input: &mpsc::Sender<Input>, id: u64, reason: &str) {
    drop(input.send(Input::Message(Message::Failed(Failure::Shell {
        id,
        reason: reason.into(),
    }))));
}

/// Turns what a command wrote into the text to show, which is the same however it is cut into
/// reads.
///
/// A character, or an escape sequence, can be cut in two by a read, so what is left over is kept
/// for the next one.
///
/// After every call `sent <= SHELL_OUTPUT_LIMIT` and `incomplete.len() < 4`. `check_invariants`
/// checks both.
#[derive(Debug, Default)]
struct Printed {
    /// The first bytes of a character the last read ended in the middle of.
    incomplete: Vec<u8>,
    escape: Escape,
    /// How many bytes were passed on, to stop at `SHELL_OUTPUT_LIMIT`.
    sent: usize,
}

/// Where the text is in an escape sequence, which a terminal would act on and the window can
/// only show as junk.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum Escape {
    #[default]
    None,
    /// After the escape character.
    Started,
    /// In a control sequence, such as a color, until its final byte.
    Control,
    /// In a command for the terminal, such as a title, until a bell or `ESC \`.
    Command,
    /// In a terminal command, after an escape character that may end it.
    CommandEnd,
}

impl Printed {
    /// Adds the text of `bytes` to `out`: invalid UTF-8 shown as U+FFFD, escape sequences and
    /// control characters dropped, but for line breaks and tabs, and a carriage return as well,
    /// so a line break that ends in one is the same as without it.
    fn decode(&mut self, bytes: &[u8], out: &mut String) {
        // Taken out so the characters can be filtered on `self` while they are read from it
        let mut held = mem::take(&mut self.incomplete);
        held.extend_from_slice(bytes);
        let whole = held.len() - incomplete_tail(&held);
        for chunk in held[..whole].utf8_chunks() {
            for character in chunk.valid().chars() {
                self.filter(character, out);
            }
            if !chunk.invalid().is_empty() {
                self.filter('\u{FFFD}', out);
            }
        }
        held.drain(..whole);
        self.incomplete = held;
        self.check_invariants();
    }

    fn filter(&mut self, character: char, out: &mut String) {
        self.escape = match (self.escape, character) {
            (Escape::None, '\u{1b}') => Escape::Started,
            (Escape::None, '\n' | '\t') => {
                out.push(character);
                Escape::None
            }
            (Escape::None, character) => {
                if !character.is_control() {
                    out.push(character);
                }
                Escape::None
            }
            (Escape::Started, '[') => Escape::Control,
            (Escape::Started, ']') => Escape::Command,
            (Escape::Started, _)
            | (Escape::Control, '\u{40}'..='\u{7e}')
            | (Escape::Command, '\u{7}')
            | (Escape::CommandEnd, '\\') => Escape::None,
            (Escape::Control, _) => Escape::Control,
            (Escape::Command, '\u{1b}') => Escape::CommandEnd,
            (Escape::Command | Escape::CommandEnd, _) => Escape::Command,
        };
    }

    /// Cuts `text` to what is left of the limit. Says whether the limit is reached.
    fn limit(&mut self, text: &mut String) -> bool {
        let room = SHELL_OUTPUT_LIMIT - self.sent;
        let truncated = text.len() > room;
        if truncated {
            let mut at = room;
            while !text.is_char_boundary(at) {
                at -= 1;
            }
            text.truncate(at);
        }
        self.sent += text.len();
        self.check_invariants();
        truncated || self.sent >= SHELL_OUTPUT_LIMIT
    }

    /// Flushes any trailing incomplete UTF-8 sequence at EOF as U+FFFD.
    fn finish(&mut self, out: &mut String) {
        if !self.incomplete.is_empty() {
            self.incomplete.clear();
            self.filter('\u{FFFD}', out);
        }
        self.check_invariants();
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.sent <= SHELL_OUTPUT_LIMIT,
            "limit caps sent bytes at SHELL_OUTPUT_LIMIT"
        );
        assert!(
            self.incomplete.len() < 4,
            "incomplete holds at most 3 bytes of an unfinished UTF-8 sequence"
        );
    }
}

/// How many bytes at the end of `bytes` are the start of a character that is not all there yet.
pub(crate) fn incomplete_tail(bytes: &[u8]) -> usize {
    for back in 1..=bytes.len().min(3) {
        let needed = match bytes[bytes.len() - back] {
            0x80..=0xbf => continue,
            0xc2..=0xdf => 2,
            0xe0..=0xef => 3,
            0xf0..=0xf4 => 4,
            _ => return 0,
        };
        return if back < needed { back } else { 0 };
    }
    0
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use proptest::{collection, prelude::*, sample};

    use super::*;

    /// Runs `command` as command 1 and collects what it sends until it ends, and whether it did.
    fn ran(command: &str) -> (String, bool, Option<i32>) {
        let (sender, receiver) = mpsc::channel();
        let mut shell = Shell::new(sender);
        shell.start(1, command);
        let mut text = String::new();
        loop {
            match receiver.recv_timeout(Duration::from_secs(20)) {
                Ok(Input::Shell {
                    event: ShellEvent::Output(next),
                    ..
                }) => text.push_str(&next),
                Ok(Input::Shell {
                    event: ShellEvent::Exit(status),
                    ..
                }) => return (text, true, status),
                Ok(other) => panic!("not shell input: {other:?}"),
                Err(_) => return (text, false, None),
            }
        }
    }

    #[test]
    fn what_a_command_prints_and_its_status_come_back() {
        let (text, ended, status) = ran("echo hi; exit 3");

        assert_eq!(text, "hi\n");
        assert!(ended, "it said it ended");
        assert_eq!(status, Some(3));
    }

    #[test]
    fn the_output_and_the_error_output_come_in_the_order_they_were_written() {
        let (text, ..) = ran("echo out; echo err >&2; echo out again");

        assert_eq!(text, "out\nerr\nout again\n");
    }

    #[test]
    fn a_pipeline_runs_as_the_shell_runs_it() {
        let (text, ..) = ran("printf 'b\\na\\n' | sort");

        assert_eq!(text, "a\nb\n");
    }

    #[test]
    fn a_command_that_waits_for_input_sees_its_end() {
        let (text, ended, status) = ran("cat; echo done");

        assert_eq!(text, "done\n", "stdin is closed, so cat ends at once");
        assert!(ended);
        assert_eq!(status, Some(0));
    }

    #[test]
    fn a_command_that_never_ends_is_stopped_at_the_limit() {
        let (text, ..) = ran("yes");

        assert_eq!(text.len(), SHELL_OUTPUT_LIMIT);
    }

    #[test]
    fn stopping_a_command_ends_it_without_another_word() {
        let (sender, receiver) = mpsc::channel();
        let mut shell = Shell::new(sender);
        shell.start(1, "echo started; sleep 30; echo late");
        let first = receiver.recv_timeout(Duration::from_secs(10)).unwrap();
        assert!(
            matches!(
                first,
                Input::Shell {
                    event: ShellEvent::Output(_),
                    ..
                }
            ),
            "{first:?}"
        );

        shell.stop(1);
        drop(shell);

        // Once the stopped command's worker exits and drops its sender, the channel closes
        // without sending any further output or exit event
        assert!(
            matches!(
                receiver.recv_timeout(Duration::from_secs(5)),
                Err(mpsc::RecvTimeoutError::Disconnected)
            ),
            "the command says nothing after it was stopped"
        );
    }

    #[test]
    fn escape_sequences_and_control_characters_are_dropped() {
        let mut printed = Printed::default();
        let mut out = String::new();

        printed.decode(
            b"\x1b[31mred\x1b[0m \x1b]0;title\x07ok\r\nline\x08\ttab",
            &mut out,
        );

        assert_eq!(out, "red ok\nline\ttab");
    }

    #[test]
    fn a_character_or_an_escape_cut_by_a_read_is_whole_when_the_next_comes() {
        let mut printed = Printed::default();
        let mut out = String::new();
        let bytes = "é\x1b[31mx".as_bytes();

        printed.decode(&bytes[..1], &mut out);
        printed.decode(&bytes[1..4], &mut out);
        printed.decode(&bytes[4..], &mut out);

        assert_eq!(out, "éx");
    }

    #[test]
    fn invalid_bytes_are_shown_as_the_replacement_character() {
        let mut printed = Printed::default();
        let mut out = String::new();

        printed.decode(b"a\xffb", &mut out);

        assert_eq!(out, "a\u{FFFD}b");
    }

    #[test]
    fn multibyte_char_at_output_limit_reaches_the_limit() {
        let mut printed = Printed::default();
        let mut prefix = "a".repeat(SHELL_OUTPUT_LIMIT - 1);
        assert!(!printed.limit(&mut prefix), "one byte short of the limit");

        let mut multibyte = String::from("🦀");
        assert!(
            printed.limit(&mut multibyte),
            "truncating a multi-byte char that does not fit must report the limit reached"
        );
        assert_eq!(multibyte, "");
    }

    #[test]
    fn incomplete_tail_rejects_invalid_lead_bytes() {
        for byte in [0xc0_u8, 0xc1, 0xf5, 0xf6, 0xf7] {
            assert_eq!(
                incomplete_tail(&[byte]),
                0,
                "invalid UTF-8 lead byte {byte:#x} is not an incomplete character"
            );
        }
    }

    #[test]
    fn trailing_incomplete_utf8_is_flushed_as_replacement_at_eof() {
        let mut printed = Printed::default();
        let mut out = String::new();
        // Start of a 2-byte sequence with no continuation byte before EOF
        printed.decode(&[b'a', 0xc3], &mut out);
        assert_eq!(out, "a");
        printed.finish(&mut out);
        assert_eq!(out, "a\u{FFFD}");
    }

    proptest! {
        #[test]
        fn printed_output_is_independent_of_chunk_boundaries(
            bytes in collection::vec(
                prop_oneof![
                    any::<u8>(),
                    sample::select(vec![
                        0x1b, b'[', b']', 0x07, b'\\', b'm', b'K', b'\r', b'\n', b'\t',
                        b'a', 0xc3, 0xa9, 0xf0, 0x9f, 0xa6, 0x80, 0xff,
                    ]),
                ],
                0..256,
            ),
            mut cuts in collection::vec(0..=256usize, 0..16),
        ) {
            let mut whole_state = Printed::default();
            let mut whole = String::new();
            whole_state.decode(&bytes, &mut whole);
            whole_state.finish(&mut whole);
            whole_state.check_invariants();

            cuts.sort_unstable();
            let mut chunked_state = Printed::default();
            let mut chunked = String::new();
            let mut start = 0;
            for cut in cuts {
                let end = cut.min(bytes.len());
                if end > start {
                    chunked_state.decode(&bytes[start..end], &mut chunked);
                    chunked_state.check_invariants();
                    start = end;
                }
            }
            chunked_state.decode(&bytes[start..], &mut chunked);
            chunked_state.finish(&mut chunked);
            chunked_state.check_invariants();

            prop_assert_eq!(&chunked, &whole);
            prop_assert!(
                whole.chars().all(|c| !c.is_control() || c == '\n' || c == '\t'),
                "no control characters other than newline and tab survive filtering"
            );
        }
    }
}
