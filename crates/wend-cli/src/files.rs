use std::{
    env,
    fs::{self, File, Metadata, OpenOptions},
    io::{self, BufWriter, Write},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    process,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    thread,
};

use anyhow::{Result, anyhow};
use wend_core::{
    FilePath, Rope,
    input::{Failure, Input, Message},
    output::SaveTarget,
};

use crate::real_path;

static STAGED_COUNTER: AtomicU64 = AtomicU64::new(0);

/// The reads and writes of files, done on a thread of its own so a slow disk never holds up the
/// screen. The requests are done in the order they came in, so a read of a path that was
/// written just before sees what was written. What each one finds goes to the editor as input.
pub(crate) struct Files {
    requests: Option<mpsc::Sender<Request>>,
    worker: Option<thread::JoinHandle<()>>,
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
        let worker = thread::spawn(move || serve(&waiting, &input, &saved));
        Self {
            requests: Some(requests),
            worker: Some(worker),
        }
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
            .as_ref()
            .ok_or_else(|| anyhow!("the thread of the files stopped"))?
            .send(request)
            .map_err(|_| anyhow!("the thread of the files stopped"))
    }
}

impl Drop for Files {
    fn drop(&mut self) {
        // Close the channel first so any in-flight saves finish and then the worker exits
        drop(self.requests.take());
        if let Some(worker) = self.worker.take() {
            drop(worker.join());
        }
    }
}

/// Does the requests as they come, finishing any queued saves even if the editor has exited.
fn serve(
    waiting: &mpsc::Receiver<Request>,
    input: &mpsc::Sender<Input>,
    saved: &impl Fn(&FilePath),
) {
    let mut editor_alive = true;
    for request in waiting {
        let answer = match request {
            Request::Read { .. } if !editor_alive => continue,
            Request::Read { path, line } => read(path, line),
            Request::Save { to, rope } => save(to, rope),
        };
        // First, so what the editor says of the file next comes after
        if let Input::Saved { path, .. } = &answer {
            saved(path);
        }
        // Once the editor is gone, skip further reads but finish any queued saves
        if editor_alive && input.send(answer).is_err() {
            editor_alive = false;
        }
    }
}

/// Reads the file the editor asked for, as the input that answers it. A file that doesn't exist
/// yet is an empty one with that path, which the first save creates. A file that can't be read
/// is the user's to hear about, so it answers with the failure and the editor goes on.
fn read(name: Box<Path>, line: Option<usize>) -> Input {
    let found = real_path::resolve(&name).and_then(|path| match fs::metadata(path.as_path()) {
        Ok(metadata) if !metadata.is_file() && !metadata.is_dir() => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "not a regular file",
        )),
        Ok(_) => fs::read(path.as_path()).map(|bytes| (path, Some(bytes.into_boxed_slice()))),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok((path, None)),
        Err(error) => Err(error),
    });
    match found {
        Ok((path, Some(bytes))) => Input::File {
            path,
            name,
            bytes,
            line,
        },
        Ok((path, None)) => Input::Missing { path, name, line },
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

/// One I/O phase of saving a file, used by tests to inject faults at each step in turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Step {
    CreateTemporary,
    WriteTemporary,
    SyncTemporary,
    SetPermissions,
    Rename,
    CreateBackup,
    WriteInPlace,
}

/// Removes a staged file on drop unless `disarm` is called (after a successful rename or when a
/// backup must stay on disk).
struct StagedFile {
    path: Option<PathBuf>,
}

impl StagedFile {
    fn new(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    fn path(&self) -> &Path {
        self.path
            .as_deref()
            .expect("path is kept until consumed or dropped")
    }

    fn disarm(&mut self) {
        self.path = None;
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if let Some(path) = self.path.take() {
            drop(fs::remove_file(path));
        }
    }
}

/// Writes the text chunk by chunk safely so the path holds either the whole old text or the whole
/// new one. See TODO 19.1 for the rename vs backup-and-in-place rules.
fn write_file<'a>(path: &Path, chunks: impl Iterator<Item = &'a str>) -> io::Result<()> {
    write_file_with(path, chunks, |_| Ok(()))
}

