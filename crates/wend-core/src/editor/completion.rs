//! Completing what is typed: asking a language server as words are typed, ranking what it
//! offers against them as the typing goes on, and putting the entry picked in the text.

use std::{fmt::Write as _, iter, ops::Range, time::Duration};

use crop::Rope;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};
use wend_term::theme::Tag;
use wend_text::{
    Mode,
    text::{Paint, TextEdit},
};
use wend_widgets::notifications::MessageKind;

use super::Editor;
use crate::{
    FilePath, actions, completion,
    completion::{CompletionAnswer, CompletionItem, Resolved, Trigger},
    output::Output,
    overlay,
    overlay::Place,
};

#[cfg(test)]
mod fuzz;

/// The rows the menu takes when the config has no most.
const DEFAULT_ROWS: usize = 10;

/// The columns of the menu's text when the config has no most.
const DEFAULT_COLUMNS: usize = 60;

/// The fewest columns a row has, so the lines of an import under the rows mostly fit.
const MIN_ROW: usize = 32;

/// The most columns the names of the entries take, so one long name leaves room for the rest.
const MOST_LABEL: usize = 24;

/// What the user is offered to complete, with what of it matches what is typed.
///
/// After every public call each number of `shown` is of an item, `selected` is one of them and
/// the entries in view, from `top` on, hold it. `check_invariants` checks them.
#[derive(Debug)]
struct Menu {
    /// The id of the request that made it.
    id: u64,
    /// The columns of the names, and of a whole row, which are of all the items and not of the
    /// ones in view, so the box keeps its width as the pick goes through them.
    label_width: usize,
    row_width: usize,
    path: FilePath,
    items: Box<[CompletionItem]>,
    /// Whether more typing may make what the server offers longer.
    is_incomplete: bool,
    /// The numbers of the items that match what is typed, the best first.
    shown: Vec<usize>,
    /// The entry picked, as a place in `shown`.
    selected: usize,
    /// The first entry of `shown` that is in view.
    top: usize,
    /// The place the typing was last matched at, so what hasn't moved isn't matched again.
    matched: Option<(u64, usize)>,
}

/// A request to fill in what an item left out, which wasn't answered.
#[derive(Debug)]
struct Resolving {
    id: u64,
    /// The number of the item among the items of the menu.
    item: usize,
    /// The id of the menu it was asked for.
    menu: u64,
    /// Whether this entry is taken as soon as it is filled in.
    accept: bool,
}

/// Scratch buffers kept on `Completion` so filtering and drawing reuse their memory.
#[derive(Debug)]
struct MenuScratch {
    typed_text: String,
    typed_spans: Vec<(usize, Option<Range<usize>>)>,
    scores: Vec<(u32, usize)>,
    text: String,
    paints: Vec<Paint>,
}

impl MenuScratch {
    const fn new() -> Self {
        Self {
            typed_text: String::new(),
            typed_spans: Vec::new(),
            scores: Vec::new(),
            text: String::new(),
            paints: Vec::new(),
        }
    }
}

/// A request for completions that wasn't answered.
#[derive(Debug)]
struct Waiting {
    place: Place,
    trigger: Trigger,
}

/// What the editor knows of the completions being asked for and shown.
///
/// After every public call a menu that is shown has an entry to pick, which `check_invariants`
/// checks.
#[derive(Debug)]
pub(super) struct Completion {
    /// The id of the last request. Ids are never used again, so a late answer to an older one is
    /// told apart.
    last_id: u64,
    waiting: Option<Waiting>,
    /// The id of the last request to fill in an item.
    last_resolve_id: u64,
    resolving: Option<Resolving>,
    /// When the next request is to be made, and why.
    due: Option<(Duration, Trigger)>,
    menu: Option<Menu>,
    scratch: MenuScratch,
    /// The file, its version and its length when the typing was last looked at, so a key that
    /// only moves is told apart from one that types.
    seen: Option<(FilePath, u64, usize)>,
    /// The time since the editor started, as last told.
    now: Duration,
}

impl Completion {
    pub(super) const fn new() -> Self {
        Self {
            last_id: 0,
            waiting: None,
            last_resolve_id: 0,
            resolving: None,
            due: None,
            menu: None,
            scratch: MenuScratch::new(),
            seen: None,
            now: Duration::ZERO,
        }
    }

