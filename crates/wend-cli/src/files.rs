use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::Path,
    sync::mpsc,
    thread,
};

use anyhow::{Result, anyhow};
use wend_core::{
    Rope,
    input::{Failure, Input},
};

/// The reads and writes of files, done on a thread of its own so a slow disk never holds up the
/// screen. The requests are done in the order they came in, so a read of a path that was
/// written just before sees what was written. What each one finds goes to the editor as input.
pub(crate) struct Files {
    requests: mpsc::Sender<Request>,
}

enum Request {
    Read {
        path: Box<Path>,
        line: Option<usize>,
    },
    Write {
        path: Box<Path>,
        rope: Rope,
    },
}

impl Files {
    /// Starts the thread, which ends when `input` has no receiver or this is dropped.
    pub(crate) fn new(input: mpsc::Sender<Input>) -> Self {
        let (requests, waiting) = mpsc::channel();
        thread::spawn(move || serve(&waiting, &input));
        Self { requests }
    }

    /// Asks for the file at `path`, which comes back as `Input::File` with the same path and
    /// `line`, or as `Input::Failed`. The path is the editor's, absolute and normal already.
    pub(crate) fn read(&self, path: Box<Path>, line: Option<usize>) -> Result<()> {
        self.send(Request::Read { path, line })
    }

    /// Asks for `rope` to be written to `path`. Only a failure comes back, as `Input::Failed`.
    pub(crate) fn write(&self, path: Box<Path>, rope: Rope) -> Result<()> {
        self.send(Request::Write { path, rope })
    }

    fn send(&self, request: Request) -> Result<()> {
        self.requests
            .send(request)
            .map_err(|_| anyhow!("the thread of the files stopped"))
    }
}

/// Does the requests as they come, until the editor is gone.
fn serve(waiting: &mpsc::Receiver<Request>, input: &mpsc::Sender<Input>) {
    for request in waiting {
        let answer = match request {
            Request::Read { path, line } => Some(read(path, line)),
            Request::Write { path, rope } => write(path, rope.chunks()),
        };
        let Some(answer) = answer else {
            continue;
        };
        // The editor is gone when this fails, and nobody is left to hear it
        if input.send(answer).is_err() {
            return;
        }
    }
}

/// Reads the file the editor asked for, as the input that answers it. A file that doesn't exist
/// yet is an empty one with that path, which the first save creates. A file that can't be read
/// is the user's to hear about, so it answers with the failure and the editor goes on.
fn read(path: Box<Path>, line: Option<usize>) -> Input {
    let bytes = match fs::read(&path) {
        Ok(bytes) => Ok(bytes.into_boxed_slice()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Box::default()),
        Err(error) => Err(error),
    };
    match bytes {
        Ok(bytes) => Input::File { path, bytes, line },
        Err(error) => Input::Failed(Failure::Read {
            path,
            reason: error.to_string().into(),
        }),
    }
}

/// Writes the text the editor asked for, and returns the failure when it can't, to tell the
/// editor.
fn write<'a>(path: Box<Path>, chunks: impl Iterator<Item = &'a str>) -> Option<Input> {
    let error = write_file(&path, chunks).err()?;
    Some(Input::Failed(Failure::Write {
        path,
        reason: error.to_string().into(),
    }))
}

/// Writes the text chunk by chunk, so it is never copied into one string first.
fn write_file<'a>(path: &Path, chunks: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    for chunk in chunks {
        file.write_all(chunk.as_bytes())?;
    }
    file.flush()
}

/// What the tests of the frontend share to make a thread wait on the disk.
#[cfg(test)]
pub(crate) mod testing {
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::{self, Command},
    };

    /// A new empty folder for the test `name`, which the test removes at its end.
    pub(crate) fn folder(name: &str) -> PathBuf {
        let folder = env::temp_dir().join(format!("wend-{name}-{}", process::id()));
        drop(fs::remove_dir_all(&folder));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    /// A pipe in `folder` that nobody reads. A write to it waits until somebody does, as one to
    /// a slow disk does.
    pub(crate) fn pipe(folder: &Path) -> PathBuf {
        let pipe = folder.join("pipe");
        assert!(
            Command::new("mkfifo")
                .arg(&pipe)
                .status()
                .unwrap()
                .success(),
            "mkfifo makes the pipe"
        );
        pipe
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::{
        testing::{folder, pipe},
        *,
    };

    /// How long a test waits for an answer before it says there is none.
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn a_read_after_a_write_of_the_same_path_sees_what_was_written() {
        let folder = folder("order");
        let path: Box<Path> = folder.join("a.txt").into();
        let (input, answers) = mpsc::channel();
        let files = Files::new(input);

        files.write(path.clone(), Rope::from("written")).unwrap();
        files.read(path.clone(), None).unwrap();

        match answers.recv_timeout(PATIENCE).unwrap() {
            Input::File { bytes, .. } => assert_eq!(&*bytes, b"written"),
            other => panic!("the read is answered with the file, got {other:?}"),
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_file_that_does_not_exist_is_an_empty_one() {
        let folder = folder("missing");
        let (input, answers) = mpsc::channel();
        let files = Files::new(input);

        files.read(folder.join("new.txt").into(), None).unwrap();

        match answers.recv_timeout(PATIENCE).unwrap() {
            Input::File { bytes, .. } => assert!(bytes.is_empty(), "the first save creates it"),
            other => panic!("the read is answered with the file, got {other:?}"),
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_failed_write_is_the_only_answer_a_write_gives() {
        let folder = folder("failed");
        let (input, answers) = mpsc::channel();
        let files = Files::new(input);

        // A folder is no file to write to
        files.write(folder.clone().into(), Rope::from("x")).unwrap();
        files
            .write(folder.join("ok.txt").into(), Rope::from("x"))
            .unwrap();
        files.read(folder.join("ok.txt").into(), None).unwrap();

        assert!(
            matches!(
                answers.recv_timeout(PATIENCE).unwrap(),
                Input::Failed(Failure::Write { .. })
            ),
            "the write that can't be done says so"
        );
        assert!(
            matches!(answers.recv_timeout(PATIENCE).unwrap(), Input::File { .. }),
            "the write that worked says nothing, so the next answer is the read"
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_slow_write_holds_up_the_requests_and_not_the_caller() {
        let folder = folder("slow");
        let pipe = pipe(&folder);
        let (input, answers) = mpsc::channel();
        let files = Files::new(input);

        files.write(pipe.clone().into(), Rope::from("x")).unwrap();
        files.read(folder.join("other.txt").into(), None).unwrap();
        assert!(
            answers.recv_timeout(Duration::from_millis(200)).is_err(),
            "the read waits behind the write, in the order they came"
        );

        // Reading the pipe lets the write end
        fs::read(&pipe).unwrap();
        assert!(
            matches!(answers.recv_timeout(PATIENCE).unwrap(), Input::File { .. }),
            "the read is answered once the write is done"
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
