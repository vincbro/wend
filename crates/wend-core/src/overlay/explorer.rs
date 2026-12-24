//! Collapsible directory-tree + syntax-highlighted preview overlay (`<leader>e`, **Files**)
//! for browsing the repository directory tree and opening files in `Scratch`.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    path::{Path, PathBuf},
    result,
};

use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::Mode;
use wend_ui::Handled;
use wend_widgets::window::Shape;

use super::{
    Overlay, Result,
    widgets::{PreviewContext, PreviewPane, SplitFocus, next_guide_stack, write_tree_guides},
};
use crate::{
    config::{Config, Target},
    highlighted::Highlighted,
    input::{
        DirEntry, PreviewFile,
        action::{Action, EditorAction, ExplorerAction, OverlayAction, OverlayKind},
        key::{Key, KeyCode},
    },
    output::Output,
    text_box::{StyledText, TextBox},
};

/// Preview request IDs used by `ExplorerOverlay` sit in a disjoint high range so they never
/// collide with `SearchOverlay`'s low counter.
const PREVIEW_ID_BASE: u64 = 1_000_000_000;

#[derive(Debug, Clone)]
struct VisibleRow {
    path: Box<Path>,
    is_dir: bool,
    parent: Option<Box<Path>>,
}

/// File tree explorer with live right-hand file previews.
///
/// After every public call `tree` is read-only and never in insert mode, and `preview` maintains
/// its own invariants. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct ExplorerOverlay {
    root: PathBuf,
    tree: TextBox,
    preview: PreviewPane,
    entries: HashMap<PathBuf, Box<[DirEntry]>>,
    expanded: HashSet<PathBuf>,
    rows: Vec<VisibleRow>,
    next_preview_id: u64,
    active_preview_id: Option<(u64, PathBuf)>,
    followed_file: Option<Box<Path>>,
    pending_outputs: VecDeque<Output>,
}