    /// When a request is next due, none while there is none.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.due.map(|(at, _)| at)
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        if let Some(menu) = &self.menu {
            assert!(
                menu.shown.iter().all(|&at| at < menu.items.len()),
                "an entry shown is of an item there is"
            );
            assert!(
                menu.selected < menu.shown.len(),
                "a menu with nothing in it is closed, and the entry picked is one of those shown"
            );
            assert!(
                menu.top <= menu.selected,
                "the entry picked is not above the view"
            );
        }
    }
}

/// The columns `text` takes.
fn text_width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// Appends `text` on one line to `out`, cut to `width` columns with a `…` where it is cut, and
/// returns how many columns were appended.
fn push_fitted(text: &str, width: usize, out: &mut String) -> usize {
    let total: usize = on_one_line(text)
        .map(|glyph| UnicodeWidthChar::width(glyph).unwrap_or(0))
        .sum();
    if total <= width {
        out.extend(on_one_line(text));
        return total;
    }
    // The last column is the mark of the cut
    let mut used = 0;
    for glyph in on_one_line(text) {
        let glyph_width = UnicodeWidthChar::width(glyph).unwrap_or(0);
        if used + glyph_width >= width {
            break;
        }
        out.push(glyph);
        used += glyph_width;
    }
    out.push('…');
    used + 1
}

/// Returns `text` after the prefix in `rope[range]`, or none when `text` doesn't start with it.
fn strip_rope_prefix<'a>(text: &'a str, rope: &Rope, range: Range<usize>) -> Option<&'a str> {
    let mut rest = text;
    for chunk in rope.byte_slice(range).chunks() {
        rest = rest.strip_prefix(chunk)?;
    }
    Some(rest)
}

/// Puts what the server said of `item` in it, as far as it is as it can still be made.
fn fill_in(item: &mut CompletionItem, resolved: Resolved, rope: &Rope) {
    if let Some(detail) = resolved.detail {
        item.detail = Some(detail);
    }
    // What is before the word is as it was when asked, and what is after isn't
    let is_before = resolved
        .extra
        .iter()
        .all(|edit| edit.range.end <= item.edit.range.start);
    if is_before && actions::check_edits(&resolved.extra, rope).is_none() {
        item.extra = resolved.extra;
    }
}

/// `text` with its line breaks as blanks, for a row of the menu.
fn on_one_line(text: &str) -> impl Iterator<Item = char> {
    text.chars().map(|c| if c == '\n' { ' ' } else { c })
}

impl Editor {
    /// How many entries the menu shows at once.
    fn menu_rows(&self) -> usize {
        match usize::from(self.config.completion.max_height) {
            0 => DEFAULT_ROWS,
            most => most.saturating_sub(2).max(1),
        }
    }

    /// Looks at what the last input did to the text and the cursor, which keeps the menu to what
    /// is typed and asks for completions as words are. It is done after every input.
    pub(super) fn follow_completion(&mut self) {
        let Some(path) = self.workspace.shown_path().cloned() else {
            self.stop_completing();
            return;
        };
        if self.mode() != Mode::Insert || self.overlays.is_open() {
            self.stop_completing();
            return;
        }
        let buffer = self.scratch.buffer();
        let (version, len) = (buffer.version(), buffer.rope().byte_len());
        let before = self.completion.seen.replace((path.clone(), version, len));
        if let Some(menu) = self
            .completion
            .menu
            .as_mut()
            .filter(|menu| menu.path != path)
        {
            let _ = menu;
            self.close_menu();
        }
        self.refilter_menu();
        let is_typed = before
            .as_ref()
            .is_some_and(|(was, _, was_len)| *was == path && len > *was_len);
        if is_typed {
            self.schedule_completion();
        }
    }

    /// Stops what completing was doing, since typing is not what the user is doing.
    fn stop_completing(&mut self) {
        self.completion.waiting = None;
        self.completion.due = None;
        self.completion.seen = None;
        self.close_menu();
    }

