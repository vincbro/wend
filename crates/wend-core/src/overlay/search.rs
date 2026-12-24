use std::{path::Path, time::Duration};

use wend_syntax::Highlighter;
use wend_term::{
    canvas::{Canvas, Element},
    frame::{Area, Rect},
    theme::Tag,
};
use wend_text::{Mode, buffer::Buffer};
use wend_ui::{Focus, Handled, Id, Loading};
use wend_widgets::{divider, outline, text};

use super::{Overlay, Result};
use crate::{
    config::{Config, Target},
    highlighted::Highlighted,
    input::{
        action::{Action, EditorAction, OverlayAction, OverlayKind, SearchAction, SearchKind},
        key::{Key, KeyCode},
    },
    output::Output,
    text_box::{
        TextBox,
        search_box::{Event, SearchBox},
    },
};

#[cfg(test)]
mod fuzz;
mod preview;
use preview::{Named, Preview};
mod window;
use window::{Parts, Window};

/// What stands before the query.
const PROMPT: &str = "> ";

/// Where the latest search stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    /// Waiting for the frontend's results for `latest`.
    Waiting,
    /// The user picked before the results arrived; pick as soon as they do.
    Picking,
    /// `results` holds the answer to `latest`.
    Ready,
}

/// The query and the results, which share the keys: the query has them while it is in insert
/// mode, and the results otherwise.
const SEARCH: Id = Id::new(0);
/// The preview of the file the results' cursor is on.
const PREVIEW: Id = Id::new(1);

/// An input box to type a query in, with a read-only box of what the frontend found for it under
/// it, over the middle of the editor.
///
/// The core finds nothing itself. Each time the query changes it asks the frontend with
/// `Output::Search` and shows what `results` is given, as long as it answers the newest query.
/// Picking closes the search and opens the file on the line the results' cursor is on.
///
/// Between the query and the results the focus has no state of its own: the query has it while it
/// is in insert mode and the results have it otherwise. So `i` in the results and `Esc` in the
/// query are what move between them. `switch_focus` moves to the preview and back.
///
/// Every box answers to `[keys.search.<mode>]`.
///
/// After every public call the results are read-only and not in insert mode, since the focus goes
/// to the query when they are, and the query is not in insert mode while the preview has the keys.
/// The results are covered only while the answer to the newest search is not here.
/// `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct SearchOverlay {
    /// What the search looks for.
    kind: SearchKind,
    query: SearchBox,
    results: TextBox,
    /// The results there were before a search found nothing, which are drawn while the search
    /// closes over where they were.
    leaving: TextBox,
    preview: Preview,
    /// Which of `SEARCH` and `PREVIEW` has the keys.
    focus: Focus,
    /// Whether the query had the keys before the preview took them, which then get them back.
    was_typing: bool,
    window: Window,
    /// The number of the newest search, which the answer to it carries.
    latest: u64,
    /// Whether `results` holds the answer to `latest` or a pick is waiting on it.
    answer: Answer,
    /// The search to ask the frontend for, until the editor takes it.
    ask: Option<Output>,
    /// The wait for the answer to `latest`, which covers the results while it lasts, so a key
    /// is answered at once and what it finds pops in when it is found.
    loading: Loading,
    /// The time since the editor started, as last told.
    now: Duration,
}