fn write_file_with<'a>(
    path: &Path,
    chunks: impl Iterator<Item = &'a str>,
    mut hook: impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    let metadata = match fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return write_atomic(path, chunks, None, &mut hook);
        }
        Err(error) => return Err(error),
    };
    if metadata.is_symlink() {
        return write_symlink(path, chunks, &mut hook);
    }
    if metadata.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "is a directory",
        ));
    }
    if !metadata.is_file() {
        // Non-regular files such as FIFOs cannot be staged and renamed or copied for backup
        return write_direct(path, chunks);
    }
    refuse_readonly(&metadata)?;
    if metadata.nlink() > 1 {
        return write_in_place_with_backup(path, chunks, &mut hook);
    }
    write_atomic_or_fallback(path, chunks, &metadata, &mut hook)
}

fn write_symlink<'a>(
    path: &Path,
    chunks: impl Iterator<Item = &'a str>,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    match fs::metadata(path) {
        Ok(target) if target.is_dir() => Err(io::Error::new(
            io::ErrorKind::IsADirectory,
            "is a directory",
        )),
        Ok(target) if !target.is_file() => write_direct(path, chunks),
        Ok(target) => {
            refuse_readonly(&target)?;
            write_in_place_with_backup(path, chunks, hook)
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => write_direct(path, chunks),
        Err(error) => Err(error),
    }
}

fn refuse_readonly(metadata: &Metadata) -> io::Result<()> {
    if metadata.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "file is read-only",
        ));
    }
    Ok(())
}

/// Tries atomic temporary-file-and-rename; falls back to backup-and-in-place when the folder is
/// unwritable or renaming would change the file's owner.
fn write_atomic_or_fallback<'a>(
    path: &Path,
    chunks: impl Iterator<Item = &'a str>,
    metadata: &Metadata,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    let parent = parent_directory(path);
    let (staged, file) = match create_temporary(parent, path, hook) {
        Ok(created) => created,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            return write_in_place_with_backup(path, chunks, hook);
        }
        Err(error) => return Err(error),
    };
    if file.metadata()?.uid() != metadata.uid() {
        // Dropping `staged` removes the temporary file before falling back to preserve ownership
        drop(file);
        drop(staged);
        return write_in_place_with_backup(path, chunks, hook);
    }
    finish_atomic(path, staged, file, chunks, Some(metadata), hook)
}

fn write_atomic<'a>(
    path: &Path,
    chunks: impl Iterator<Item = &'a str>,
    metadata: Option<&Metadata>,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    let (staged, file) = create_temporary(parent_directory(path), path, hook)?;
    finish_atomic(path, staged, file, chunks, metadata, hook)
}

fn finish_atomic<'a>(
    path: &Path,
    mut staged: StagedFile,
    file: File,
    chunks: impl Iterator<Item = &'a str>,
    metadata: Option<&Metadata>,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    write_chunks(&file, chunks, Step::WriteTemporary, hook)?;
    hook(Step::SyncTemporary)?;
    ignore_unsyncable(file.sync_all())?;
    drop(file);
    if let Some(metadata) = metadata {
        hook(Step::SetPermissions)?;
        fs::set_permissions(staged.path(), metadata.permissions())?;
    }
    hook(Step::Rename)?;
    fs::rename(staged.path(), path)?;
    staged.disarm();
    // Best-effort parent directory sync so the rename survives a crash
    drop(File::open(parent_directory(path)).and_then(|directory| directory.sync_all()));
    Ok(())
}

