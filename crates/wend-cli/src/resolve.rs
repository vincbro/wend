//! Works out a `Resolvable` value: a fixed one is as written, and a command is run through `sh -c`
//! (Unix only for now) and what it prints is read as the value.
//!
//! The commands come only from the user's own config. The file the editor was asked about is
//! in the environment variable `WEND_FILE`, and is never part of the command line.

use std::{
    io::{self, Read},
    os::unix::process::CommandExt,
    path::Path,
    process::{ChildStdout, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

use wend_core::config::{Mode, Resolvable};

use crate::process;

/// How long a command that works out a value may take, which a command that hangs would
/// otherwise hold forever.
const COMMAND_TIME_LIMIT: Duration = Duration::from_secs(5);

/// How often a running command is looked at.
const POLL_INTERVAL: Duration = Duration::from_millis(10);

/// The most bytes kept from a resolver command's stdout, so runaway output can't fill memory.
const OUTPUT_LIMIT: u64 = 1 << 20;

/// A value a `Resolvable` setting can parse from a command's trimmed stdout.
pub(crate) trait Parse: Clone + Sized {
    fn parse_value(text: &str) -> Option<Self>;
}

impl Parse for Box<str> {
    fn parse_value(text: &str) -> Option<Self> {
        Some(text.into())
    }
}

impl Parse for u64 {
    fn parse_value(text: &str) -> Option<Self> {
        text.parse().ok()
    }
}

impl Parse for Mode {
    fn parse_value(text: &str) -> Option<Self> {
        text.parse().ok()
    }
}

/// Returns the value of `setting`: the fixed one, or what the command prints, read as a `T`. The
/// command runs in the folder wend started in, with `file` in `WEND_FILE` when there is one.
pub(crate) fn resolve<T: Parse>(setting: &Resolvable<T>, file: Option<&Path>) -> Result<T, String> {
    match setting {
        Resolvable::Fixed(value) => Ok(value.clone()),
        Resolvable::Command(command) => {
            let printed = run(command, file)?;
            T::parse_value(&printed).ok_or_else(|| {
                format!("the command printed `{printed}`, which is not a valid value")
            })
        }
    }
}

/// Runs `command` and returns what it prints, without the space around it.
fn run(command: &str, file: Option<&Path>) -> Result<String, String> {
    let mut shell = Command::new("sh");
    shell
        .args(["-c", command])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        // Its own group, to stop the whole pipeline if it takes too long
        .process_group(0);
    if let Some(file) = file {
        shell.env("WEND_FILE", file);
    }
    let mut child = shell
        .spawn()
        .map_err(|error| format!("cannot run sh: {error}"))?;
    // Drain stdout concurrently so output larger than the OS pipe buffer never deadlocks
    let reader = child
        .stdout
        .take()
        .map(|stdout| thread::spawn(move || read_capped(stdout)));
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() > COMMAND_TIME_LIMIT => {
                process::kill_group(child.id());
                drop(child.wait());
                if let Some(reader) = reader {
                    drop(reader.join());
                }
                return Err("the command took too long".to_owned());
            }
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => return Err(error.to_string()),
        }
    };
    let bytes = match reader {
        Some(reader) => reader
            .join()
            .map_err(|_| "failed to read command output".to_owned())?
            .map_err(|error| error.to_string())?,
        None => Vec::new(),
    };
    if !status.success() {
        return Err(format!("the command ended with {status}"));
    }
    let printed =
        String::from_utf8(bytes).map_err(|_| "the command printed invalid utf-8".to_owned())?;
    let printed = printed.trim();
    if printed.is_empty() {
        return Err("the command printed nothing".to_owned());
    }
    Ok(printed.to_owned())
}

/// Reads up to `OUTPUT_LIMIT` bytes from `stdout`, discarding any excess so the child never
/// blocks writing to a full pipe.
fn read_capped(mut stdout: ChildStdout) -> io::Result<Vec<u8>> {
    let mut kept = Vec::new();
    stdout.by_ref().take(OUTPUT_LIMIT).read_to_end(&mut kept)?;
    io::copy(&mut stdout, &mut io::sink())?;
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn command(text: &str) -> Resolvable<u64> {
        Resolvable::Command(text.into())
    }

    #[test]
    fn a_fixed_value_is_itself() {
        assert_eq!(resolve(&Resolvable::Fixed(80_u64), None), Ok(80));
    }

    #[test]
    fn a_command_prints_the_value_in_any_type() {
        assert_eq!(resolve(&command("echo 2"), None), Ok(2));
        let name: Resolvable<Box<str>> = Resolvable::Command("echo rust-1.99".into());
        assert_eq!(resolve(&name, None), Ok("rust-1.99".into()));
    }

    #[test]
    fn the_file_is_in_the_environment_and_not_in_the_command() {
        let value = resolve(
            &command("basename \"$WEND_FILE\" | tr -dc 0-9"),
            Some(Path::new("dir/file 42.x")),
        );

        assert_eq!(value, Ok(42));
    }

    #[test]
    fn a_command_that_fails_prints_nothing_or_prints_what_is_not_the_type_is_an_error() {
        assert!(
            resolve(&command("exit 3"), None)
                .unwrap_err()
                .contains("exit status: 3")
        );
        assert!(
            resolve(&command("true"), None)
                .unwrap_err()
                .contains("printed nothing")
        );
        assert!(
            resolve(&command("echo wide"), None)
                .unwrap_err()
                .contains("not a valid value")
        );
    }

    #[test]
    fn a_command_printing_more_than_pipe_buffer_does_not_time_out() {
        // 200 KiB of spaces followed by 42 exceeds macOS/Linux pipe buffer sizes
        let value = resolve(&command("printf '%200000s42\\n' ''"), None);
        assert_eq!(value, Ok(42));
    }

    #[test]
    fn non_utf8_command_output_is_not_misreported_as_empty() {
        let err = resolve(&command("printf '\\377'"), None).unwrap_err();
        assert!(
            !err.contains("printed nothing"),
            "invalid UTF-8 must report an encoding/read error, got: {err}"
        );
    }
}