impl SearchOverlay {
    /// Builds a search that is closed, with an empty query. `open` is what asks for results.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let target = Target::Overlay(OverlayKind::Search);
        // Nothing cancels it: it is closed around, by the escape neither box has a use for
        let query = SearchBox::new(config, target, PROMPT, pick_action(), None)?;
        let mut results = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, target)?;
        results.text_mut().set_read_only(true);
        results.set_searchable(true);
        results.text_mut().set_growable();
        let mut leaving = results.clone();
        leaving.set_frozen(true);
        Ok(Self {
            kind: SearchKind::Files,
            query,
            results,
            leaving,
            preview: Preview::new(config)?,
            focus: {
                let mut focus = Focus::new();
                focus.set_order(&[SEARCH, PREVIEW]);
                focus.focus(SEARCH);
                focus
            },
            was_typing: false,
            window: Window::new(config.animation),
            latest: 0,
            answer: Answer::Waiting,
            ask: None,
            loading: text::loading(config.animation.loading_delay.duration()),
            now: Duration::ZERO,
        })
    }

    /// Opens for `kind` and asks the frontend for what the query says, which is asked for even
    /// when it is empty, so the frontend can list what it likes before anything is typed. What
    /// was typed stays when it is the same kind of search, since the files may have changed
    /// meanwhile. A search of another kind starts empty, since the query meant something else.
    pub(crate) fn open(&mut self, kind: SearchKind) {
        // One that was never opened has nothing to forget
        if kind != self.kind && self.latest > 0 {
            self.reset();
        }
        self.kind = kind;
        self.leave_preview();
        self.window.open();
        self.preview.refresh();
        self.results.text_mut().set_mode(Mode::Normal);
        self.query.set_mode(Mode::Insert);
        self.ask();
        self.check_invariants();
    }

    /// Forgets the query and the results, once a search has been picked from or is of another
    /// kind. An answer still on its way is dropped, as it is for a search nobody waits for.
    fn reset(&mut self) {
        self.leave_preview();
        self.query.clear();
        drop(self.results.open_buffer(Buffer::new()));
        drop(self.leaving.open_buffer(Buffer::new()));
        self.preview.follow(None);
        self.latest += 1;
        self.answer = Answer::Waiting;
        self.loading.stop();
    }

    /// Gives the keys to the preview, if there is one on the screen.
    fn enter_preview(&mut self) {
        if !self.preview.is_shown() || !self.window.is_beside() {
            return;
        }
        self.was_typing = self.query.has_focus();
        self.focus.focus(PREVIEW);
        self.query.set_mode(Mode::Normal);
        self.preview.set_focused(true);
    }

    /// Gives the keys back to who had them before the preview, if it has them.
    fn leave_preview(&mut self) {
        if !self.focus.is_focused(PREVIEW) {
            return;
        }
        self.focus.focus(SEARCH);
        self.preview.set_focused(false);
        if self.was_typing {
            self.query.set_mode(Mode::Insert);
        }
    }

    /// Feeds `key` to the preview, which has the keys.
    fn preview_key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Handled {
        let handled = self.preview.key_press(key, requests);
        let is_picked = take(requests, &pick_action());
        let is_switched = take(requests, &switch_action());
        if self.preview.mode() == Mode::Insert {
            // It is never typed in, so `i` means the query, as it does in the results
            self.leave_preview();
            self.query.set_mode(Mode::Insert);
            return Handled::Consumed;
        }
        if is_picked && let Some(Named { path, line }) = self.preview.cursor() {
            requests.extend(line.map(|line| Action::Editor(EditorAction::OpenAt { path, line })));
            self.reset();
            return Handled::Close;
        }
        let is_escaped = handled == Handled::Ignored && key == Key::new(KeyCode::Esc);
        if is_switched || is_escaped {
            self.leave_preview();
            return Handled::Consumed;
        }
        handled
    }

    /// Has the preview follow the result under the cursor. Results that aren't the answer to the
    /// newest query are about to be replaced, so they change nothing.
    fn follow_result(&mut self) {
        if self.answer != Answer::Ready {
            return;
        }
        let line = self.results.text().head_line_text();
        let line = line.trim();
        self.preview
            .follow((!line.is_empty()).then(|| named(self.kind, line)));
    }

    /// The file to ask the frontend to read for the preview, and the number to ask with, once.
    pub(crate) fn take_preview_request(&mut self) -> Option<(u64, Box<Path>)> {
        self.preview.take_request()
    }

    /// Shows `buffer` as the answer to preview request `id`, unless a newer one has been made.
    /// Returns whether it does.
    pub(crate) fn show_preview(
        &mut self,
        id: u64,
        buffer: Buffer,
        highlighter: Highlighter,
    ) -> bool {
        self.preview.show(id, buffer, highlighter)
    }

    /// The text box of the preview and the file it is of, none while it shows nothing.
    pub(crate) fn preview_text_mut(&mut self) -> Option<(Highlighted<'_>, &Path)> {
        self.preview.text_mut()
    }

    /// Asks the frontend to search for what the query says now.
    fn ask(&mut self) {
        self.latest += 1;
        self.answer = Answer::Waiting;
        self.loading.start(self.now);
        self.ask = Some(Output::Search {
            id: self.latest,
            kind: self.kind,
            query: self.query.query().into(),
        });
    }

    /// Takes in the lines the frontend found for search `id`, which are dropped when a newer
    /// search has been asked since. Picks from them when the user already did.
    pub(crate) fn found(&mut self, id: u64, text: &str, requests: &mut Vec<Action>) -> Handled {
        requests.clear();
        if id != self.latest {
            return Handled::Ignored;
        }
        self.loading.stop();
        // What was shown before is only ever the owner's to replace
        // The line break that ends the last result is no row of its own
        let before = self
            .results
            .open_buffer(Buffer::from(text.trim_end_matches('\n')));
        let has_none = self.results.text().buffer().rope().byte_len() == 0;
        if !has_none {
            drop(self.leaving.open_buffer(Buffer::new()));
        } else if before.rope().byte_len() > 0 {
            drop(self.leaving.open_buffer(before));
        }
        let was_picking = self.answer == Answer::Picking;
        self.answer = Answer::Ready;
        let handled = if was_picking {
            self.pick(requests)
        } else {
            Handled::Consumed
        };
        if handled != Handled::Close {
            self.follow_result();
        }
        self.check_invariants();
        handled
    }

    /// Says it is `now` since the editor started.
    pub(crate) fn tick(&mut self, now: Duration) {
        self.now = now.max(self.now);
        self.window.tick(now);
        self.preview.tick(now);
        self.loading.step(self.now);
    }

    /// When it next looks different with no input, none while nothing moves.
    pub(crate) fn next_wake(&self) -> Option<Duration> {
        [
            self.window.next_wake(),
            self.preview.next_wake(),
            self.loading.next_wake(self.now),
        ]
        .into_iter()
        .flatten()
        .min()
    }

    /// The search `id` failed, so nothing it was asked for is waited for.
    pub(crate) fn failed(&mut self, id: u64) {
        if id == self.latest {
            self.loading.stop();
            if self.answer == Answer::Picking {
                self.answer = Answer::Waiting;
            }
        }
        self.check_invariants();
    }

    /// Opens the file on the line the results' cursor is on and closes the search, or waits for
    /// the results when they are not the answer to the newest query.
    fn pick(&mut self, requests: &mut Vec<Action>) -> Handled {
        if self.answer != Answer::Ready {
            self.answer = Answer::Picking;
            return Handled::Consumed;
        }
        let line = self.results.text().head_line_text();
        let line = line.trim();
        if line.is_empty() {
            return Handled::Consumed;
        }
        let Named { path, line } = named(self.kind, line);
        requests.push(Action::Editor(match line {
            Some(line) => EditorAction::OpenAt { path, line },
            None => EditorAction::Open(path),
        }));
        self.reset();
        Handled::Close
    }
}

