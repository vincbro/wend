//! The docs of what is at the cursor: asking a language server for them, and showing what it
//! answers.

use std::{path::Path, time::Duration};

use wend_term::cover;
use wend_ui::Loading;

use super::{Editor, MessageKind, Result};
use crate::{
    config::Config,
    frame::Area,
    input::{
        HoverAnswer, Mode,
        key::{Key, KeyCode},
    },
    layout::text,
    output::Output,
    overlay::Place,
};

/// What the editor last asked a language server about.
///
/// After every public call it waits for the answer exactly when a request is waiting, which
/// `check_invariants` checks.
#[derive(Debug)]
pub(super) struct Docs {
    /// The id of the last request. Ids are never used again, so a late answer to an older one
    /// is told apart.
    last_id: u64,
    /// The last request, until it is answered.
    waiting: Option<Request>,
    /// The wait for the answer, which shows a box that says so at the cursor while it lasts.
    loading: Loading,
    /// The time since the editor started, as last told.
    now: Duration,
}

impl Docs {
    pub(super) fn new(config: &Config) -> Self {
        Self {
            last_id: 0,
            waiting: None,
            loading: text::loading(config.animation.loading_delay.duration()),
            now: Duration::ZERO,
        }
    }

    pub(super) fn set_config(&mut self, config: &Config) {
        self.loading
            .set_delay(config.animation.loading_delay.duration());
    }

    /// When the wait next looks different, none while nothing is waited for.
    pub(super) fn next_wake(&self) -> Option<Duration> {
        self.loading.next_wake(self.now)
    }

    pub(super) fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.loading.check_invariants();
        assert_eq!(
            self.loading.is_waiting(),
            self.waiting.is_some(),
            "the wait goes on exactly while a request is waited for"
        );
    }
}

/// What the user waits for, which shows the same box at the cursor while it is on its way.
#[derive(Debug)]
pub(super) struct Request {
    pub(super) place: Place,
    pub(super) wants: Wants,
}

#[derive(Debug)]
pub(super) enum Wants {
    /// The docs of what is at the cursor.
    Docs {
        /// Whether the box is to open with the keys.
        is_focused: bool,
    },
    /// What can be done about the selection.
    Actions,
}

/// What the answer to a request for docs is about.
struct Asked {
    place: Place,
    is_focused: bool,
}

impl Editor {
    pub(super) fn cursor_place(&self) -> Option<Place> {
        Some(Place {
            path: self.workspace.shown_path()?.clone(),
            version: self.scratch.buffer().version(),
            at: self.scratch.head(),
        })
    }

    /// Says it is `now` since the editor started, and shows the box that says the docs are on
    /// their way once it is due and as the spinner turns.
    pub(super) fn tick_docs(&mut self, now: Duration) {
        self.docs.now = now.max(self.docs.now);
        self.docs.loading.step(self.docs.now);
        self.docs.loading.clear_dirty();
        self.show_wait();
    }

    /// Shows the box of the wait at the cursor, as the spinner is now, if the wait shows.
    fn show_wait(&mut self) {
        let (Some(request), Some(frame)) = (&self.docs.waiting, self.docs.loading.frame()) else {
            return;
        };
        let words = cover::cover(Area::new(0, 0), usize::from(frame));
        self.overlays.show_wait(&words.text, request.place.clone());
    }

    /// Gives the keys to the box of docs that is up, or asks for one that opens with them.
    pub(super) fn focus_docs(&mut self) {
        self.drop_stale_docs();
        if let Some(Wants::Docs { is_focused }) =
            self.docs.waiting.as_mut().map(|request| &mut request.wants)
        {
            // They are asked for already, and open with the keys when they come
            *is_focused = true;
        } else if self.docs.waiting.is_none() && self.overlays.peeked().is_some() {
            self.overlays.focus_docs();
        } else {
            self.ask(true);
        }
    }