/// Copies `path` to a backup before overwriting it in place. Fails without touching `path` if
/// the backup cannot be made, and restores from the backup if the in-place write fails.
fn write_in_place_with_backup<'a>(
    path: &Path,
    chunks: impl Iterator<Item = &'a str>,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    hook(Step::CreateBackup)?;
    let mut backup = create_backup(path)?;
    let file = OpenOptions::new().write(true).truncate(true).open(path)?;
    let written = write_chunks(&file, chunks, Step::WriteInPlace, hook)
        .and_then(|()| ignore_unsyncable(file.sync_all()));
    drop(file);
    if let Err(error) = written {
        if restore_from_backup(backup.path(), path).is_err() {
            let kept = backup.path().display().to_string();
            // Leave the backup on disk so the user can recover the old text
            backup.disarm();
            return Err(io::Error::new(
                error.kind(),
                format!("{error}; backup kept at {kept}"),
            ));
        }
        return Err(error);
    }
    Ok(())
}

fn create_backup(path: &Path) -> io::Result<StagedFile> {
    let parent = parent_directory(path);
    let (staged, mut file) = match create_staged_file(parent, path, "bck") {
        Ok(created) => created,
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::PermissionDenied | io::ErrorKind::ReadOnlyFilesystem
            ) =>
        {
            create_staged_file(&env::temp_dir(), path, "bck")?
        }
        Err(error) => return Err(error),
    };
    let mut source = File::open(path)?;
    io::copy(&mut source, &mut file)?;
    ignore_unsyncable(file.sync_all())?;
    Ok(staged)
}

fn restore_from_backup(backup: &Path, path: &Path) -> io::Result<()> {
    let mut source = File::open(backup)?;
    let mut target = OpenOptions::new().write(true).truncate(true).open(path)?;
    io::copy(&mut source, &mut target)?;
    ignore_unsyncable(target.sync_all())
}

fn create_temporary(
    directory: &Path,
    path: &Path,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<(StagedFile, File)> {
    hook(Step::CreateTemporary)?;
    create_staged_file(directory, path, "tmp")
}

fn create_staged_file(
    directory: &Path,
    path: &Path,
    suffix: &str,
) -> io::Result<(StagedFile, File)> {
    let stem = path
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("file");
    let process_id = process::id();
    let count = STAGED_COUNTER.fetch_add(1, Ordering::Relaxed);
    let candidate = directory.join(format!(".wend.{stem}.{process_id}.{count}.{suffix}"));
    let file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&candidate)?;
    Ok((StagedFile::new(candidate), file))
}

fn write_chunks<'a>(
    file: &File,
    chunks: impl Iterator<Item = &'a str>,
    step: Step,
    hook: &mut impl FnMut(Step) -> io::Result<()>,
) -> io::Result<()> {
    let mut writer = BufWriter::new(file);
    for chunk in chunks {
        hook(step)?;
        writer.write_all(chunk.as_bytes())?;
    }
    writer.flush()
}

fn write_direct<'a>(path: &Path, chunks: impl Iterator<Item = &'a str>) -> io::Result<()> {
    let mut file = BufWriter::new(File::create(path)?);
    for chunk in chunks {
        file.write_all(chunk.as_bytes())?;
    }
    file.flush()
}

fn ignore_unsyncable(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        other => other,
    }
}

