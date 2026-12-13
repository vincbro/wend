//! The folders the user trusts. A server runs the code of the project it is started in, so
//! none is started outside of these.

use std::{
    ffi::OsStr,
    fs::{self, File},
    io::{self, Write},
    os::unix::ffi::OsStrExt,
    path::{Component, Path},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

static STAGED_COUNTER: AtomicU64 = AtomicU64::new(0);

#[cfg(test)]
mod fuzz;

/// The trusted folders and the file they are saved in, one folder on each line.
///
/// A folder is trusted when it or a folder above it is on the list.
///
/// After every call each folder on the list is absolute with no `..`, since an empty or
/// relative one would cover more than was meant. `check_invariants` checks it.
#[derive(Debug, Default)]
pub(crate) struct Trust {
    /// None keeps the list only until the end.
    file: Option<Box<Path>>,
    folders: Vec<Box<Path>>,
}

impl Trust {
    /// Reads the list saved in `file`. One that can't be read trusts nothing, and neither does
    /// a last line with no line break, which is what is left of a longer one.
    pub(crate) fn load(file: Option<Box<Path>>) -> Self {
        let bytes = file.as_deref().and_then(|file| fs::read(file).ok());
        let folders = bytes
            .unwrap_or_default()
            .split_inclusive(|&byte| byte == b'\n')
            .filter_map(|line| line.strip_suffix(b"\n"))
            .map(|line| Path::new(OsStr::from_bytes(line)))
            .filter(|folder| is_normal(folder))
            .map(Box::from)
            .collect();
        let trust = Self { file, folders };
        trust.check_invariants();
        trust
    }

    pub(crate) fn covers(&self, path: &Path) -> bool {
        is_normal(path) && self.folders.iter().any(|folder| path.starts_with(folder))
    }

    /// Trusts `folder`, or stops trusting it, which also takes the folders above it off the
    /// list. The change holds even when it can't be saved. A folder that isn't absolute, or has
    /// a `..` in it, is left alone.
    pub(crate) fn set(&mut self, folder: &Path, trusted: bool) -> io::Result<()> {
        if !is_normal(folder) {
            return Ok(());
        }
        if !trusted {
            self.folders.retain(|known| !folder.starts_with(known));
        } else if !self.covers(folder) {
            self.folders.push(folder.into());
        }
        self.check_invariants();
        self.save()
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            self.folders.iter().all(|folder| is_normal(folder)),
            "only absolute folders with no `..` are trusted"
        );
    }

    fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let mut bytes = Vec::new();
        for folder in &self.folders {
            let line = folder.as_os_str().as_bytes();
            // It would be read back as other folders
            if !line.contains(&b'\n') {
                bytes.extend_from_slice(line);
                bytes.push(b'\n');
            }
        }
        if let Some(directory) = file.parent() {
            fs::create_dir_all(directory)?;
        }
        // Written whole to a PID-scoped temp file beside it, synced, and renamed over so
        // concurrent saves don't race and a mid-write crash leaves the old list intact
        let n = STAGED_COUNTER.fetch_add(1, Ordering::Relaxed);
        let new = file.with_extension(format!("new.{}.{n}", process::id()));
        let mut staged = File::create(&new)?;
        staged.write_all(&bytes)?;
        staged.sync_all()?;
        drop(staged);
        fs::rename(new, file)
    }
}

/// Whether `path` starts at the root and never climbs, so being under it can be told from its
/// spelling.
fn is_normal(path: &Path) -> bool {
    path.is_absolute()
        && path
            .components()
            .all(|component| component != Component::ParentDir)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::testing::folder;

    #[test]
    fn what_is_trusted_is_saved_and_covers_what_is_under_it() {
        let folder = folder("trust");
        let file = folder.join("data/trusted");
        let mut trust = Trust::load(Some(file.clone().into()));
        assert!(!trust.covers(Path::new("/p")), "nothing at first");

        trust.set(Path::new("/p"), true).unwrap();

        let mut read = Trust::load(Some(file.clone().into()));
        assert!(read.covers(Path::new("/p/a")));
        assert!(!read.covers(Path::new("/pa")), "not by the spelling");
        read.set(Path::new("/p/a"), false).unwrap();
        assert!(!Trust::load(Some(file.into())).covers(Path::new("/p/a")));
        drop(fs::remove_dir_all(folder));
    }
}
