//! Tells the editor when an open file changes on the disk, so it follows the disk as it does.
//!
//! The thread of the watch has the watcher of the system, which says what changed in a folder.
//! A folder is watched, not the file, since many tools and the editor's own save write a new
//! file and put it in place of the old one, which a watch of the file would lose. What is read
//! for a change is read on this thread, which a save of the `Files` thread can overtake. That
//! is no harm: a save changes the file, which is a change that is read again.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::Path,
    sync::mpsc,
    thread,
    time::Duration,
};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use wend_core::{
    FilePath,
    input::{Failure, Input, Message},
};

/// How long the files stay quiet before they are read. A tool that writes a file, or a command
/// that checks out a branch, makes a burst of events, and a file read half way is not a text.
const QUIET: Duration = Duration::from_millis(100);

/// What the thread of the watch is told.
enum Say {
    /// The file is open, so its changes are the editor's to hear.
    Open(FilePath),
    /// The file is no longer open.
    Close(FilePath),
    /// Something happened in a folder that is known.
    Event(Box<Event>),
    /// The watch is dropped.
    Stop,
}

/// The watch of the open files, on a thread of its own.
pub(crate) struct Watch {
    says: mpsc::Sender<Say>,
}

impl Watch {
    /// Starts the thread, which tells `input` of each open file that changes. If the system
    /// can't watch, the editor hears of it as a failure, and the files stay as they were read.
    pub(crate) fn new(input: mpsc::Sender<Input>) -> Self {
        let (says, heard) = mpsc::channel();
        let from_system = says.clone();
        thread::spawn(move || start(from_system, &heard, &input));
        Self { says }
    }

    /// Watches for changes of `path`, which is open, until `close`. Once for each path is
    /// enough, and more are no harm.
    pub(crate) fn open(&self, path: FilePath) {
        self.say(Say::Open(path));
    }

    /// Stops watching `path`, which is no longer open under that name.
    pub(crate) fn close(&self, path: FilePath) {
        self.say(Say::Close(path));
    }

    fn say(&self, say: Say) {
        // A thread that stopped has said why, and the editor goes on without it
        drop(self.says.send(say));
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        // The watcher inside the thread holds a sender too, so the thread is told to stop and
        // is not left to see the channel close. It is not waited for: the system can take
        // seconds to start or end a watch, and the editor is not to wait with it.
        self.say(Say::Stop);
    }
}

/// Starts the watcher of the system, which says what it sees to `says`, and serves from `heard`.
fn start(says: mpsc::Sender<Say>, heard: &mpsc::Receiver<Say>, input: &mpsc::Sender<Input>) {
    let watcher = notify::recommended_watcher(move |event: notify::Result<Event>| {
        if let Ok(event) = event {
            drop(says.send(Say::Event(Box::new(event))));
        }
    });
    match watcher {
        Ok(watcher) => serve(watcher, heard, input),
        Err(error) => fail(input, &error),
    }
}

/// What the thread knows: which files are open, and the folders it watches for them.
struct Known {
    files: HashSet<FilePath>,
    /// How many open files each watched folder holds.
    folders: HashMap<Box<Path>, usize>,
}

fn serve(
    mut watcher: RecommendedWatcher,
    heard: &mpsc::Receiver<Say>,
    input: &mpsc::Sender<Input>,
) {
    let mut known = Known {
        files: HashSet::new(),
        folders: HashMap::new(),
    };
    // The open files that changed since the quiet began
    let mut changed: HashSet<FilePath> = HashSet::new();
    loop {
        let say = if changed.is_empty() {
            heard
                .recv()
                .map_err(|_| mpsc::RecvTimeoutError::Disconnected)
        } else {
            heard.recv_timeout(QUIET)
        };
        match say {
            Ok(Say::Open(path)) => open(&mut watcher, &mut known, path, input),
            Ok(Say::Close(path)) => {
                changed.remove(&path);
                close(&mut watcher, &mut known, &path);
            }
            Ok(Say::Event(event)) => collect(&event, &known, &mut changed),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if !tell_all(input, &mut changed) {
                    return;
                }
            }
            Ok(Say::Stop) | Err(mpsc::RecvTimeoutError::Disconnected) => return,
        }
    }
}

fn open(
    watcher: &mut RecommendedWatcher,
    known: &mut Known,
    path: FilePath,
    input: &mpsc::Sender<Input>,
) {
    let Some(folder) = path.as_path().parent() else {
        return;
    };
    if known.files.contains(&path) {
        return;
    }
    if let Some(count) = known.folders.get_mut(folder) {
        *count += 1;
        known.files.insert(path);
        return;
    }
    if let Err(error) = watcher.watch(folder, RecursiveMode::NonRecursive) {
        fail(input, &error);
        return;
    }
    known.folders.insert(folder.into(), 1);
    known.files.insert(path);
}

fn close(watcher: &mut RecommendedWatcher, known: &mut Known, path: &FilePath) {
    let Some(folder) = path.as_path().parent() else {
        return;
    };
    if !known.files.remove(path) {
        return;
    }
    let Some(count) = known.folders.get_mut(folder) else {
        return;
    };
    *count -= 1;
    if *count == 0 {
        known.folders.remove(folder);
        // A folder that is gone is not watched any more, which is what was wanted
        drop(watcher.unwatch(folder));
    }
}