/// The file the line `line` of a search of `kind` names. A line of a text search is
/// `path:line:text`, and one that isn't in that form is taken as a path.
fn named(kind: SearchKind, line: &str) -> Named {
    let at = match kind {
        SearchKind::Files => None,
        SearchKind::Text => line.split_once(':').and_then(|(path, rest)| {
            let (number, _) = rest.split_once(':')?;
            Some((path, number.parse().ok()?))
        }),
    };
    let (path, line) = at.map_or((line, None), |(path, number)| (path, Some(number)));
    Named {
        path: Path::new(path).into(),
        line,
    }
}

fn switch_action() -> Action {
    Action::Overlay(OverlayAction::Search(SearchAction::SwitchFocus))
}

/// Takes every `action` out of `requests`, and returns whether there was one.
fn take(requests: &mut Vec<Action>, action: &Action) -> bool {
    let before = requests.len();
    requests.retain(|request| request != action);
    requests.len() < before
}

fn pick_action() -> Action {
    Action::Overlay(OverlayAction::Search(SearchAction::Pick))
}

impl Overlay for SearchOverlay {
    fn title(&self) -> &'static str {
        match self.kind {
            SearchKind::Files => "Search Files",
            SearchKind::Text => "Search Text",
        }
    }
    /// Feeds `key` to the box that has the focus and runs what it asked for: picking is dealt
    /// with here, and the editor's requests are left in `requests`, which this clears first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if self.focus.is_focused(PREVIEW) {
            let handled = self.preview_key_press(key, requests);
            self.check_invariants();
            return Ok(handled);
        }
        let (event, mut handled) = if self.query.has_focus() {
            let pressed = self.query.key_press(key, requests);
            (pressed.event, pressed.handled)
        } else {
            let handled = self.results.key_press(key, requests);
            // The results answer to the same keys as the query, so they can pick too
            let picked = take(requests, &pick_action()).then_some(Event::Confirmed);
            (picked, handled)
        };
        let is_switched = take(requests, &switch_action());
        // `i` in the results moves the focus to the query, and the results are never typed in
        if self.results.text().mode() == Mode::Insert {
            self.results.text_mut().set_mode(Mode::Normal);
            self.query.set_mode(Mode::Insert);
        }
        match event {
            Some(Event::Changed) => self.ask(),
            Some(Event::Confirmed) => handled = self.pick(requests),
            // It has no action that cancels it
            Some(Event::Cancelled) | None => {}
        }
        if handled != Handled::Close {
            self.follow_result();
        }
        if is_switched {
            self.enter_preview();
            handled = Handled::Consumed;
        }
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.leave_preview();
        self.results.close_find();
        None
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.window.set_animation(config.animation);
        self.loading
            .set_delay(config.animation.loading_delay.duration());
        self.query.set_config(config)?;
        self.leaving.set_config(config)?;
        self.preview.set_config(config)?;
        Ok(self.results.set_config(config)?)
    }

    /// The search to ask the frontend for, if there is one.
    fn take_output(&mut self) -> Option<Output> {
        self.ask.take()
    }

    /// Checks the rules of both boxes. Debug builds only.
    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.query.check_invariants();
        self.leaving.check_invariants();
        self.preview.check_invariants();
        self.loading.check_invariants();
        assert!(
            !self.loading.is_waiting() || self.answer != Answer::Ready,
            "an answer that is here is not waited for"
        );
        let results = &self.results;
        results.check_invariants();
        assert!(
            results.text().is_read_only(),
            "the results are the frontend's, and are never typed in"
        );
        assert!(
            results.text().mode() != Mode::Insert,
            "key_press hands the focus to the query when the results go to insert mode"
        );
        assert!(
            self.focus.is_focused(SEARCH) || !self.query.has_focus(),
            "entering the preview takes the keys from the query, and leaving gives them back"
        );
    }
}

