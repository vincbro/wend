//! What the tests of the editor read of a workspace that no caller of it needs: it is a child of
//! the workspace, so it sees what the workspace keeps without the workspace giving it out.

use std::path::Path;

use crop::Rope;
use wend_syntax::Loader;

use super::Workspace;
use crate::{FilePath, scratch::Scratch};

/// Gives back the loader of `workspace`, so the next editor of a fuzz run starts without making
/// one.
pub(in crate::editor) fn into_loader(workspace: Workspace) -> Loader {
    workspace.loader
}

/// The text of every document that has a path, the shown one and the others.
pub(in crate::editor) fn texts<'a>(
    workspace: &'a Workspace,
    scratch: &'a Scratch,
) -> Vec<(&'a FilePath, &'a Rope)> {
    let shown = workspace
        .shown_path()
        .map(|path| (path, scratch.buffer().rope()));
    let hidden = workspace
        .documents
        .iter()
        .filter_map(|document| Some((document.path()?, document.buffer().rope())));
    shown.into_iter().chain(hidden).collect()
}

/// The paths of the documents that are not shown.
pub(in crate::editor) fn hidden_paths(workspace: &Workspace) -> Vec<Option<&Path>> {
    workspace
        .documents
        .iter()
        .map(|document| document.path().map(FilePath::as_path))
        .collect()
}
