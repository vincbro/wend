//! Finds the one path the editor knows a file by.

use std::{
    fs, io,
    path::{Path, PathBuf},
};

use wend_core::FilePath;

/// How many links to a file that isn't there are followed before it is taken for a loop.
const MAX_LINKS: usize = 40;

/// The path of the file the absolute `path` names, with every link and `..` followed, and with
/// the case the disk has. A file that isn't there yet is resolved as far as it is there, since
/// it is a save away from being one.
pub(crate) fn resolve(path: &Path) -> io::Result<FilePath> {
    let real = follow(path, MAX_LINKS)?;
    FilePath::new(&real).ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))
}

fn follow(path: &Path, links: usize) -> io::Result<PathBuf> {
    let missing = match fs::canonicalize(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => error,
        found => return found,
    };
    // A `..` after what isn't there has nothing to lead up from
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(missing);
    };
    let Ok(target) = fs::read_link(path) else {
        return Ok(follow(parent, links)?.join(name));
    };
    let Some(links) = links.checked_sub(1) else {
        return Err(io::Error::other("too many levels of links"));
    };
    follow(&parent.join(target), links)
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;

    use super::*;
    use crate::files::testing::folder;

    #[test]
    fn links_and_the_way_up_are_followed_whether_or_not_the_file_is_there() {
        // The temporary folder is itself behind a link on some systems
        let folder = fs::canonicalize(folder("resolve")).unwrap();
        fs::create_dir_all(folder.join("real/sub")).unwrap();
        fs::write(folder.join("real/a"), "").unwrap();
        symlink("real/a", folder.join("link")).unwrap();
        symlink("real/sub", folder.join("into")).unwrap();
        symlink("real/new", folder.join("dangling")).unwrap();
        symlink("loop", folder.join("loop")).unwrap();
        let resolved = |name: &str| {
            resolve(&folder.join(name))
                .map(|path| path.as_path().strip_prefix(&folder).unwrap().to_owned())
                .map_err(|error| error.kind())
        };

        for (typed, real) in [
            ("real/a", "real/a"),
            ("link", "real/a"),
            ("into/../a", "real/a"),
            ("into/new", "real/sub/new"),
            ("dangling", "real/new"),
            ("none/deeper/new", "none/deeper/new"),
        ] {
            assert_eq!(resolved(typed), Ok(PathBuf::from(real)), "{typed}");
        }
        assert!(resolved("loop").is_err(), "a link to itself leads nowhere");
        assert_eq!(
            resolved("none/../a"),
            Err(io::ErrorKind::NotFound),
            "there is no folder to lead up from"
        );
        drop(fs::remove_dir_all(folder));
    }
}
