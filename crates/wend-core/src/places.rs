use std::{
    fmt::Write,
    path::{Component, Path, PathBuf},
};

/// Where the editor stands in the file system, which only the frontend can say: the root the
/// user works in and their home. With them the editor reads the paths the user
/// types, and shows the user the shortest true name for it.
///
/// Until the frontend says, the root is the root of the file system and there is no home, so
/// every path is shown as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Places {
    root: Box<Path>,
    home: Option<Box<Path>>,
}

impl Places {
    /// Places with `root` as the folder that relative paths start from, and `home` as what `~`
    /// stands for. Both are made absolute and normal, so a relative `root`
    /// is taken to start at the root of the file system.
    #[must_use]
    pub fn new(root: &Path, home: Option<&Path>) -> Self {
        let from_top = Self::default();
        Self {
            root: from_top.normal(root),
            home: home.map(|home| from_top.normal(home)),
        }
    }

    /// The folder the user works in.
    #[must_use]
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The absolute spelling of `typed`, a path as a user writes it: a leading `~` is the home
    /// and a relative path starts at the root. A `..` stays, since what it means after a link is
    /// for the disk to say.
    #[must_use]
    pub fn expand(&self, typed: &Path) -> Box<Path> {
        let mut components = typed.components().peekable();
        let mut path = match (components.peek(), &self.home) {
            (Some(Component::Normal(name)), Some(home)) if *name == "~" => {
                components.next();
                home.to_path_buf()
            }
            _ if typed.is_absolute() => PathBuf::new(),
            _ => self.root.to_path_buf(),
        };
        path.extend(components);
        path.into_boxed_path()
    }

    /// `typed` expanded, with `.` and `..` taken out by text alone.
    fn normal(&self, typed: &Path) -> Box<Path> {
        let mut path = PathBuf::new();
        for component in self.expand(typed).components() {
            match component {
                Component::CurDir => {}
                Component::ParentDir => go_up(&mut path),
                other => path.push(other),
            }
        }
        path.into_boxed_path()
    }

    /// How the user is told about `path`, which is absolute: relative to the root when it is
    /// in it, with `~` for the home when it is in that, and as it is otherwise. The root itself
    /// is `.`.
    #[must_use]
    pub fn shown(&self, path: &Path) -> String {
        let mut out = String::new();
        self.write_shown(path, &mut out);
        out
    }

    /// Replaces the contents of `out` with what `shown` says of `path`.
    pub fn write_shown(&self, path: &Path, out: &mut String) {
        out.clear();
        let in_root = path.strip_prefix(&self.root).ok();
        let in_home = self
            .home
            .as_deref()
            .and_then(|home| path.strip_prefix(home).ok());
        let (prefix, rest) = match (in_root, in_home) {
            (Some(inside), _) if inside.as_os_str().is_empty() => (".", None),
            (Some(inside), _) => ("", Some(inside)),
            (None, Some(inside)) if inside.as_os_str().is_empty() => ("~", None),
            (None, Some(inside)) => ("~/", Some(inside)),
            (None, None) => ("", Some(path)),
        };
        out.push_str(prefix);
        if let Some(rest) = rest {
            write!(out, "{}", rest.display()).expect("writing to a string can't fail");
        }
    }
}

/// Takes the last name off `path`, but never the root: the parent of the root is the root.
fn go_up(path: &mut PathBuf) {
    if !matches!(
        path.components().next_back(),
        Some(Component::RootDir) | None
    ) {
        path.pop();
    }
}

