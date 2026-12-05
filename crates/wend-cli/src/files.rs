use std::{
    fs::{self, File},
    io::{self, BufWriter, Write},
    path::Path,
    sync::mpsc,
    thread,
};

use anyhow::{Result, anyhow};
use wend_core::{
    FilePath, Rope,
    input::{Failure, Input, Message},
    output::SaveTarget,
};

use crate::real_path;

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
    Save {
        to: SaveTarget,
        rope: Rope,
    },
}

impl Files {
    /// Starts the thread, which ends when `input` has no receiver or this is dropped. `saved`
    /// is told of each file once it is written, before the editor hears of it.
    pub(crate) fn new(
        input: mpsc::Sender<Input>,
        saved: impl Fn(&FilePath) + Send + 'static,
    ) -> Self {
        let (requests, waiting) = mpsc::channel();
        thread::spawn(move || serve(&waiting, &input, &saved));
        Self { requests }
    }

    /// Asks for the file the absolute `path` names, which comes back as `Input::File` with its
    /// resolved path, `path` as its name and the same `line`, or as `Message::Failed`.
    pub(crate) fn read(&self, path: Box<Path>, line: Option<usize>) -> Result<()> {
        self.send(Request::Read { path, line })
    }

    /// Asks for `rope` to be written to where `to` says. It comes back as `Input::Saved`, or as
    /// `Message::Failed`.
    pub(crate) fn save(&self, to: SaveTarget, rope: Rope) -> Result<()> {
        self.send(Request::Save { to, rope })
    }

    fn send(&self, request: Request) -> Result<()> {
        self.requests
            .send(request)
            .map_err(|_| anyhow!("the thread of the files stopped"))
    }
}

/// Does the requests as they come, until the editor is gone.
fn serve(
    waiting: &mpsc::Receiver<Request>,
    input: &mpsc::Sender<Input>,
    saved: &impl Fn(&FilePath),
) {
    for request in waiting {
        let answer = match request {
            Request::Read { path, line } => read(path, line),
            Request::Save { to, rope } => save(to, rope),
        };
        // First, so what the editor says of the file next comes after
        if let Input::Saved { path, .. } = &answer {
            saved(path);
        }
        // The editor is gone when this fails, and nobody is left to hear it
        if input.send(answer).is_err() {
            return;
        }
    }
}

/// Reads the file the editor asked for, as the input that answers it. A file that doesn't exist
/// yet is an empty one with that path, which the first save creates. A file that can't be read
/// is the user's to hear about, so it answers with the failure and the editor goes on.
fn read(name: Box<Path>, line: Option<usize>) -> Input {
    let found = real_path::resolve(&name).and_then(|path| match fs::read(path.as_path()) {
        Ok(bytes) => Ok((path, bytes.into_boxed_slice())),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok((path, Box::default())),
        Err(error) => Err(error),
    });
    match found {
        Ok((path, bytes)) => Input::File {
            path,
            name,
            bytes,
            line,
        },
        Err(error) => Input::Message(Message::Failed(Failure::Read {
            path: name,
            reason: error.to_string().into(),
        })),
    }
}

/// Writes the text the editor asked to save, as the input that answers it.
fn save(to: SaveTarget, rope: Rope) -> Input {
    match to {
        SaveTarget::Own { path, name } => match write_file(path.as_path(), rope.chunks()) {
            Ok(()) => Input::Saved {
                from: Some(path.clone()),
                path,
                name,
                rope,
            },
            Err(error) => failed_write(path.as_path().into(), &error.to_string()),
        },
        // Resolves the path typed, and writes there unless another document has the file
        SaveTarget::Typed {
            path: name,
            taken,
            from,
        } => {
            let written = real_path::resolve(&name)
                .map_err(|error| error.to_string())
                .and_then(|path| {
                    if taken.contains(&path) {
                        return Err("it is already open as another document".to_owned());
                    }
                    write_file(path.as_path(), rope.chunks()).map_err(|error| error.to_string())?;
                    Ok(path)
                });
            match written {
                Ok(path) => Input::Saved {
                    path,
                    name,
                    from,
                    rope,
                },
                Err(reason) => failed_write(name, &reason),
            }
        }
    }
}