    /// Asks the frontend what the language server says of the text at the cursor, to show
    /// without taking the keys.
    pub(super) fn ask_for_docs(&mut self) {
        self.ask(false);
    }

    /// Takes the box of docs away once it is no longer about what is at the cursor, or
    /// something else has the keys or the user types.
    pub(super) fn drop_stale_docs(&mut self) {
        let Some(place) = self
            .docs
            .waiting
            .as_ref()
            .map(|request| &request.place)
            .or_else(|| self.overlays.peeked())
        else {
            return;
        };
        let is_current = self.mode() != Mode::Insert && self.cursor_place().as_ref() == Some(place);
        if !is_current {
            self.drop_docs();
        }
    }

    /// Takes the box of docs away if `key` is the escape that does. Returns whether it was,
    /// and the key is then used up.
    pub(super) fn dismiss_docs(&mut self, key: Key) -> bool {
        self.drop_stale_docs();
        // A combo being typed has the escape first, which cancels it
        let is_for_box = key == Key::new(KeyCode::Esc)
            && (self.docs.waiting.is_some() || self.overlays.peeked().is_some())
            && !self.scratch.is_combo_pending();
        if !is_for_box {
            return false;
        }
        self.drop_docs();
        true
    }

    /// Takes the box of docs away, whether it holds them or says they are on their way, and wants
    /// no answer to the request that is waited for.
    pub(super) fn drop_docs(&mut self) {
        self.overlays.hide_docs();
        self.docs.waiting = None;
        self.docs.loading.stop();
    }

    fn ask(&mut self, is_focused: bool) {
        self.close_overlays();
        // The server is told of the text as it is now before it is asked about it
        self.sync_documents();
        let Some(place) = self.cursor_place() else {
            self.overlays
                .notifications_mut()
                .push(MessageKind::Info, "no language server for this file");
            return;
        };
        let (path, version, at) = (place.path.clone(), place.version, place.at);
        let id = self.begin_request(place, Wants::Docs { is_focused });
        self.outputs.push(Output::Hover {
            id,
            path,
            version,
            at,
        });
    }

    /// Starts waiting for the answer to a request about `place`, which replaces the one that was
    /// waited for, and returns the id to ask with.
    pub(super) fn begin_request(&mut self, place: Place, wants: Wants) -> u64 {
        self.docs.last_id += 1;
        self.docs.waiting = Some(Request { place, wants });
        self.docs.loading.start(self.docs.now);
        self.docs.loading.clear_dirty();
        self.show_wait();
        self.docs.last_id
    }

    /// Takes the request that is waited for if `id` is the one of the newest, and stops the wait
    /// and its box. An answer to an older request is none.
    pub(super) fn finish_request(&mut self, id: u64) -> Option<Request> {
        if id != self.docs.last_id {
            return None;
        }
        let asked = self.docs.waiting.take()?;
        self.docs.loading.stop();
        Some(asked)
    }

    /// Gives the box of docs the highlights of the language its text is written in, asking the
    /// frontend for what is missing. It is done again whenever a language or grammar arrives.
    pub(super) fn dress_docs(&mut self) -> Result<()> {
        let tab_width = self.config.text.tab_width;
        let Some(hover) = self.overlays.docs_mut() else {
            return Ok(());
        };
        let Some(language) = hover.language().cloned() else {
            return Ok(());
        };
        let languages = &self.config.languages;
        let text_box = hover.text_box_mut();
        let dressed = self
            .workspace
            .dress(text_box, Some(language), tab_width, languages)?;
        // It is no file, but the settings of the language may be read from one in the root
        self.ask_about(dressed, self.places.expand(Path::new("hover.md")));
        Ok(())
    }