impl ExplorerOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let empty = Rect::new(0, 0, Area::new(0, 0));
        let mut tree = TextBox::new(empty, config, Target::Overlay(OverlayKind::Explorer))?;
        tree.text_mut().set_read_only(true);
        tree.set_searchable(true);
        tree.text_mut().set_growable();

        let preview = PreviewPane::new(config, "Select a file to preview its contents.")?;
        let overlay = Self {
            root: PathBuf::new(),
            tree,
            preview,
            entries: HashMap::new(),
            expanded: HashSet::new(),
            rows: Vec::new(),
            next_preview_id: PREVIEW_ID_BASE,
            active_preview_id: None,
            followed_file: None,
            pending_outputs: VecDeque::new(),
        };
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open_files(&mut self, root: PathBuf, outputs: &mut Vec<Output>) {
        self.root.clone_from(&root);
        self.entries.clear();
        self.expanded.clear();
        self.expanded.insert(root.clone());
        self.rows.clear();
        self.followed_file = None;
        self.active_preview_id = None;
        self.pending_outputs.clear();
        self.preview.set_focus(SplitFocus::Left);
        self.tree.set_frozen(false);
        self.preview.set_text("", "Loading directory...");
        outputs.push(Output::ListDir {
            path: root.into_boxed_path(),
        });
        self.rebuild_tree();
        self.check_invariants();
    }

    pub(crate) fn take_dir_entries(
        &mut self,
        path: &Path,
        entries: Box<[DirEntry]>,
        outputs: &mut Vec<Output>,
    ) {
        if !path.starts_with(&self.root) {
            return;
        }
        self.entries.insert(path.to_path_buf(), entries);
        self.rebuild_tree();
        self.follow_selected_file();
        outputs.extend(self.pending_outputs.drain(..));
        self.check_invariants();
    }

    /// Shows a loaded file preview if `id` matches our latest request. Returns `Ok((text_box, path))`
    /// when the preview text changed and should be syntax-highlighted, or `Err(file)` when the
    /// response wasn't ours (or couldn't be highlighted).
    pub(crate) fn show_preview(
        &mut self,
        id: u64,
        file: PreviewFile,
    ) -> result::Result<(Highlighted<'_>, PathBuf), PreviewFile> {
        let Some((expected_id, path)) = self.active_preview_id.as_ref() else {
            return Err(file);
        };
        if *expected_id != id {
            return Err(file);
        }
        let path = path.clone();
        let label = path
            .strip_prefix(&self.root)
            .unwrap_or(&path)
            .display()
            .to_string();
        match file {
            PreviewFile::Text { text, .. } => {
                self.preview.set_text(&label, &text);
                self.check_invariants();
                Ok((self.preview.highlighted(), path))
            }
            PreviewFile::Unavailable { reason } => {
                self.preview
                    .set_text(&label, &format!("(preview unavailable: {reason})"));
                self.check_invariants();
                Err(PreviewFile::Unavailable { reason })
            }
        }
    }

    #[must_use]
    pub(crate) fn focused_preview_context(&self) -> Option<PreviewContext> {
        self.preview.focused_context()
    }

    fn rebuild_tree(&mut self) {
        let prev_path = self
            .rows
            .get(self.tree.text().head_line())
            .map(|row| row.path.clone());
        self.rows.clear();
        let mut styled = StyledText::new();
        let root = self.root.clone();
        self.append_children(&root, &[], &mut styled);
        if self.rows.is_empty() {
            styled.push_styled("(empty folder)", Tag::LineNumber);
        }
        styled.apply(&mut self.tree);
        if let Some(prev) = prev_path
            && let Some(line) = self.rows.iter().position(|row| row.path == prev)
        {
            self.tree.text_mut().go_to_line(line + 1);
        }
    }

    fn append_children(&mut self, dir: &Path, guides: &[bool], styled: &mut StyledText) {
        let Some(children) = self.entries.get(dir).cloned() else {
            return;
        };
        let count = children.len();
        for (index, entry) in children.iter().enumerate() {
            let is_last = index + 1 == count;
            let child_path = dir.join(entry.name.as_ref());
            let is_expanded = entry.is_dir && self.expanded.contains(&child_path);
            if !self.rows.is_empty() {
                styled.newline();
            }
            write_tree_guides(guides, is_last, styled);
            format_entry_label(entry, is_expanded, styled);

            let parent = (dir != self.root).then(|| Box::<Path>::from(dir));
            self.rows.push(VisibleRow {
                path: child_path.as_path().into(),
                is_dir: entry.is_dir,
                parent,
            });
            if is_expanded {
                let next_guides = next_guide_stack(guides, is_last);
                self.append_children(&child_path, &next_guides, styled);
            }
        }
    }

    fn toggle_selected_dir(&mut self) {
        let Some(row) = self.rows.get(self.tree.text().head_line()).cloned() else {
            return;
        };
        if !row.is_dir {
            return;
        }
        if self.expanded.remove(row.path.as_ref()) {
            self.rebuild_tree();
        } else {
            self.expanded.insert(row.path.to_path_buf());
            if !self.entries.contains_key(row.path.as_ref()) {
                self.pending_outputs
                    .push_back(Output::ListDir { path: row.path });
            }
            self.rebuild_tree();
        }
    }

    fn collapse_or_parent(&mut self) {
        let Some(row) = self.rows.get(self.tree.text().head_line()).cloned() else {
            return;
        };
        if row.is_dir && self.expanded.remove(row.path.as_ref()) {
            self.rebuild_tree();
            return;
        }
        if let Some(parent) = row.parent
            && let Some(line) = self.rows.iter().position(|item| item.path == parent)
        {
            self.tree.text_mut().go_to_line(line + 1);
            self.follow_selected_file();
        }
    }

    fn follow_selected_file(&mut self) {
        let Some(row) = self.rows.get(self.tree.text().head_line()).cloned() else {
            return;
        };
        if row.is_dir {
            self.followed_file = None;
            let count = self
                .entries
                .get(row.path.as_ref())
                .map_or(0, |items| items.len());
            let label = row
                .path
                .strip_prefix(&self.root)
                .unwrap_or(&row.path)
                .display()
                .to_string();
            let msg = if self.entries.contains_key(row.path.as_ref()) {
                format!("{label}/\n\n{count} items — press Enter or l to expand/collapse.")
            } else {
                format!("{label}/\n\nPress Enter or l to expand folder.")
            };
            self.preview.set_text(&label, &msg);
            return;
        }
        if self.followed_file.as_ref() == Some(&row.path) {
            return;
        }
        self.followed_file = Some(row.path.clone());
        let id = self.next_preview_id;
        self.next_preview_id += 1;
        self.active_preview_id = Some((id, row.path.to_path_buf()));
        self.pending_outputs
            .push_back(Output::Preview { id, path: row.path });
    }
}

fn format_entry_label(entry: &DirEntry, is_expanded: bool, styled: &mut StyledText) {
    if !entry.is_dir {
        styled.push_styled("  ", Tag::LineNumber);
        styled.push(&entry.name);
        return;
    }
    let icon = if is_expanded { "▾ " } else { "▸ " };
    styled.push_styled(icon, Tag::Info);
    styled.push_styled(&format!("{}/", entry.name), Tag::Info);
}