    /// Decides whether what was just typed is a reason to ask, and when.
    fn schedule_completion(&mut self) {
        if !self.config.completion.auto {
            return;
        }
        let rope = self.scratch.buffer().rope();
        let head = self.scratch.head();
        let Some(typed) = rope.byte_slice(..head).chars().next_back() else {
            return;
        };
        let incomplete = self
            .completion
            .menu
            .as_ref()
            .is_some_and(|menu| menu.is_incomplete);
        let (trigger, delay) = match typed {
            c if completion::is_name_char(c) && self.completion.menu.is_some() && !incomplete => {
                // What is on offer is kept to what is typed, which needs no new request
                return;
            }
            c if completion::is_name_char(c) => (
                if incomplete {
                    Trigger::Incomplete
                } else {
                    Trigger::Word
                },
                self.config.completion.delay.duration(),
            ),
            c if c.is_whitespace() => return,
            c => (Trigger::Typed(c), Duration::ZERO),
        };
        self.completion.due = Some((self.completion.now + delay, trigger));
        // Nothing waits for the answer to what was typed before it
        self.completion.waiting = None;
    }

    /// Says it is `now` since the editor started, which makes the request that is due.
    pub(super) fn tick_completion(&mut self, now: Duration) {
        self.completion.now = now.max(self.completion.now);
        let Some((at, trigger)) = self.completion.due else {
            return;
        };
        if at <= self.completion.now {
            self.completion.due = None;
            self.request_completion(trigger);
        }
    }

    /// Asks the frontend what the language server offers at the cursor.
    fn request_completion(&mut self, trigger: Trigger) {
        // The server is told of the text as it is now before it is asked about it
        self.sync_documents();
        let Some(place) = self.cursor_place() else {
            return;
        };
        self.completion.last_id += 1;
        self.outputs.push(Output::Completion {
            id: self.completion.last_id,
            path: place.path.clone(),
            version: place.version,
            at: place.at,
            trigger,
        });
        self.completion.waiting = Some(Waiting { place, trigger });
    }

