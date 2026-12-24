//! The thread the editor runs on, which is also its clock.

use std::{
    sync::mpsc::{self, RecvTimeoutError},
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use wend_core::{editor::Editor, input::Input, output::Output};

/// Applies what comes in `inputs` to `editor` and sends what it says to `outputs`, until nobody
/// can send an input any more. Each batch starts with the time, and the time the editor asks to
/// be woken at is waited for here, so no thread is needed for a timer.
pub(crate) fn run(
    mut editor: Editor,
    inputs: &mpsc::Receiver<Input>,
    outputs: &mpsc::Sender<Output>,
) -> Result<()> {
    let start = Instant::now();
    let mut wake: Option<Duration> = None;
    // The inputs waiting, kept between batches so it only grows when a burst is bigger than
    // any before
    let mut batch = Vec::new();
    loop {
        // Blocks for the first input, and takes whatever else has come in while the last
        // batch was applied, so a burst costs one frame
        let first = match wake {
            Some(at) => inputs.recv_timeout(at.saturating_sub(start.elapsed())),
            None => inputs.recv().map_err(RecvTimeoutError::from),
        };
        let now = start.elapsed();
        batch.push(Input::Tick(now));
        match first {
            Ok(first) => batch.push(first),
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return Ok(()),
        }
        batch.extend(inputs.try_iter());
        wake = wake.filter(|&at| at > now);
        // A failed input is the editor's to tell, it never ends it
        editor.apply_batch(&mut batch);
        for output in editor.drain_outputs() {
            match output {
                Output::Wake(at) => wake = Some(at),
                other => outputs.send(other).context("the screen stopped")?,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::thread;

    use wend_core::{
        config::Config,
        input::{Failure, Message},
    };
    use wend_term::frame::{Area, Frame};

    use super::*;

    fn says(frame: &Frame, text: &str) -> bool {
        (0..frame.area().rows).any(|row| {
            let line: String = frame
                .row(row)
                .iter()
                .map(|cell| cell.grapheme.as_str_sanitize())
                .collect();
            line.contains(text)
        })
    }

    #[test]
    fn a_message_leaves_the_screen_when_its_time_is_up_with_no_input() {
        let config = Config::parse("[messages]\nerror_seconds = 1\n").unwrap();
        let editor = Editor::new(Area::new(60, 5), &config).unwrap();
        let (input, inputs) = mpsc::channel();
        let (output, outputs) = mpsc::channel();
        let running = thread::spawn(move || run(editor, &inputs, &output));
        input
            .send(Input::Message(Message::Failed(Failure::Config {
                reason: "wrong".into(),
            })))
            .unwrap();
        // Each frame is handed back once it is read, as the screen does, or the editor runs out
        let frame = || loop {
            if let Output::Frame(frame) = outputs.recv_timeout(Duration::from_secs(10)).unwrap() {
                input.send(Input::Drawn(frame.clone())).unwrap();
                return frame;
            }
        };

        // It slides in and out, so it takes some frames each way, and nothing is sent for any
        // of them
        let wait_until = |is_said: bool| {
            let start = Instant::now();
            while says(&frame(), "wrong") != is_said {
                assert!(
                    start.elapsed() < Duration::from_secs(10),
                    "said: {}",
                    !is_said
                );
            }
        };
        wait_until(true);
        wait_until(false);

        drop(input);
        running.join().unwrap().unwrap();
    }
}