    /// Shows the answer to request `id`, unless it is no longer wanted: a newer request was
    /// made, or the user has gone on to something else.
    pub(super) fn take_docs(&mut self, id: u64, answer: HoverAnswer) {
        if id != self.docs.last_id {
            return;
        }
        let Some(Request {
            place,
            wants: Wants::Docs { is_focused },
        }) = self.finish_request(id)
        else {
            return;
        };
        let asked = Asked { place, is_focused };
        let is_wanted = !self.overlays.is_open()
            && self.mode() != Mode::Insert
            && self.cursor_place().as_ref() == Some(&asked.place);
        if !is_wanted {
            self.drop_docs();
            return;
        }
        let said = match answer {
            HoverAnswer::Docs { text, is_markdown } => {
                let markdown = self.config.languages.by_name("markdown").cloned();
                let language = markdown.filter(|_| is_markdown);
                self.overlays
                    .show_docs(&text, language, asked.place, &mut self.outputs);
                if asked.is_focused {
                    self.overlays.focus_docs();
                }
                if let Err(error) = self.dress_docs() {
                    self.fail(&error);
                }
                return;
            }
            HoverAnswer::Nothing => "no docs for this".into(),
            HoverAnswer::Unavailable(why) => why,
        };
        self.drop_docs();
        self.overlays
            .notifications_mut()
            .push(MessageKind::Info, &said);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        FilePath,
        config::Config,
        frame::Area,
        input::{
            Input,
            action::{Action, EditorAction},
        },
    };

    fn editor() -> Editor {
        editor_in(Area::new(60, 12))
    }

    fn editor_in(area: Area) -> Editor {
        let mut editor = Editor::new(area, &Config::default()).unwrap();
        let path = FilePath::new(Path::new("/a.txt")).unwrap();
        editor.apply(Input::File {
            path: path.clone(),
            name: path.as_path().into(),
            bytes: Box::from(&b"one two"[..]),
            line: None,
        });
        drop(editor.drain_outputs());
        editor
    }

    fn press(editor: &mut Editor, keys: &str) {
        for c in keys.chars() {
            let code = if c == '\u{1b}' {
                KeyCode::Esc
            } else {
                KeyCode::Char(c)
            };
            editor.apply(Input::Key(Key::new(code)));
        }
    }

    /// Presses `<leader>k` and gives the id it asked with.
    fn ask(editor: &mut Editor) -> u64 {
        ask_with(editor, " k")
    }

    /// Presses `keys` and gives the id they asked with.
    fn ask_with(editor: &mut Editor, keys: &str) -> u64 {
        drop(editor.drain_outputs());
        press(editor, keys);
        let asked = editor.drain_outputs().find_map(|output| match output {
            Output::Hover { id, .. } => Some(id),
            _ => None,
        });
        asked.expect("`<leader>k` asks")
    }

    fn answer(editor: &mut Editor, id: u64, answer: HoverAnswer) -> String {
        editor.apply(Input::Hover { id, answer });
        let frame = editor.frame();
        let mut text = String::new();
        for row in 0..frame.area().rows {
            for cell in frame.row(row) {
                text.push_str(cell.grapheme.as_str_sanitize());
            }
            text.push('\n');
        }
        text
    }

    fn plain(text: &str) -> HoverAnswer {
        plain_text(text.into())
    }

    fn plain_text(text: Box<str>) -> HoverAnswer {
        HoverAnswer::Docs {
            text,
            is_markdown: false,
        }
    }

    fn docs() -> HoverAnswer {
        plain("a number")
    }

    #[test]
    fn the_cursor_is_asked_about_in_the_text_as_it_is() {
        let mut editor = editor();
        let action = Action::Editor(EditorAction::OpenHover);
        editor.perform(&action);
        let asked = editor.drain_outputs().find_map(|output| match output {
            Output::Hover { version, at, .. } => Some((version, at)),
            _ => None,
        });
        assert_eq!(asked, Some((editor.scratch.buffer().version(), 0)));
    }