impl Overlay for ExplorerOverlay {
    fn title(&self) -> &'static str {
        "Files"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter open · l/h expand · Tab preview · Esc close")
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if key.code == KeyCode::Tab && !key.modifiers.control && !key.modifiers.alt {
            self.preview.toggle_focus();
            self.tree
                .set_frozen(self.preview.focus() != SplitFocus::Left);
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        if self.preview.focus() == SplitFocus::Preview {
            let handled = self.preview.key_press(key, requests);
            self.check_invariants();
            return Ok(handled);
        }

        // A key that a combo is waiting for is the tree's, whatever it does here by itself
        let is_own_key = !self.tree.is_combo_pending();
        if is_own_key
            && key == Key::new(KeyCode::Char('l'))
            && self.tree.text().mode() == Mode::Normal
            && let Some(row) = self.rows.get(self.tree.text().head_line())
            && row.is_dir
        {
            self.toggle_selected_dir();
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        if is_own_key
            && key == Key::new(KeyCode::Char('h'))
            && self.tree.text().mode() == Mode::Normal
        {
            self.collapse_or_parent();
            self.check_invariants();
            return Ok(Handled::Consumed);
        }

        let handled = self.tree.key_press(key, requests);
        if self.tree.text().mode() == Mode::Insert {
            self.tree.text_mut().set_mode(Mode::Normal);
        }
        let picked = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Explorer(ExplorerAction::Pick))
            )
        });
        if !picked {
            self.follow_selected_file();
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| {
            !matches!(
                action,
                Action::Overlay(OverlayAction::Explorer(ExplorerAction::Pick))
            )
        });
        let Some(row) = self.rows.get(self.tree.text().head_line()).cloned() else {
            self.check_invariants();
            return Ok(Handled::Consumed);
        };
        if row.is_dir {
            self.toggle_selected_dir();
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        requests.push(Action::Editor(EditorAction::Open(row.path)));
        self.check_invariants();
        Ok(Handled::Close)
    }

    fn close(&mut self) -> Option<Output> {
        self.tree.close_find();
        self.preview.close_find();
        self.check_invariants();
        None
    }

    fn take_output(&mut self) -> Option<Output> {
        self.pending_outputs.pop_front()
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.tree.set_config(config)?;
        self.preview.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn shape(&self) -> Option<Shape> {
        None
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.tree.check_invariants();
        self.preview.check_invariants();
        assert!(
            self.tree.text().is_read_only(),
            "explorer tree is read-only"
        );
        assert!(
            self.tree.text().mode() != Mode::Insert,
            "explorer tree never enters insert mode"
        );
    }
}

impl Element for ExplorerOverlay {
    fn is_dirty(&self) -> bool {
        self.tree.is_dirty() || self.preview.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        let list_rows = self.tree.rows(cols, max).max(1);
        max.min(20).max(list_rows).min(max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let title = self.title();
        let hint = self.footer_hint();
        self.preview
            .render_two_windows(rect, title, hint, &mut self.tree, canvas);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explorer_lists_expands_and_previews_files() {
        let config = Config::default();
        let mut overlay = ExplorerOverlay::new(&config).unwrap();
        let mut outputs = Vec::new();
        overlay.open_files(PathBuf::from("/repo"), &mut outputs);
        assert!(matches!(
            outputs.as_slice(),
            [Output::ListDir { path }] if path.as_ref() == Path::new("/repo")
        ));
        outputs.clear();

        overlay.take_dir_entries(
            Path::new("/repo"),
            [
                DirEntry {
                    name: "src".into(),
                    is_dir: true,
                },
                DirEntry {
                    name: "README.md".into(),
                    is_dir: false,
                },
            ]
            .into(),
            &mut outputs,
        );
        assert_eq!(overlay.rows.len(), 2);

        let mut requests = Vec::new();
        drop(overlay.key_press(Key::new(KeyCode::Char('l')), &mut requests));
        assert!(matches!(
            overlay.take_output(),
            Some(Output::ListDir { path }) if path.as_ref() == Path::new("/repo/src")
        ));
    }

    #[test]
    fn the_second_key_of_a_combo_is_not_the_explorers() {
        let config = Config::default();
        let mut overlay = ExplorerOverlay::new(&config).unwrap();
        let mut outputs = Vec::new();
        overlay.open_files(PathBuf::from("/repo"), &mut outputs);
        outputs.clear();
        let folder = DirEntry {
            name: "src".into(),
            is_dir: true,
        };
        overlay.take_dir_entries(Path::new("/repo"), [folder].into(), &mut outputs);
        let mut requests = Vec::new();
        let mut press = |overlay: &mut ExplorerOverlay, keys: &str| {
            for character in keys.chars() {
                drop(overlay.key_press(Key::new(KeyCode::Char(character)), &mut requests));
            }
        };

        press(&mut overlay, "gl");
        assert!(overlay.take_output().is_none(), "`gl` expanded the folder");
        assert!(overlay.tree.text().selection().head() > 0, "`gl` stayed");
        press(&mut overlay, "gh");
        assert_eq!(overlay.tree.text().selection().head(), 0, "`gh` stayed");
        press(&mut overlay, "fl");
        assert!(overlay.take_output().is_none(), "`fl` expanded the folder");
        assert!(!overlay.tree.is_combo_pending());
    }
}
