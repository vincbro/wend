use std::path::Path;

use wend_ui::Handled;

use super::{Overlay, Result};
use crate::{
    buffer::Buffer,
    config::{Config, Target},
    frame::{Area, Rect},
    input::{
        Mode,
        action::{Action, EditorAction, OverlayAction, OverlayKind, SearchAction, SearchKind},
        key::Key,
    },
    layout::{Canvas, Element, Fit, Layout, Pane, Size, divider},
    output::Output,
    text_box::{
        TextBox,
        input_box::InputBox,
        search_box::{Event, SearchBox},
    },
};

#[cfg(test)]
mod fuzz;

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

/// An input box to type a query in, with a read-only box of what the frontend found for it under
/// it, over the middle of the editor.
///
/// The core finds nothing itself. Each time the query changes it asks the frontend with
/// `Output::Search` and shows what `results` is given, as long as it answers the newest query.
/// Picking closes the search and opens the file on the line the results' cursor is on.
///
/// Focus has no state of its own: the query has it while it is in insert mode and the results
/// have it otherwise. So `i` in the results and `Esc` in the query are what move between them.
///
/// Both boxes answer to `[keys.search.<mode>]`.
///
/// After every public call the results are read-only and not in insert mode, since the focus goes
/// to the query when they are. `check_invariants` checks them.
#[derive(Debug)]
pub(crate) struct SearchOverlay {
    /// What the search looks for.
    kind: SearchKind,
    query: SearchBox,
    results: TextBox,
    /// The number of the newest search, which the answer to it carries.
    latest: u64,
    /// Whether `results` holds the answer to `latest` or a pick is waiting on it.
    answer: Answer,
    /// The search to ask the frontend for, until the editor takes it.
    ask: Option<Output>,
}

impl SearchOverlay {
    /// Builds a search that is closed, with an empty query. `open` is what asks for results.
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let target = Target::Overlay(OverlayKind::Search);
        // Nothing cancels it: it is closed around, by the escape neither box has a use for
        let query = SearchBox::new(config, target, PROMPT, pick_action(), None)?;
        let mut results = TextBox::new(Rect::new(0, 0, Area::new(0, 0)), config, target)?;
        results.set_read_only(true);
        results.set_searchable(true);
        results.set_growable();
        Ok(Self {
            kind: SearchKind::Files,
            query,
            results,
            latest: 0,
            answer: Answer::Waiting,
            ask: None,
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
        self.results.set_mode(Mode::Normal);
        self.query.set_mode(Mode::Insert);
        self.ask();
        self.check_invariants();
    }

    /// Forgets the query and the results, once a search has been picked from or is of another
    /// kind. An answer still on its way is dropped, as it is for a search nobody waits for.
    fn reset(&mut self) {
        self.query.clear();
        drop(self.results.open_buffer(Buffer::new()));
        self.latest += 1;
        self.answer = Answer::Waiting;
    }

    /// Asks the frontend to search for what the query says now.
    fn ask(&mut self) {
        self.latest += 1;
        self.answer = Answer::Waiting;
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
        // What was shown before is only ever the owner's to replace
        // The line break that ends the last result is no row of its own
        drop(
            self.results
                .open_buffer(Buffer::from(text.trim_end_matches('\n'))),
        );
        let was_picking = self.answer == Answer::Picking;
        self.answer = Answer::Ready;
        let handled = if was_picking {
            self.pick(requests)
        } else {
            Handled::Consumed
        };
        self.check_invariants();
        handled
    }

    /// The search `id` failed, so nothing it was asked for is waited for.
    pub(crate) fn failed(&mut self, id: u64) {
        if id == self.latest && self.answer == Answer::Picking {
            self.answer = Answer::Waiting;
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
        let line = self.results.head_line_text();
        let line = line.trim();
        if line.is_empty() {
            return Handled::Consumed;
        }
        requests.push(Action::Editor(match self.kind {
            SearchKind::Files => EditorAction::Open(Path::new(line).into()),
            SearchKind::Text => text_result(line),
        }));
        self.reset();
        Handled::Close
    }
}

fn pick_action() -> Action {
    Action::Overlay(OverlayAction::Search(SearchAction::Pick))
}

/// The action for a line of a text search, `path:line:text`: the file opened at the line. A line
/// that isn't in that form is taken as a path.
fn text_result(line: &str) -> EditorAction {
    let at = line.split_once(':').and_then(|(path, rest)| {
        let (number, _) = rest.split_once(':')?;
        Some((path, number.parse().ok()?))
    });
    match at {
        Some((path, line)) => EditorAction::OpenAt {
            path: Path::new(path).into(),
            line,
        },
        None => EditorAction::Open(Path::new(line).into()),
    }
}

impl Overlay for SearchOverlay {
    /// Feeds `key` to the box that has the focus and runs what it asked for: picking is dealt
    /// with here, and the editor's requests are left in `requests`, which this clears first.
    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        let (event, mut handled) = if self.query.has_focus() {
            let pressed = self.query.key_press(key, requests);
            (pressed.event, pressed.handled)
        } else {
            let handled = self.results.key_press(key, requests);
            // The results answer to the same keys as the query, so they can pick too
            let pick = pick_action();
            let picked = requests.contains(&pick).then_some(Event::Confirmed);
            requests.retain(|action| *action != pick);
            (picked, handled)
        };
        // `i` in the results moves the focus to the query, and the results are never typed in
        if self.results.mode() == Mode::Insert {
            self.results.set_mode(Mode::Normal);
            self.query.set_mode(Mode::Insert);
        }
        match event {
            Some(Event::Changed) => self.ask(),
            Some(Event::Confirmed) => handled = self.pick(requests),
            // It has no action that cancels it
            Some(Event::Cancelled) | None => {}
        }
        self.check_invariants();
        Ok(handled)
    }

    fn close(&mut self) -> Option<Output> {
        self.results.close_find();
        None
    }

    /// Follows `config` from now on, see `TextBox::set_config`.
    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.query.set_config(config)?;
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
        let results = &self.results;
        results.check_invariants();
        assert!(
            results.is_read_only(),
            "the results are the frontend's, and are never typed in"
        );
        assert!(
            results.mode() != Mode::Insert,
            "key_press hands the focus to the query when the results go to insert mode"
        );
    }
}

