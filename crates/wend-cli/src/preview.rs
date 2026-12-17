//! Reads the files the editor wants to preview.
//!
//! It has a thread apart from the one of `Files`: a preview changes with every move down a list
//! of results, and must neither wait for a save nor hold one up.

use std::{
    fs::{self, File},
    io::{self, Read},
    path::Path,
    str,
    sync::mpsc,
    thread,
};

use wend_core::input::{Input, PreviewFile};

use crate::real_path;

/// The most bytes read of a file to preview. The editor parses the text to highlight it, so this
/// is also what bounds that.
const BYTE_LIMIT: usize = 512 << 10;

struct Request {
    id: u64,
    path: Box<Path>,
}

/// Reads one file at a time on a thread of its own, the newest asked for first. The thread ends
/// when this is dropped.
pub(crate) struct Previews {
    requests: mpsc::Sender<Request>,
}

impl Previews {
    pub(crate) fn new(input: mpsc::Sender<Input>) -> Self {
        let (requests, waiting) = mpsc::channel();
        thread::spawn(move || serve(&waiting, &input));
        Self { requests }
    }

    /// Asks for the file the absolute `path` names, which is answered with `Input::Preview`
    /// carrying `id`, unless a newer request replaces it before it is read.
    pub(crate) fn read(&self, id: u64, path: Box<Path>) {
        // It only fails when the thread panicked, and a preview that never comes is all that is
        // lost
        drop(self.requests.send(Request { id, path }));
    }
}

fn serve(waiting: &mpsc::Receiver<Request>, input: &mpsc::Sender<Input>) {
    while let Ok(first) = waiting.recv() {
        let Request { id, path } = waiting.try_iter().last().unwrap_or(first);
        let file = read(&path).unwrap_or_else(|error| unavailable(&error.to_string()));
        if input.send(Input::Preview { id, file }).is_err() {
            return;
        }
    }
}

fn unavailable(reason: &str) -> PreviewFile {
    PreviewFile::Unavailable {
        reason: reason.into(),
    }
}

/// What there is to preview of the file at `name`.
fn read(name: &Path) -> io::Result<PreviewFile> {
    let path = real_path::resolve(name)?;
    // Before it is opened, since opening a pipe waits for someone to write to it
    if !fs::metadata(path.as_path())?.is_file() {
        return Ok(unavailable("not a file"));
    }
    let mut bytes = vec![];
    let most = u64::try_from(BYTE_LIMIT).unwrap_or(u64::MAX);
    File::open(path.as_path())?
        .take(most)
        .read_to_end(&mut bytes)?;
    let Some(text) = text_of(&bytes) else {
        return Ok(unavailable("not a text file"));
    };
    Ok(PreviewFile::Text {
        text: text.into(),
        path,
    })
}

/// The text `bytes` hold, none for bytes that aren't text. Bytes that were cut at the limit may
/// end in the middle of a character, which is left out.
fn text_of(bytes: &[u8]) -> Option<&str> {
    if bytes.contains(&0) {
        return None;
    }
    match str::from_utf8(bytes) {
        Ok(text) => Some(text),
        Err(error) if bytes.len() == BYTE_LIMIT && error.error_len().is_none() => {
            str::from_utf8(&bytes[..error.valid_up_to()]).ok()
        }
        Err(_) => None,
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::files::testing::{folder, pipe};

    fn answer(path: &Path) -> PreviewFile {
        let (input, answers) = mpsc::channel();
        Previews::new(input).read(7, path.into());
        match answers.recv_timeout(Duration::from_secs(10)) {
            Ok(Input::Preview { id: 7, file }) => file,
            other => panic!("expected the answer to the request, got {other:?}"),
        }
    }

    #[test]
    fn a_text_file_is_answered_with_its_text() {
        let folder = folder("preview-text");
        let path = folder.join("a.txt");
        fs::write(&path, "hello\n").unwrap();

        let file = answer(&path);

        assert!(matches!(file, PreviewFile::Text { text, .. } if &*text == "hello\n"));
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn what_is_not_text_is_unavailable() {
        let folder = folder("preview-binary");
        let path = folder.join("a.bin");
        fs::write(&path, b"a\0b").unwrap();

        let file = answer(&path);

        assert!(
            matches!(file, PreviewFile::Unavailable { reason } if &*reason == "not a text file")
        );
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_pipe_is_unavailable_and_not_waited_for() {
        let folder = folder("preview-pipe");
        let path = pipe(&folder);

        let file = answer(&path);

        assert!(matches!(file, PreviewFile::Unavailable { reason } if &*reason == "not a file"));
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_file_that_is_gone_is_unavailable() {
        let folder = folder("preview-gone");

        let file = answer(&folder.join("gone.txt"));

        assert!(matches!(file, PreviewFile::Unavailable { .. }));
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_character_cut_at_the_limit_is_left_out() {
        let mut bytes = vec![b'a'; BYTE_LIMIT - 1];
        bytes.push("é".as_bytes()[0]);

        assert_eq!(text_of(&bytes).map(str::len), Some(BYTE_LIMIT - 1));
        assert_eq!(text_of(b"a\xc3"), None, "a short file was not cut");
    }
}