    /// Asks at once, as a key does, and says so when nothing is offered.
    pub(super) fn complete(&mut self) {
        if self.mode() != Mode::Insert {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, "completions are for insert mode");
            return;
        }
        self.completion.due = None;
        self.request_completion(Trigger::Manual);
    }

    /// Shows the answer to request `id`, unless it is no longer wanted: a newer request was made,
    /// or the user has gone on to something else.
    pub(super) fn take_completion(&mut self, id: u64, answer: CompletionAnswer) {
        if id != self.completion.last_id {
            return;
        }
        let Some(Waiting { place, trigger }) = self.completion.waiting.take() else {
            return;
        };
        let is_wanted = self.mode() == Mode::Insert
            && !self.overlays.is_open()
            && self.workspace.shown_path() == Some(&place.path);
        if !is_wanted {
            return;
        }
        let said = match answer {
            CompletionAnswer::Items {
                items,
                is_incomplete,
            } => {
                self.open_menu(id, place.path, items, is_incomplete);
                if self.completion.menu.is_some() || trigger != Trigger::Manual {
                    return;
                }
                "nothing to complete here".into()
            }
            CompletionAnswer::Nothing if trigger == Trigger::Manual => {
                "nothing to complete here".into()
            }
            CompletionAnswer::Unavailable(why) if trigger == Trigger::Manual => why,
            // What is asked for as words are typed is not worth a message when it can't be done
            CompletionAnswer::Nothing | CompletionAnswer::Unavailable(_) => {
                self.close_menu();
                return;
            }
        };
        self.overlays
            .notifications_mut()
            .push(MessageKind::Info, &said);
    }

    fn open_menu(
        &mut self,
        id: u64,
        path: FilePath,
        items: Box<[CompletionItem]>,
        is_incomplete: bool,
    ) {
        let width = self.menu_width();
        let label_width = items
            .iter()
            .map(|item| text_width(&item.label))
            .max()
            .unwrap_or(0)
            .min(MOST_LABEL.min(width * 2 / 5));
        let detail_width = items
            .iter()
            .filter_map(|item| item.detail.as_deref())
            .map(text_width)
            .max()
            .unwrap_or(0);
        // Room for a line of an import, which is the one thing under the rows
        // Details that are filled in when an entry is picked are not known yet, so the room for
        // them is all there is
        let is_filled_in_later = items.iter().any(|item| item.resolve.is_some());
        let row_width = if is_filled_in_later {
            width
        } else {
            (2 + label_width + 2 + detail_width)
                .max(MIN_ROW.min(width))
                .min(width)
        };
        self.completion.menu = Some(Menu {
            id,
            label_width,
            row_width,
            path,
            items,
            is_incomplete,
            shown: Vec::new(),
            selected: 0,
            top: 0,
            matched: None,
        });
        self.refilter_menu();
    }

    /// Keeps what the menu offers to what is typed since its words start, and closes it when what
    /// is typed is no longer one, or nothing matches.
    fn refilter_menu(&mut self) {
        let Completion {
            menu: Some(menu),
            scratch,
            resolving,
            ..
        } = &mut self.completion
        else {
            return;
        };
        let rope = self.scratch.buffer().rope();
        let at = (self.scratch.buffer().version(), self.scratch.head());
        if menu.matched == Some(at) {
            return;
        }
        if let Some(resolving) = resolving {
            resolving.accept = false;
        }
        menu.matched = Some(at);
        let head = at.1;
        // What is typed since each place an item's edit starts at, which most items share
        scratch.typed_text.clear();
        scratch.typed_spans.clear();
        for item in &menu.items {
            let start = item.edit.range.start;
            if scratch.typed_spans.iter().any(|(was, _)| *was == start) {
                continue;
            }
            let is_name = start <= head
                && rope.is_char_boundary(start)
                && rope
                    .byte_slice(start..head)
                    .chars()
                    .all(completion::is_name_char);
            let span = is_name.then(|| {
                let from = scratch.typed_text.len();
                scratch
                    .typed_text
                    .extend(rope.byte_slice(start..head).chunks());
                from..scratch.typed_text.len()
            });
            scratch.typed_spans.push((start, span));
        }
        completion::rank(
            &menu.items,
            |item| {
                let span = scratch
                    .typed_spans
                    .iter()
                    .find(|(start, _)| *start == item.edit.range.start)?
                    .1
                    .as_ref()?;
                Some(&scratch.typed_text[span.clone()])
            },
            &mut scratch.scores,
            &mut menu.shown,
        );
        menu.selected = 0;
        menu.top = 0;
        if menu.shown.is_empty() {
            self.close_menu();
        } else {
            self.show_menu();
            self.resolve_picked();
        }
    }

    /// The columns the text of the menu has, its border and padding not counted.
    fn menu_width(&self) -> usize {
        match usize::from(self.config.completion.max_width) {
            0 => DEFAULT_COLUMNS,
            // The border and its blanks, and a cell for the cursor at the end of a row
            most => most.saturating_sub(5).max(MOST_LABEL.min(8)),
        }
    }

    /// Makes what is shown of the menu what its state says: a row to each entry in view, which is
    /// its kind, its name and what the server says it is, and under them what taking the entry
    /// picked would also change, such as an import.
    fn show_menu(&mut self) {
        let rows = self.menu_rows();
        let width = self.menu_width();
        let rope = self.scratch.buffer().rope();
        let head = self.scratch.head();
        let Completion {
            menu: Some(menu),
            scratch,
            ..
        } = &mut self.completion
        else {
            return;
        };
        if menu.selected < menu.top {
            menu.top = menu.selected;
        } else if menu.selected >= menu.top + rows {
            menu.top = menu.selected + 1 - rows;
        }
        let (label_width, row_width) = (menu.label_width, menu.row_width);
        scratch.text.clear();
        scratch.paints.clear();
        for (row, &at) in menu.shown.iter().skip(menu.top).take(rows).enumerate() {
            let item = &menu.items[at];
            if row > 0 {
                scratch.text.push('\n');
            }
            let glyph = scratch.text.len();
            scratch.text.push(item.kind.glyph());
            scratch.paints.push(Paint {
                range: glyph..scratch.text.len(),
                tag: item.kind.tag(),
            });
            scratch.text.push(' ');
            let used = push_fitted(&item.label, label_width, &mut scratch.text);
            let mut row_cols = 2 + used;
            let room = width.saturating_sub(2 + label_width + 2);
            if let (Some(detail), true) = (&item.detail, room > 3) {
                let gap = label_width - used + 2;
                scratch.text.extend(iter::repeat_n(' ', gap));
                let from = scratch.text.len();
                let detail_cols = push_fitted(detail, room, &mut scratch.text);
                // A detail of nothing has nothing to paint
                let is_painted = scratch.text.len() > from;
                scratch.paints.extend(is_painted.then_some(Paint {
                    range: from..scratch.text.len(),
                    tag: Tag::Comment,
                }));
                row_cols += gap + detail_cols;
            }
            // Every row is as wide as the widest, so the box is as wide for every entry
            let pad = row_width.saturating_sub(row_cols);
            scratch.text.extend(iter::repeat_n(' ', pad));
        }
        if menu.shown.len() > rows {
            let from = scratch.text.len();
            let _ = write!(
                scratch.text,
                "\n{} of {}",
                menu.selected + 1,
                menu.shown.len()
            );
            scratch.paints.push(Paint {
                range: from + 1..scratch.text.len(),
                tag: Tag::Comment,
            });
        }
        let marked = menu.selected - menu.top;
        let item = &menu.items[menu.shown[menu.selected]];
        if !item.extra.is_empty() && actions::check_edits(&item.extra, rope).is_none() {
            let preview = actions::preview(&item.extra, rope);
            push_preview_diff(&preview, row_width, &mut scratch.text, &mut scratch.paints);
        }
        let suggestion = suggestion_for(item, rope, head);
        self.overlays
            .show_menu(&scratch.text, &scratch.paints, marked, suggestion);
    }

    fn close_menu(&mut self) {
        if let Some(resolving) = &mut self.completion.resolving {
            resolving.accept = false;
        }
        if self.completion.menu.take().is_some() {
            self.overlays.hide_menu();
        }
    }

    pub(super) fn has_menu(&self) -> bool {
        self.completion.menu.is_some()
    }

    /// Moves the pick of the menu by `by` entries, round the ends, or asks for the menu when
    /// there is none.
    pub(super) fn move_in_menu(&mut self, by: isize) {
        if let Some(resolving) = &mut self.completion.resolving {
            resolving.accept = false;
        }
        let Some(menu) = self.completion.menu.as_mut() else {
            if by > 0 {
                self.complete();
            }
            return;
        };
        let len = menu.shown.len().cast_signed();
        menu.selected = (menu.selected.cast_signed() + by)
            .rem_euclid(len)
            .cast_unsigned();
        self.show_menu();
        self.resolve_picked();
        self.completion.check_invariants();
    }

    /// Puts the entry picked in the text, in place of what is typed of it.
    pub(super) fn accept_completion(&mut self) {
        let Some(menu) = &self.completion.menu else {
            return;
        };
        let menu_id = menu.id;
        let at = menu.shown[menu.selected];
        let is_resolving = self
            .completion
            .resolving
            .as_ref()
            .is_some_and(|resolving| resolving.item == at && resolving.menu == menu_id);
        if menu.items[at].resolve.is_some() || is_resolving {
            // What it imports isn't known yet, and is wanted in the same step
            if !is_resolving {
                self.completion.resolving = None;
                self.resolve_picked();
            }
            if let Some(resolving) = self
                .completion
                .resolving
                .as_mut()
                .filter(|resolving| resolving.item == at && resolving.menu == menu_id)
            {
                resolving.accept = true;
            }
            return;
        }
        let item = &menu.items[at];
        let head = self.scratch.head();
        let main = TextEdit {
            range: item.edit.range.start.min(head)..head,
            text: item.edit.text.clone(),
        };
        let edits: Vec<TextEdit> = iter::once(main).chain(item.extra.iter().cloned()).collect();
        self.close_menu();
        if let Some(why) = actions::check_edits(&edits, self.scratch.buffer().rope()) {
            self.overlays.notifications_mut().push(
                MessageKind::Error,
                &format!("the server's edits can't be made: {why}"),
            );
            return;
        }
        self.scratch.apply_edits(&edits);
        // What this typed is the entry, which is not a reason to ask for more
        let buffer = self.scratch.buffer();
        let (version, len) = (buffer.version(), buffer.rope().byte_len());
        if let Some(path) = self.workspace.shown_path() {
            self.completion.seen = Some((path.clone(), version, len));
        }
        self.completion.due = None;
        self.completion.waiting = None;
    }

    /// Asks the server to fill in the entry picked, when it left something out and no other
    /// entry is being asked for. What it says is shown, and the entry that is picked then is
    /// looked at.
    fn resolve_picked(&mut self) {
        if self.completion.resolving.is_some() {
            return;
        }
        let Some(menu) = self.completion.menu.as_mut() else {
            return;
        };
        let at = menu.shown[menu.selected];
        let Some(raw) = menu.items[at].resolve.take() else {
            return;
        };
        self.completion.last_resolve_id += 1;
        let id = self.completion.last_resolve_id;
        self.outputs.push(Output::ResolveCompletion {
            id,
            path: menu.path.clone(),
            version: self.scratch.buffer().version(),
            raw,
        });
        self.completion.resolving = Some(Resolving {
            id,
            item: at,
            menu: menu.id,
            accept: false,
        });
    }

    /// Takes what the server said of the item asked for as `id`, if the menu it was for is still
    /// the one shown.
    pub(super) fn take_resolved(&mut self, id: u64, resolved: Option<Resolved>) {
        let Some(resolving) = self
            .completion
            .resolving
            .take_if(|resolving| resolving.id == id)
        else {
            return;
        };
        let rope = self.scratch.buffer().rope();
        let Some(menu) = self
            .completion
            .menu
            .as_mut()
            .filter(|menu| menu.id == resolving.menu)
        else {
            return;
        };
        if let Some(resolved) = resolved {
            fill_in(&mut menu.items[resolving.item], resolved, rope);
        }
        if resolving.accept && menu.shown[menu.selected] == resolving.item {
            self.accept_completion();
            return;
        }
        self.show_menu();
        self.resolve_picked();
    }

    /// Closes the menu, and stops what is asked for.
    pub(super) fn close_completion(&mut self) {
        self.completion.due = None;
        self.completion.waiting = None;
        self.close_menu();
    }
}