fn failed_write(path: Box<Path>, reason: &str) -> Input {
    Input::Message(Message::Failed(Failure::Write {
        path,
        reason: reason.into(),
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
    use std::{os::unix::fs::symlink, slice, time::Duration};

    use super::{
        testing::{folder, pipe},
        *,
    };

    fn resolved(path: &Path) -> FilePath {
        real_path::resolve(path).unwrap()
    }

    fn own(path: &FilePath) -> SaveTarget {
        SaveTarget::Own {
            path: path.clone(),
            name: path.as_path().into(),
        }
    }

    /// How long a test waits for an answer before it says there is none.
    const PATIENCE: Duration = Duration::from_secs(10);

    #[test]
    fn a_read_after_a_write_of_the_same_path_sees_what_was_written() {
        let folder = folder("order");
        let path = resolved(&folder.join("a.txt"));
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});

        files.save(own(&path), Rope::from("written")).unwrap();
        files.read(path.as_path().into(), None).unwrap();

        assert!(matches!(
            answers.recv_timeout(PATIENCE).unwrap(),
            Input::Saved { .. }
        ));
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
        let files = Files::new(input, |_| {});

        files.read(folder.join("new.txt").into(), None).unwrap();

        match answers.recv_timeout(PATIENCE).unwrap() {
            Input::File { bytes, .. } => assert!(bytes.is_empty(), "the first save creates it"),
            other => panic!("the read is answered with the file, got {other:?}"),
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn only_a_file_that_was_written_is_said_to_be_saved() {
        let folder = folder("said-saved");
        let (input, answers) = mpsc::channel();
        let (saved, written) = mpsc::channel();
        let files = Files::new(input, move |path| saved.send(path.clone()).unwrap());
        let ok = resolved(&folder.join("ok.txt"));

        // A folder is no file to write to
        files
            .save(own(&resolved(&folder)), Rope::from("x"))
            .unwrap();
        files.save(own(&ok), Rope::from("x")).unwrap();
        answers.recv_timeout(PATIENCE).unwrap();
        answers.recv_timeout(PATIENCE).unwrap();

        assert_eq!(written.try_iter().collect::<Vec<_>>(), [ok]);
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn every_save_is_answered() {
        let folder = folder("answered");
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});
        let ok = resolved(&folder.join("ok.txt"));

        // A folder is no file to write to
        files
            .save(own(&resolved(&folder)), Rope::from("x"))
            .unwrap();
        files.save(own(&ok), Rope::from("x")).unwrap();

        assert!(
            matches!(
                answers.recv_timeout(PATIENCE).unwrap(),
                Input::Message(Message::Failed(Failure::Write { .. }))
            ),
            "the write that can't be done says so"
        );
        match answers.recv_timeout(PATIENCE).unwrap() {
            Input::Saved { path, from, .. } => {
                assert_eq!((path, from), (ok.clone(), Some(ok)), "the one that was");
            }
            other => panic!("the save is answered, got {other:?}"),
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_save_to_a_link_writes_its_target_unless_another_document_has_it() {
        let folder = folder("save-as");
        let target = resolved(&folder.join("target"));
        let link: Box<Path> = folder.join("link").into();
        symlink("target", &link).unwrap();
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});
        let save = |taken: &[FilePath]| {
            let to = SaveTarget::Typed {
                path: link.clone(),
                taken: taken.into(),
                from: None,
            };
            files.save(to, Rope::from("x")).unwrap();
        };

        save(slice::from_ref(&target));
        assert!(matches!(
            answers.recv_timeout(PATIENCE).unwrap(),
            Input::Message(Message::Failed(Failure::Write { .. }))
        ));
        assert!(!target.as_path().exists(), "nothing is written over it");

        save(&[]);
        match answers.recv_timeout(PATIENCE).unwrap() {
            Input::Saved { path, name, .. } => assert_eq!((path, name), (target.clone(), link)),
            other => panic!("the save is answered, got {other:?}"),
        }
        assert_eq!(fs::read(target.as_path()).unwrap(), b"x");
        assert!(folder.join("link").is_symlink(), "the link is still a link");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_slow_write_holds_up_the_requests_and_not_the_caller() {
        let folder = folder("slow");
        let pipe = pipe(&folder);
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});

        files.save(own(&resolved(&pipe)), Rope::from("x")).unwrap();
        files.read(folder.join("other.txt").into(), None).unwrap();
        assert!(
            answers.recv_timeout(Duration::from_millis(200)).is_err(),
            "the read waits behind the write, in the order they came"
        );

        // Reading the pipe lets the write end
        fs::read(&pipe).unwrap();
        assert!(matches!(
            answers.recv_timeout(PATIENCE).unwrap(),
            Input::Saved { .. }
        ));
        assert!(
            matches!(answers.recv_timeout(PATIENCE).unwrap(), Input::File { .. }),
            "the read is answered once the write is done"
        );
        fs::remove_dir_all(folder).unwrap();
    }
}