/// Notes the open files `event` is about. What was only looked at is no change.
fn collect(event: &Event, known: &Known, changed: &mut HashSet<FilePath>) {
    if matches!(event.kind, EventKind::Access(_) | EventKind::Other) {
        return;
    }
    for path in &event.paths {
        if let Some(file) = FilePath::new(path).filter(|file| known.files.contains(file)) {
            changed.insert(file);
        }
    }
}

/// Tells the editor what each of `changed` holds, and forgets them. Returns whether the editor
/// is still there.
fn tell_all(input: &mpsc::Sender<Input>, changed: &mut HashSet<FilePath>) -> bool {
    changed.drain().all(|path| tell(input, &path))
}

/// Reads `path` and tells the editor what it holds. Returns whether the editor is still there.
/// A file that can't be read is not told: it is gone or in the middle of being replaced, and
/// the change that completes the replacement is read again.
fn tell(input: &mpsc::Sender<Input>, path: &FilePath) -> bool {
    let Ok(bytes) = fs::read(path.as_path()) else {
        return true;
    };
    input
        .send(Input::Changed {
            path: path.clone(),
            bytes: bytes.into_boxed_slice(),
        })
        .is_ok()
}

fn fail(input: &mpsc::Sender<Input>, error: &notify::Error) {
    drop(input.send(Input::Message(Message::Failed(Failure::Watch {
        reason: error.to_string().into(),
    }))));
}

#[cfg(test)]
mod tests {
    use std::{
        sync::{Mutex, MutexGuard, PoisonError},
        time::Instant,
    };

    use super::*;
    use crate::{files::testing, real_path};

    /// Long enough for the system to say what happened, and for the quiet after it.
    const WAIT: Duration = Duration::from_secs(30);

    /// Held by each test: watchers that start at the same time in one process lose each other's
    /// events on macOS, as seen, and the editor only ever has one.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn alone() -> MutexGuard<'static, ()> {
        ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Whether `inputs` has the file as `text` before `until`.
    fn hears(inputs: &mpsc::Receiver<Input>, text: &str, until: Instant) -> bool {
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match inputs.recv_timeout(left) {
                Ok(Input::Changed { bytes, .. }) if *bytes == *text.as_bytes() => return true,
                Ok(_) => {}
                Err(_) => return false,
            }
        }
        false
    }

    /// Runs `change` with 1, 2, ... until `inputs` has the file as `change` made it, and says
    /// whether it did. The system takes its time to start a watch, seconds on a loaded machine,
    /// and a change made before it has is not seen, so the change is made again. It also tells
    /// of what happened just before the watch began, which is an older text.
    fn is_told(inputs: &mpsc::Receiver<Input>, mut change: impl FnMut(u32) -> String) -> bool {
        let deadline = Instant::now() + WAIT;
        for round in 1.. {
            let text = change(round);
            if hears(inputs, &text, Instant::now() + Duration::from_millis(300)) {
                return true;
            }
            if Instant::now() > deadline {
                return false;
            }
        }
        false
    }

    #[test]
    fn a_write_to_an_open_file_is_read_and_told() {
        let _alone = alone();
        let folder = testing::folder("watch-write");
        let file = folder.join("a.txt");
        fs::write(&file, "one").unwrap();
        let (input, inputs) = mpsc::channel();
        let watch = Watch::new(input);
        watch.open(real_path::resolve(&file).unwrap());

        assert!(is_told(&inputs, |round| {
            fs::write(&file, format!("write {round}")).unwrap();
            format!("write {round}")
        }));
        drop(fs::remove_dir_all(&folder));
    }

    #[test]
    fn a_file_put_in_place_of_the_open_one_is_told_too() {
        let _alone = alone();
        let folder = testing::folder("watch-replace");
        let file = folder.join("a.txt");
        fs::write(&file, "one").unwrap();
        let (input, inputs) = mpsc::channel();
        let watch = Watch::new(input);
        watch.open(real_path::resolve(&file).unwrap());

        let staged = folder.join(".a.txt.new");
        assert!(is_told(&inputs, |round| {
            fs::write(&staged, format!("put {round}")).unwrap();
            fs::rename(&staged, &file).unwrap();
            format!("put {round}")
        }));
        drop(fs::remove_dir_all(&folder));
    }

    #[test]
    fn a_file_that_is_not_open_or_not_open_any_more_is_not_told() {
        let _alone = alone();
        let folder = testing::folder("watch-closed");
        let open = folder.join("open.txt");
        let other = folder.join("other.txt");
        fs::write(&open, "a").unwrap();
        fs::write(&other, "b").unwrap();
        let open = real_path::resolve(&open).unwrap();
        let other = real_path::resolve(&other).unwrap();
        let (input, inputs) = mpsc::channel();
        let watch = Watch::new(input);
        watch.open(open.clone());
        watch.open(other.clone());
        watch.close(other.clone());

        let told_open = is_told(&inputs, |round| {
            fs::write(other.as_path(), format!("other {round}")).unwrap();
            fs::write(open.as_path(), format!("open {round}")).unwrap();
            format!("open {round}")
        });
        assert!(told_open);
        // What was told of the closed file is still in the channel, since it comes before
        while let Ok(input) = inputs.recv_timeout(QUIET * 4) {
            assert!(
                matches!(&input, Input::Changed { path, .. } if *path == open),
                "only the open file: {input:?}"
            );
        }
        drop(fs::remove_dir_all(&folder));
    }
}