impl Element for SearchOverlay {
    fn is_dirty(&self) -> bool {
        self.query.is_dirty()
            || self.results.is_dirty()
            || self.preview.is_dirty()
            || self.window.is_dirty()
            || self.loading.is_dirty()
    }

    /// The search and the preview beside it. Whichever box has the focus is drawn last, since
    /// the cursor is where the last box put it.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let waiting = self.loading.frame().is_some();
        let parts = self
            .window
            .place(rect, &mut self.query, &mut self.results, waiting);
        if !self.window.is_beside() {
            self.leave_preview();
        }
        if parts.preview.is_none() {
            self.preview.mark_drawn();
        }
        if self.focus.is_focused(PREVIEW) {
            self.render_search(&parts, canvas);
            self.render_preview(&parts, canvas);
        } else {
            self.render_preview(&parts, canvas);
            self.render_search(&parts, canvas);
        }
    }
}

impl SearchOverlay {
    fn render_preview(&mut self, parts: &Parts, canvas: &mut Canvas<'_>) {
        let Some(beside) = parts.preview else {
            return;
        };
        outline::draw_outline(beside, Tag::Border, canvas);
        super::draw_window_chrome(beside, "Preview", None, canvas);
        // The box is there with no file in it, so the search doesn't move when one comes
        self.preview.render(beside.inset(1), canvas);
    }

    /// The window on a blank background, with the input box at the top, a line under it and the
    /// results in what is left.
    fn render_search(&mut self, parts: &Parts, canvas: &mut Canvas<'_>) {
        outline::draw_outline(parts.window, Tag::Border, canvas);
        super::draw_window_chrome(parts.window, self.title(), None, canvas);
        if let Some(line) = parts.divider {
            divider::draw(line, canvas);
        }
        let nowhere = Rect::new(parts.window.col, parts.window.row, Area::new(0, 0));
        let shown = parts.shown.unwrap_or(nowhere);
        self.loading.clear_dirty();
        if let Some(frame) = self.loading.frame() {
            // The results are covered until the answer comes, and are up to date as they are
            self.results.text_mut().mark_drawn();
            self.leaving.text_mut().mark_drawn();
            canvas.child(&mut self.query, parts.query);
            text::cover(&mut canvas.clipped(shown), shown, usize::from(frame));
        } else if self.results.text().buffer().rope().byte_len() == 0 {
            // Not drawn, which is how it is up to date
            self.results.text_mut().mark_drawn();
            if let Some(shown) = parts.shown {
                canvas.clipped(shown).child(&mut self.leaving, shown);
            }
            canvas.child(&mut self.query, parts.query);
        } else if self.query.has_focus() {
            canvas
                .clipped(shown)
                .child(&mut self.results, parts.results);
            canvas.child(&mut self.query, parts.query);
        } else {
            canvas.child(&mut self.query, parts.query);
            canvas
                .clipped(shown)
                .child(&mut self.results, parts.results);
        }
    }
}
