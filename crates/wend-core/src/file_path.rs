use std::{
    path::{Component, Path, PathBuf},
    sync::Arc,
};

/// The one name the editor knows a file by: absolute, with no `.` or `..`, and, since only the
/// frontend can tell, with every link in it followed. A clone shares the text of the path.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FilePath(Arc<Path>);

impl FilePath {
    /// The path of a file the frontend has resolved, none when `resolved` is relative or has a
    /// `..` in it. That no link is left in it is for the caller to see to, since nothing here
    /// looks at the disk.
    #[must_use]
    pub fn new(resolved: &Path) -> Option<Self> {
        if !resolved.is_absolute() || resolved.components().any(|c| c == Component::ParentDir) {
            return None;
        }
        // Collecting the components drops the `.` and the repeated slashes
        let normal: PathBuf = resolved.components().collect();
        Some(Self(normal.into()))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_absolute_path_with_no_way_up_is_one() {
        let path = FilePath::new(Path::new("//a/./b/")).unwrap();
        assert_eq!(path.as_path().as_os_str(), "/a/b", "one spelling");
        assert_eq!(FilePath::new(Path::new("a/b")), None, "relative");
        assert_eq!(FilePath::new(Path::new("/a/../b")), None, "needs the disk");
    }
}