fn parent_directory(path: &Path) -> &Path {
    path.parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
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
    use std::{os::unix::fs as unix_fs, slice, time::Duration};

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
    fn a_file_that_does_not_exist_is_reported_missing() {
        let folder = folder("missing");
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});

        files.read(folder.join("new.txt").into(), None).unwrap();

        assert!(
            matches!(
                answers.recv_timeout(PATIENCE).unwrap(),
                Input::Missing { .. }
            ),
            "a file not on disk reports Input::Missing so open buffers aren't emptied"
        );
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
        unix_fs::symlink("target", &link).unwrap();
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
            matches!(
                answers.recv_timeout(PATIENCE).unwrap(),
                Input::Missing { .. }
            ),
            "the read is answered once the write is done"
        );
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn reading_a_fifo_fails_without_blocking() {
        let folder = folder("fifo-read");
        let pipe = pipe(&folder);
        let (input, answers) = mpsc::channel();
        let files = Files::new(input, |_| {});

        files.read(pipe.clone().into(), None).unwrap();

        let answer = answers.recv_timeout(Duration::from_millis(300));
        // Unblock the worker thread if it blocked on the FIFO before failing the test
        let unblocked = answer.is_ok();
        if !unblocked {
            drop(fs::write(&pipe, b""));
        }
        fs::remove_dir_all(folder).unwrap();
        assert!(
            matches!(
                answer,
                Ok(Input::Message(Message::Failed(Failure::Read { .. })))
            ),
            "opening a FIFO must fail immediately rather than blocking the files thread: {answer:?}"
        );
    }

    #[test]
    fn a_crash_mid_write_leaves_the_original_file_intact() {
        use std::panic::{self, AssertUnwindSafe};

        let folder = folder("crash-save");
        let path = folder.join("file.txt");
        fs::write(&path, "original content").unwrap();

        let crashing_chunks = [Ok("partial"), Err(())].into_iter().map(|item| match item {
            Ok(chunk) => chunk,
            Err(()) => panic!("simulated crash mid-write"),
        });
        let result = panic::catch_unwind(AssertUnwindSafe(|| {
            drop(write_file(&path, crashing_chunks));
        }));
        assert!(result.is_err(), "iterator panicked mid-write");

        let on_disk = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(
            on_disk, "original content",
            "a crash mid-write must never truncate or corrupt the original file"
        );
    }

    #[test]
    fn saving_preserves_file_permissions() {
        use std::os::unix::fs::PermissionsExt;

        let folder = folder("save-perms");
        let path = folder.join("script.sh");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o750)).unwrap();

        write_file(&path, ["new"].into_iter()).unwrap();

        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        let text = fs::read_to_string(&path).unwrap();
        fs::remove_dir_all(folder).unwrap();
        assert_eq!(text, "new");
        assert_eq!(mode, 0o750, "atomic save preserves original mode");
    }

    #[test]
    fn saving_refuses_a_read_only_file() {
        use std::os::unix::fs::PermissionsExt;

        let folder = folder("save-readonly");
        let path = folder.join("locked.txt");
        fs::write(&path, "keep me").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o444)).unwrap();

        let err = write_file(&path, ["overwrite"].into_iter()).unwrap_err();
        let text = fs::read_to_string(&path).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        fs::remove_dir_all(folder).unwrap();

        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        assert_eq!(text, "keep me", "read-only file is never overwritten");
    }

    #[test]
    fn saving_a_hard_linked_file_updates_both_links_in_place() {
        let folder = folder("save-hardlink");
        let first = folder.join("a.txt");
        let second = folder.join("b.txt");
        fs::write(&first, "old").unwrap();
        fs::hard_link(&first, &second).unwrap();
        let ino_before = fs::metadata(&first).unwrap().ino();

        write_file(&first, ["updated"].into_iter()).unwrap();

        let ino_after = fs::metadata(&first).unwrap().ino();
        let text_a = fs::read_to_string(&first).unwrap();
        let text_b = fs::read_to_string(&second).unwrap();
        fs::remove_dir_all(folder).unwrap();

        assert_eq!(ino_after, ino_before, "hard link inode is preserved");
        assert_eq!(text_a, "updated");
        assert_eq!(text_b, "updated");
    }

    #[test]
    fn saving_in_an_unwritable_folder_succeeds_with_backup() {
        use std::os::unix::fs::PermissionsExt;

        let folder = folder("save-ro-dir");
        let path = folder.join("file.txt");
        fs::write(&path, "old").unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o555)).unwrap();

        let result = write_file(&path, ["new"].into_iter());
        let text = fs::read_to_string(&path).unwrap();
        fs::set_permissions(&folder, fs::Permissions::from_mode(0o755)).unwrap();
        fs::remove_dir_all(folder).unwrap();

        result.unwrap();
        assert_eq!(text, "new");
    }

    #[test]
    fn saving_through_an_unresolved_symlink_writes_in_place() {
        let folder = folder("save-symlink");
        let target = folder.join("target.txt");
        let link = folder.join("link.txt");
        fs::write(&target, "old").unwrap();
        unix_fs::symlink(&target, &link).unwrap();

        write_file(&link, ["new"].into_iter()).unwrap();

        assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
        assert_eq!(fs::read_to_string(&target).unwrap(), "new");
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn fault_at_every_atomic_save_step_leaves_original_file_intact() {
        let folder = folder("save-fault-atomic");
        let path = folder.join("file.txt");
        fs::write(&path, "original").unwrap();

        for fail_step in [
            Step::CreateTemporary,
            Step::WriteTemporary,
            Step::SyncTemporary,
            Step::SetPermissions,
            Step::Rename,
        ] {
            let err = fail_at(&path, ["new"], fail_step);
            assert_eq!(err.kind(), io::ErrorKind::Other, "fault at {fail_step:?}");
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                "original",
                "original file intact after fault at {fail_step:?}"
            );
            let entries: Vec<_> = fs::read_dir(&folder)
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert_eq!(
                entries.len(),
                1,
                "no stray temp file left after fault at {fail_step:?}: {entries:?}"
            );
        }
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn fault_during_backup_or_in_place_save_leaves_original_file_intact() {
        let folder = folder("save-fault-inplace");
        let first = folder.join("a.txt");
        let second = folder.join("b.txt");
        fs::write(&first, "original").unwrap();
        fs::hard_link(&first, &second).unwrap();

        // Failing CreateBackup must abort without modifying the file
        let err = write_file_with(&first, ["new"].into_iter(), |step| {
            if step == Step::CreateBackup {
                Err(io::Error::other("backup failed"))
            } else {
                Ok(())
            }
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(fs::read_to_string(&first).unwrap(), "original");

        // Failing mid-way through WriteInPlace must restore the original content from backup
        let mut seen = 0;
        let err = write_file_with(&first, ["part1", "part2"].into_iter(), |step| {
            seen += usize::from(step == Step::WriteInPlace);
            if seen == 2 {
                return Err(io::Error::other("disk full"));
            }
            Ok(())
        })
        .unwrap_err();
        assert_eq!(err.kind(), io::ErrorKind::Other);
        assert_eq!(
            fs::read_to_string(&first).unwrap(),
            "original",
            "in-place failure restores original text from backup"
        );
        assert_eq!(fs::read_to_string(&second).unwrap(), "original");
        fs::remove_dir_all(folder).unwrap();
    }

    fn fail_at<const N: usize>(path: &Path, chunks: [&str; N], fail_step: Step) -> io::Error {
        write_file_with(path, chunks.into_iter(), |step| {
            if step == fail_step {
                Err(io::Error::other("injected fault"))
            } else {
                Ok(())
            }
        })
        .unwrap_err()
    }

    #[test]
    fn queued_saves_still_finish_after_editor_receiver_drops() {
        let folder = folder("save-after-editor-drop");
        let first = folder.join("first.txt");
        let second = folder.join("second.txt");
        let (sender, receiver) = mpsc::channel();
        let files = Files::new(sender, |_| {});
        drop(receiver);

        files
            .save(
                SaveTarget::Typed {
                    path: first.clone().into_boxed_path(),
                    taken: Box::new([]),
                    from: None,
                },
                Rope::from("one"),
            )
            .unwrap();
        files
            .save(
                SaveTarget::Typed {
                    path: second.clone().into_boxed_path(),
                    taken: Box::new([]),
                    from: None,
                },
                Rope::from("two"),
            )
            .unwrap();
        drop(files);

        assert_eq!(fs::read_to_string(&first).unwrap(), "one");
        assert_eq!(fs::read_to_string(&second).unwrap(), "two");
        fs::remove_dir_all(folder).unwrap();
    }
}