/// Appends a divider and the fitted diff lines of `preview` to `text` and `paints`.
fn push_preview_diff(preview: &str, row_width: usize, text: &mut String, paints: &mut Vec<Paint>) {
    let from = text.len();
    text.push('\n');
    text.extend(iter::repeat_n('─', row_width));
    // A menu with no width has a divider of nothing, which has nothing to paint
    let is_painted = text.len() > from + 1;
    paints.extend(is_painted.then_some(Paint {
        range: from + 1..text.len(),
        tag: Tag::Comment,
    }));
    let base = text.len() + 1;
    text.push('\n');
    for (index, line) in preview.split('\n').enumerate() {
        if index > 0 {
            text.push('\n');
        }
        push_fitted(line, row_width, text);
    }
    overlay::extend_diff_paints(&text[base..], base, paints);
}

/// What taking `item` would put after what is typed, when that is only more of the word and the
/// cursor is at the end of its line, so nothing is under it.
fn suggestion_for<'a>(item: &'a CompletionItem, rope: &Rope, head: usize) -> Option<&'a str> {
    let is_at_end = rope
        .byte_slice(head..)
        .chars()
        .next()
        .is_none_or(|c| c == '\n' || c == '\r');
    let rest = strip_rope_prefix(&item.edit.text, rope, item.edit.range.start.min(head)..head)?;
    (is_at_end && !rest.is_empty()).then_some(rest)
}

