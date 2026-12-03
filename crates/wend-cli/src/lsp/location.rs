//! Where a server runs and how a path is named to it.

use std::{
    ffi::OsString,
    fmt::Write,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

use lsp_types::Uri;

/// The root of the project `file` is in: the topmost folder above it with one of `markers`, or
/// its own folder when none has.
pub(super) fn root<'a>(file: &'a Path, markers: &[Box<str>]) -> &'a Path {
    let folder = file.parent().unwrap_or(file);
    folder
        .ancestors()
        .filter(|above| markers.iter().any(|marker| above.join(&**marker).exists()))
        .last()
        .unwrap_or(folder)
}

/// The `file://` URI of the absolute `path`.
pub(super) fn uri(path: &Path) -> Uri {
    let mut text = String::from("file://");
    for &byte in path.as_os_str().as_bytes() {
        if byte.is_ascii_alphanumeric() || b"/-._~".contains(&byte) {
            text.push(char::from(byte));
        } else {
            write!(text, "%{byte:02X}").expect("writing to a string doesn't fail");
        }
    }
    text.parse().expect("every other byte was escaped")
}

/// The path a server names with `uri`, none when it isn't a file on this machine.
pub(super) fn path(uri: &str) -> Option<Box<Path>> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') {
        return None;
    }
    let mut bytes = Vec::with_capacity(rest.len());
    let mut rest = rest.bytes();
    while let Some(byte) = rest.next() {
        if byte != b'%' {
            bytes.push(byte);
            continue;
        }
        let high = char::from(rest.next()?).to_digit(16)?;
        let low = char::from(rest.next()?).to_digit(16)?;
        bytes.push(u8::try_from(high * 16 + low).expect("two hex digits are one byte"));
    }
    Some(PathBuf::from(OsString::from_vec(bytes)).into_boxed_path())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::files::testing::folder;

    #[test]
    fn the_topmost_folder_with_a_marker_is_the_root() {
        let folder = folder("lsp-root");
        let member = folder.join("project/member/src");
        fs::create_dir_all(&member).unwrap();
        fs::write(folder.join("project/Cargo.toml"), "").unwrap();
        fs::write(folder.join("project/member/Cargo.toml"), "").unwrap();
        let file = member.join("a.rs");

        assert_eq!(root(&file, &["Cargo.toml".into()]), folder.join("project"));
        assert_eq!(root(&file, &["none".into()]), member, "its own folder");
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn a_uri_reads_back_as_the_path_it_names() {
        let named = Path::new("/a b/é#%.rs");
        assert_eq!(path(uri(named).as_str()).as_deref(), Some(named));
        assert_eq!(
            path("file://localhost/a%2fb").as_deref(),
            Some(Path::new("/a/b")),
            "this machine by name, and lower case digits"
        );
        for other in ["untitled:a", "file://host/a", "file:///a%2", "file:///a%zz"] {
            assert_eq!(path(other), None, "{other} names no file here");
        }
    }

    #[test]
    fn a_uri_escapes_what_a_path_may_hold() {
        assert_eq!(
            uri(Path::new("/a b/é#%.rs")).as_str(),
            "file:///a%20b/%C3%A9%23%25.rs"
        );
    }
}