impl Default for Places {
    fn default() -> Self {
        Self {
            root: Path::new("/").into(),
            home: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::{collection, prelude::*};

    use super::*;

    /// A path made of the names that matter: dots, a tilde, empty names and plain ones, with
    /// or without a root.
    fn typed() -> impl Strategy<Value = String> {
        let name = prop_oneof![
            Just(String::new()),
            Just(".".to_owned()),
            Just("..".to_owned()),
            Just("~".to_owned()),
            "[a-c]{1,2}",
        ];
        (any::<bool>(), collection::vec(name, 0..8)).prop_map(|(rooted, names)| {
            format!("{}{}", if rooted { "/" } else { "" }, names.join("/"))
        })
    }

    proptest! {
        #[test]
        fn a_path_comes_out_absolute_with_no_dots_and_the_same_again(
            typed in typed(),
            has_home in any::<bool>(),
        ) {
            let home = has_home.then_some(Path::new("/home/x"));
            let places = Places::new(Path::new("/work/wend"), home);
            let path = places.normal(Path::new(&typed));

            prop_assert!(path.is_absolute(), "got {path:?} from {typed:?}");
            prop_assert!(
                path.components().all(|part| !matches!(part, Component::CurDir | Component::ParentDir)),
                "no dots are left, got {path:?} from {typed:?}"
            );
            prop_assert_eq!(
                places.normal(&path),
                path,
                "a path that is absolute and normal stays as it is"
            );
        }
    }

    fn places() -> Places {
        Places::new(Path::new("/work/wend"), Some(Path::new("/home/x")))
    }

    #[test]
    fn a_relative_and_an_absolute_spelling_are_one_path() {
        assert_eq!(
            places().normal(Path::new("src/a.rs")),
            places().normal(Path::new("/work/wend/src/a.rs")),
            "a relative path starts at the root"
        );
    }

    #[test]
    fn dots_and_slashes_are_taken_out() {
        assert_eq!(
            &*places().normal(Path::new("/a/./b/../c//d/")),
            Path::new("/a/c/d"),
            "a dot goes, a double dot takes its parent with it, and the slashes are one"
        );
    }

    #[test]
    fn the_parent_of_the_root_is_the_root() {
        assert_eq!(&*places().normal(Path::new("/../../a")), Path::new("/a"));
        assert_eq!(
            &*places().normal(Path::new("../../../../../a")),
            Path::new("/a"),
            "going up from a relative path ends at the root too"
        );
    }

    #[test]
    fn a_tilde_is_the_home_only_at_the_start() {
        let places = places();

        assert_eq!(
            &*places.normal(Path::new("~/a.txt")),
            Path::new("/home/x/a.txt")
        );
        assert_eq!(&*places.normal(Path::new("~")), Path::new("/home/x"));
        assert_eq!(
            &*places.normal(Path::new("a/~/b")),
            Path::new("/work/wend/a/~/b"),
            "a folder called ~ further in is a folder"
        );
    }

    #[test]
    fn a_tilde_is_a_name_without_a_home() {
        assert_eq!(
            &*Places::default().normal(Path::new("~/a")),
            Path::new("/~/a"),
            "nothing says where the home is"
        );
    }

    #[test]
    fn a_file_in_the_root_is_shown_relative() {
        let places = places();

        assert_eq!(places.shown(Path::new("/work/wend/src/a.rs")), "src/a.rs");
        assert_eq!(places.shown(Path::new("/work/wend")), ".");
    }

    #[test]
    fn a_file_in_the_home_but_not_the_root_is_shown_with_a_tilde() {
        let places = places();

        assert_eq!(
            places.shown(Path::new("/home/x/notes/a.md")),
            "~/notes/a.md"
        );
        assert_eq!(places.shown(Path::new("/home/x")), "~");
    }

    #[test]
    fn a_file_anywhere_else_is_shown_absolute() {
        assert_eq!(places().shown(Path::new("/etc/hosts")), "/etc/hosts");
        assert_eq!(
            places().shown(Path::new("/work/wendy/a")),
            "/work/wendy/a",
            "a folder that only starts with the name of the root isn't in it"
        );
    }

    #[test]
    fn the_root_wins_over_the_home_when_it_is_in_the_home() {
        let places = Places::new(Path::new("/home/x/code"), Some(Path::new("/home/x")));

        assert_eq!(places.shown(Path::new("/home/x/code/a.rs")), "a.rs");
        assert_eq!(places.shown(Path::new("/home/x/b.rs")), "~/b.rs");
    }
}