#[cfg(test)]
mod tests {
    use std::{path::Path, time::Duration};

    use wend_term::frame::Area;

    use super::*;
    use crate::{
        completion::ItemKind,
        config::Config,
        input::{
            Input,
            key::{Key, KeyCode},
        },
        probe,
    };

    fn editor() -> Editor {
        let mut editor = Editor::new(Area::new(80, 24), &probe::still(Config::default())).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"v.\n"[..]),
            line: None,
        });
        // To the end of the text, in insert mode
        press(&mut editor, "A");
        drop(editor.drain_outputs());
        editor
    }

    fn press(editor: &mut Editor, keys: &str) {
        for c in keys.chars() {
            editor.apply(Input::Key(Key::new(KeyCode::Char(c))));
        }
    }

    fn control(editor: &mut Editor, c: char) {
        let mut key = Key::new(KeyCode::Char(c));
        key.modifiers.control = true;
        editor.apply(Input::Key(key));
    }

    fn item(label: &str, start: usize) -> CompletionItem {
        CompletionItem {
            label: label.into(),
            kind: ItemKind::default(),
            detail: None,
            filter: label.into(),
            sort: label.into(),
            edit: TextEdit {
                range: start..start,
                text: label.into(),
            },
            extra: Box::default(),
            resolve: None,
        }
    }

    /// Waits out the delay and gives the id and trigger of what is then asked.
    fn wait_and_take_request(editor: &mut Editor) -> Option<(u64, Trigger)> {
        let later = editor.completion.now + Duration::from_secs(1);
        editor.apply(Input::Tick(later));
        editor.drain_outputs().find_map(|output| match output {
            Output::Completion { id, trigger, .. } => Some((id, trigger)),
            _ => None,
        })
    }

    fn offer(editor: &mut Editor, id: u64, items: Vec<CompletionItem>, is_incomplete: bool) {
        let answer = CompletionAnswer::Items {
            items: items.into(),
            is_incomplete,
        };
        editor.apply(Input::Completion { id, answer });
    }

    fn text(editor: &Editor) -> String {
        editor.scratch.buffer().rope().to_string()
    }

    #[test]
    fn typing_a_word_asks_once_the_delay_is_up_and_not_for_every_key() {
        let mut editor = editor();

        press(&mut editor, "pu");
        let asked = wait_and_take_request(&mut editor);

        assert_eq!(asked.map(|(_, trigger)| trigger), Some(Trigger::Word));
        assert!(wait_and_take_request(&mut editor).is_none(), "once");
    }

    #[test]
    fn what_is_typed_picks_from_the_offer_and_accepting_puts_it_in_the_text() {
        let mut editor = editor();
        press(&mut editor, "pu");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();

        offer(
            &mut editor,
            id,
            vec![item("pull", 2), item("push", 2), item("zip", 2)],
            false,
        );
        press(&mut editor, "s");
        control(&mut editor, 'y');

        assert_eq!(text(&editor), "v.push\n", "only push matches `pus`");
    }

    #[test]
    fn the_next_entry_is_picked_with_a_key_and_what_matches_nothing_closes_the_menu() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(
            &mut editor,
            id,
            vec![item("pull", 2), item("push", 2)],
            false,
        );

        control(&mut editor, 'n');
        control(&mut editor, 'y');
        assert_eq!(text(&editor), "v.push\n", "the second one");

        press(&mut editor, "x");
        control(&mut editor, 'y');
        assert_eq!(text(&editor), "v.pushx\n", "nothing is on offer to accept");
    }

    #[test]
    fn an_answer_to_an_older_request_or_after_leaving_insert_mode_is_dropped() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        press(&mut editor, "u");
        let (newer, _) = wait_and_take_request(&mut editor).unwrap();

        offer(&mut editor, id, vec![item("pull", 2)], false);
        control(&mut editor, 'y');
        assert_eq!(text(&editor), "v.pu\n", "the old answer is not in the menu");

        editor.apply(Input::Key(Key::new(KeyCode::Esc)));
        offer(&mut editor, newer, vec![item("pull", 2)], false);
        assert!(editor.completion.menu.is_none(), "not in insert mode");
    }

    #[test]
    fn a_key_asks_at_once_and_says_so_when_nothing_is_offered() {
        let mut editor = editor();

        control(&mut editor, ' ');
        let (id, trigger) = editor
            .drain_outputs()
            .find_map(|output| match output {
                Output::Completion { id, trigger, .. } => Some((id, trigger)),
                _ => None,
            })
            .expect("the key asks");
        editor.apply(Input::Completion {
            id,
            answer: CompletionAnswer::Nothing,
        });

        assert_eq!(trigger, Trigger::Manual);
        assert!(editor.completion.menu.is_none());
    }

    #[test]
    fn an_incomplete_offer_is_asked_again_as_typing_goes_on() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(
            &mut editor,
            id,
            vec![item("pull", 2), item("push", 2)],
            true,
        );

        press(&mut editor, "u");

        let asked = wait_and_take_request(&mut editor);
        assert_eq!(asked.map(|(_, trigger)| trigger), Some(Trigger::Incomplete));
    }

    fn key(editor: &mut Editor, code: KeyCode, shift: bool) {
        let mut key = Key::new(code);
        key.modifiers.shift = shift;
        editor.apply(Input::Key(key));
    }

    #[test]
    fn tab_goes_round_the_entries_and_shift_tab_back_and_enter_takes_the_one_picked() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(
            &mut editor,
            id,
            vec![item("pa", 2), item("pb", 2), item("pc", 2)],
            false,
        );

        key(&mut editor, KeyCode::Tab, false);
        key(&mut editor, KeyCode::Tab, false);
        key(&mut editor, KeyCode::Tab, true);
        key(&mut editor, KeyCode::Enter, false);

        assert_eq!(text(&editor), "v.pb\n", "forward twice and back once");
    }

    #[test]
    fn tab_and_enter_are_a_tab_and_a_line_break_when_nothing_is_offered() {
        let mut editor = editor();

        key(&mut editor, KeyCode::Tab, false);
        key(&mut editor, KeyCode::Enter, false);

        assert_eq!(text(&editor), "v.\t\n\n", "a tab, then a break");
    }

    #[test]
    fn the_entry_picked_is_drawn_after_the_cursor_with_what_it_imports_below_it() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        let mut with_import = item("push", 2);
        with_import.extra = Box::new([TextEdit {
            range: 0..0,
            text: "use a::push;\n".into(),
        }]);
        offer(&mut editor, id, vec![with_import], false);

        let frame = editor.frame();
        let drawn: String = (0..frame.area().rows)
            .flat_map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .chain(Some("\n"))
                    .collect::<Vec<_>>()
            })
            .collect();

        assert!(
            drawn.contains("v.push"),
            "the rest of the word is in the text: {drawn}"
        );
        assert!(
            drawn.contains("+use a::push;"),
            "the import is shown: {drawn}"
        );
    }

    fn unresolved(label: &str) -> CompletionItem {
        let mut item = item(label, 2);
        item.resolve = Some("{}".into());
        item
    }

    fn take_resolve_request(editor: &mut Editor) -> Option<u64> {
        editor.drain_outputs().find_map(|output| match output {
            Output::ResolveCompletion { id, .. } => Some(id),
            _ => None,
        })
    }

    #[test]
    fn the_entry_picked_is_asked_to_say_what_it_imports_and_enter_waits_for_it() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(&mut editor, id, vec![unresolved("push")], false);
        let asked = take_resolve_request(&mut editor).expect("the first entry is asked for");

        key(&mut editor, KeyCode::Enter, false);
        assert_eq!(text(&editor), "v.p\n", "it waits for what the server says");
        let resolved = Resolved {
            detail: Some("fn()".into()),
            extra: Box::new([TextEdit {
                range: 0..0,
                text: "use a::push;\n".into(),
            }]),
        };
        editor.apply(Input::CompletionResolved {
            id: asked,
            resolved: Some(resolved),
        });

        assert_eq!(text(&editor), "use a::push;\nv.push\n", "with its import");
    }

    #[test]
    fn an_entry_the_server_cannot_fill_in_is_taken_without_what_it_leaves_out() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(&mut editor, id, vec![unresolved("push")], false);
        let asked = take_resolve_request(&mut editor).unwrap();
        key(&mut editor, KeyCode::Enter, false);

        editor.apply(Input::CompletionResolved {
            id: asked,
            resolved: None,
        });

        assert_eq!(text(&editor), "v.push\n");
    }

    #[test]
    fn moving_away_before_resolve_cancels_the_pending_accept() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        offer(
            &mut editor,
            id,
            vec![unresolved("pull"), item("push", 2)],
            false,
        );
        let asked = take_resolve_request(&mut editor).unwrap();

        key(&mut editor, KeyCode::Enter, false);
        key(&mut editor, KeyCode::Tab, false);
        editor.apply(Input::CompletionResolved {
            id: asked,
            resolved: None,
        });

        assert_eq!(
            text(&editor),
            "v.p\n",
            "moving to another entry cancels the accept"
        );
    }

    #[test]
    fn an_edit_that_is_not_in_the_text_is_refused_and_leaves_the_text() {
        let mut editor = editor();
        press(&mut editor, "p");
        let (id, _) = wait_and_take_request(&mut editor).unwrap();
        let mut bad = item("push", 2);
        bad.extra = Box::new([TextEdit {
            range: 40..50,
            text: "x".into(),
        }]);
        offer(&mut editor, id, vec![bad], false);

        control(&mut editor, 'y');

        assert_eq!(text(&editor), "v.p\n");
    }

    #[test]
    fn a_preview_under_a_menu_with_no_width_paints_no_empty_divider() {
        let mut text = String::from("row");
        let mut paints = Vec::new();

        push_preview_diff("-old\n+new", 0, &mut text, &mut paints);

        let empty: Vec<_> = paints
            .iter()
            .filter(|paint| paint.range.is_empty())
            .collect();
        assert_eq!(
            empty,
            Vec::<&Paint>::new(),
            "a paint has bytes or is left out"
        );
    }
}