    #[test]
    fn with_a_selection_it_is_the_cursor_that_is_asked_about() {
        let mut editor = editor();
        drop(editor.frame());
        press(&mut editor, "vllll");
        drop(editor.drain_outputs());

        editor.perform(&Action::Editor(EditorAction::OpenHover));

        let asked = editor.drain_outputs().find_map(|output| match output {
            Output::Hover { at, .. } => Some(at),
            _ => None,
        });
        assert_eq!(asked, Some(4), "on the `t`, and the selection starts at 0");
    }

    /// What is on screen once `keys` are pressed.
    fn after(editor: &mut Editor, keys: &str) -> String {
        press(editor, keys);
        answer(editor, 0, HoverAnswer::Nothing)
    }

    /// An editor with the docs shown and the keys still in the text.
    fn showing() -> Editor {
        let mut editor = editor();
        drop(editor.frame());
        let id = ask(&mut editor);
        let shown = answer(&mut editor, id, docs());
        assert!(shown.contains("│ a number"), "{shown}");
        editor
    }

    #[test]
    fn the_answer_shows_a_box_and_the_text_keeps_the_keys() {
        let editor = showing();
        assert!(!editor.overlays.is_open());
    }

    #[test]
    fn the_box_goes_when_the_cursor_moves() {
        let mut editor = showing();
        let shown = after(&mut editor, "l");
        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn the_box_does_not_come_back_with_the_cursor() {
        let mut editor = showing();
        let shown = after(&mut editor, "lh");
        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn the_box_goes_when_the_user_starts_typing() {
        let mut editor = showing();
        let shown = after(&mut editor, "i");
        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn the_box_goes_when_a_window_opens() {
        let mut editor = showing();
        press(&mut editor, ":");
        let shown = after(&mut editor, "\u{1b}");
        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn escape_takes_the_box_away_and_nothing_else() {
        let mut editor = editor();
        drop(editor.frame());
        press(&mut editor, "vll");
        let id = ask(&mut editor);
        answer(&mut editor, id, docs());
        let selected = editor.scratch.head();

        let shown = after(&mut editor, "\u{1b}");

        assert!(!shown.contains("a number"), "{shown}");
        assert_eq!(editor.mode(), Mode::Select, "the esc was for the box");
        assert_eq!(editor.scratch.head(), selected);
    }

    #[test]
    fn escape_cancels_a_combo_before_it_takes_the_box_away() {
        let mut editor = showing();

        let shown = after(&mut editor, " \u{1b}");
        assert!(shown.contains("a number"), "the combo had the esc: {shown}");

        let shown = after(&mut editor, "\u{1b}");
        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn escape_cancels_a_combo_in_the_box_before_it_closes_it() {
        let mut editor = showing();
        press(&mut editor, " K");

        press(&mut editor, "g\u{1b}");
        assert!(editor.overlays.is_open(), "the combo had the esc");

        press(&mut editor, "\u{1b}");
        assert!(!editor.overlays.is_open());
    }

    #[test]
    fn going_in_gives_the_box_that_is_up_the_keys() {
        let mut editor = showing();
        drop(editor.drain_outputs());

        press(&mut editor, " K");

        assert!(editor.overlays.is_open());
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Hover { .. })),
            "it is not asked for again"
        );
    }

    #[test]
    fn going_in_with_no_box_up_asks_and_opens_it_with_the_keys() {
        let mut editor = editor();
        let id = ask_with(&mut editor, " K");

        let shown = answer(&mut editor, id, docs());

        assert!(shown.contains("│ a number"), "{shown}");
        assert!(editor.overlays.is_open());
    }

    #[test]
    fn the_answer_opens_a_box_that_has_the_keys() {
        let mut editor = editor();
        let id = ask_with(&mut editor, " K");

        let shown = answer(&mut editor, id, docs());

        assert!(shown.contains("│ a number"), "{shown}");
        assert!(editor.overlays.is_open());
    }

    #[test]
    fn the_box_is_as_big_as_the_config_lets_a_hover_box_be() {
        let mut editor = editor();
        let config = Config::parse("[hover]\nmax_width = 20\n").unwrap();
        editor.apply(Input::Config(Box::new(config)));
        let id = ask(&mut editor);

        let shown = answer(&mut editor, id, plain(&"word ".repeat(40)));

        let top = shown.lines().find(|row| row.contains('╭')).unwrap();
        let border = top
            .chars()
            .skip_while(|&c| c != '╭')
            .take_while(|&c| c != '╮');
        assert_eq!(border.count() + 1, 20, "{shown}");
    }

    #[test]
    fn a_box_with_no_most_width_is_as_wide_as_what_it_says() {
        let mut editor = editor_in(Area::new(160, 30));
        let config = Config::parse("[hover]\nmax_width = 0\n").unwrap();
        editor.apply(Input::Config(Box::new(config)));
        let id = ask(&mut editor);
        let line = "x".repeat(90);

        let text = line.as_str().into();
        let shown = answer(&mut editor, id, plain_text(text));

        assert!(shown.contains(&format!("│ {line}")), "{shown}");
        assert!(!shown.contains('↩'), "on one row: {shown}");
    }

    #[test]
    fn a_box_with_no_most_height_is_as_tall_as_what_it_says() {
        let mut editor = editor_in(Area::new(60, 40));
        let config = Config::parse("[hover]\nmax_height = 0\n").unwrap();
        editor.apply(Input::Config(Box::new(config)));
        let id = ask(&mut editor);
        let lines: Vec<_> = (1..=25).map(|number| format!("line {number}.")).collect();

        let text = lines.join("\n").into();
        let shown = answer(&mut editor, id, plain_text(text));

        for line in &lines {
            assert!(shown.contains(line.as_str()), "{line} in {shown}");
        }
    }

    #[test]
    fn escape_goes_back_to_the_text() {
        let mut editor = editor();
        let id = ask_with(&mut editor, " K");
        answer(&mut editor, id, docs());

        press(&mut editor, "\u{1b}");

        assert!(!editor.overlays.is_open());
    }

    #[test]
    fn markdown_asks_the_frontend_for_its_language_and_plain_text_does_not() {
        let asked = |is_markdown| {
            let mut editor = editor();
            let id = ask(&mut editor);
            drop(editor.drain_outputs());
            let text = "```rust\nfn a()\n```".into();
            answer(&mut editor, id, HoverAnswer::Docs { text, is_markdown });
            editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Language { tag, .. } if tag.as_str() == "markdown"))
        };

        assert!(asked(true));
        assert!(!asked(false));
    }