/// The most rows of results shown at once.
const RESULT_ROWS: u16 = 10;

/// The tallest the search gets: its query, the line under it, the results and the border.
const MAX_HEIGHT: u16 = InputBox::MAX_ROWS + 1 + RESULT_ROWS + 2 * Pane::<SearchBox>::BORDER;

impl SearchOverlay {
    /// The rows of the query, and of the results under their line, which are none when there
    /// is nothing found to show.
    fn heights(&mut self, cols: u16, max: u16) -> (u16, u16) {
        let query = self.query.rows(cols, max);
        if self.results.buffer().rope().byte_len() == 0 {
            return (query, 0);
        }
        let room = max.saturating_sub(query + 1).min(RESULT_ROWS);
        (query, self.results.rows(cols, room))
    }
}

impl Element for SearchOverlay {
    fn is_dirty(&self) -> bool {
        self.query.is_dirty() || self.results.is_dirty()
    }

    fn layout(&self) -> Layout {
        Layout::Float(Fit::centered(
            Size::Percent(60),
            Size::Content { max: MAX_HEIGHT },
        ))
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        match self.heights(cols, max) {
            (query, 0) => query,
            (query, results) => query + 1 + results,
        }
    }

    /// The input box is the top, a line under it, and the results are what is left. The box
    /// without the focus is drawn first, since the cursor is where the last box put it.
    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        let (query_rows, result_rows) = self.heights(rect.area.cols, rect.area.rows);
        let (query, below) = rect.split_top(query_rows);
        if result_rows == 0 {
            // Not drawn, which is how it is up to date
            self.results.mark_drawn();
            canvas.child(&mut self.query, query);
            return;
        }
        let (divider, results) = below.split_top(1);
        divider::draw(divider, canvas);
        if self.query.has_focus() {
            canvas.child(&mut self.results, results);
            canvas.child(&mut self.query, query);
        } else {
            canvas.child(&mut self.query, query);
            canvas.child(&mut self.results, results);
        }
    }
}