    #[test]
    fn nothing_to_say_is_said() {
        let mut editor = editor();
        let id = ask(&mut editor);
        answer(&mut editor, id, HoverAnswer::Nothing);
        assert_eq!(editor.message(), Some("no docs for this"));
    }

    #[test]
    fn why_there_is_no_answer_is_said() {
        let mut editor = editor();
        let id = ask(&mut editor);
        let why = HoverAnswer::Unavailable("ra is still starting".into());
        answer(&mut editor, id, why);
        assert_eq!(editor.message(), Some("ra is still starting"));
    }

    fn screen(editor: &mut Editor) -> String {
        let frame = editor.frame();
        (0..frame.area().rows)
            .flat_map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .chain(Some("\n"))
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    fn the_box_says_the_docs_are_on_their_way_from_the_key_and_the_answer_takes_its_place() {
        let mut editor = editor();
        let id = ask(&mut editor);

        assert!(screen(&mut editor).contains("Loading"), "from the key");

        let shown = answer(&mut editor, id, docs());
        assert!(shown.contains("a number"));
        assert!(!shown.contains("Loading"));
    }

    #[test]
    fn an_answer_of_nothing_takes_the_wait_away() {
        let mut editor = editor();
        let id = ask(&mut editor);

        let shown = answer(&mut editor, id, HoverAnswer::Nothing);

        assert!(!shown.contains("Loading"));
    }

    #[test]
    fn escape_ends_the_wait_and_the_answer_that_comes_after_is_dropped() {
        let mut editor = editor();
        let id = ask(&mut editor);

        press(&mut editor, "\u{1b}");
        assert!(!screen(&mut editor).contains("Loading"));

        let shown = answer(&mut editor, id, docs());
        assert!(!shown.contains("a number"), "nobody wants it");
        assert_eq!(editor.docs.next_wake(), None, "nothing is waited for");
    }

    #[test]
    fn going_in_while_the_docs_are_on_their_way_opens_them_with_the_keys() {
        let mut editor = editor();
        let id = ask(&mut editor);
        drop(editor.drain_outputs());

        press(&mut editor, " K");
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Hover { .. })),
            "they are not asked for twice"
        );
        answer(&mut editor, id, docs());

        assert!(editor.overlays.is_open(), "the box has the keys");
    }

    #[test]
    fn the_wait_turns_while_it_lasts_and_asks_for_no_wake_after() {
        let mut editor = editor();
        let id = ask(&mut editor);
        let first = editor.docs.next_wake().expect("the spinner turns");

        editor.apply(Input::Tick(first));
        assert!(editor.docs.next_wake().is_some_and(|next| next > first));

        answer(&mut editor, id, docs());
        assert_eq!(editor.docs.next_wake(), None);
    }

    #[test]
    fn an_answer_to_an_older_request_is_dropped() {
        let mut editor = editor();
        let old = ask(&mut editor);
        let new = ask(&mut editor);

        let shown = answer(&mut editor, old, docs());
        assert!(!shown.contains("a number"), "{shown}");

        let shown = answer(&mut editor, new, docs());
        assert!(shown.contains("a number"), "{shown}");
    }

    #[test]
    fn an_answer_is_dropped_once_the_cursor_has_moved() {
        let mut editor = editor();
        drop(editor.frame());
        let id = ask(&mut editor);
        press(&mut editor, "l");

        let shown = answer(&mut editor, id, docs());

        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn an_answer_is_dropped_once_the_user_is_typing() {
        let mut editor = editor();
        let id = ask(&mut editor);
        press(&mut editor, "i");

        let shown = answer(&mut editor, id, docs());

        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn an_answer_is_dropped_while_a_window_is_open() {
        let mut editor = editor();
        let id = ask(&mut editor);
        press(&mut editor, ":");

        let shown = answer(&mut editor, id, docs());

        assert!(!shown.contains("a number"), "{shown}");
    }

    #[test]
    fn a_text_with_no_file_asks_nobody() {
        let mut editor = Editor::new(Area::new(60, 12), &Config::default()).unwrap();
        press(&mut editor, " k");
        assert!(
            !editor
                .drain_outputs()
                .any(|output| matches!(output, Output::Hover { .. }))
        );
    }

    #[test]
    fn moving_or_escaping_during_the_loading_delay_cancels_the_wait() {
        let config = Config::parse("[animation]\nloading_delay = 200\n").unwrap();
        let mut moved = editor();
        moved.apply(Input::Config(Box::new(config.clone())));
        drop(moved.frame());

        let id = ask(&mut moved);
        assert!(
            !screen(&mut moved).contains("Loading"),
            "still in the delay"
        );
        press(&mut moved, "l");
        moved.apply(Input::Tick(Duration::from_millis(250)));
        assert!(
            !screen(&mut moved).contains("Loading"),
            "moving canceled the wait"
        );
        assert!(!answer(&mut moved, id, docs()).contains("a number"));

        let mut escaped = editor();
        escaped.apply(Input::Config(Box::new(config)));
        let id = ask(&mut escaped);
        press(&mut escaped, "\u{1b}");
        escaped.apply(Input::Tick(Duration::from_millis(250)));
        assert!(
            !screen(&mut escaped).contains("Loading"),
            "escape canceled the wait"
        );
        assert!(!answer(&mut escaped, id, docs()).contains("a number"));
    }
}
