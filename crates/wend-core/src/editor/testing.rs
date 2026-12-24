//! Cases for keys, written as markup: a text with its selection marked in it, the keys typed
//! into an editor that shows it, and the text and the selection they are expected to leave.
//!
//! The selection is marked as Helix marks it, `#[` and `]#` around the graphemes it holds and
//! `|` at the end the head is on: `#[ab|]#c` has its head on the `b`, `#[|ab]#c` on the `a`. A
//! cursor is `#[a|]#`, and `#[|]#` is a cursor at the end of the text, where no grapheme is.
//!
//! The text of a case can't hold `#[` or `]#` besides the marks, as a Rust attribute would, and
//! a forward selection that starts with a literal `|` reads as a backward one.
//!
//! The keys are written as a config writes a combo, `gs`, `<C-x>`, `ihello<esc>`, and they run
//! what the default config binds them to, the whole editor taking them and drawn after each, as
//! a frontend has it.
//!
//! The view starts at the top of the text, unless the head is past the fourth row: the text is
//! then scrolled to put it on the fourth row. In a view this low `scroll.margin` is clamped to
//! two rows.
//!
//! A case says what the text, the selection and the mode end as, and fails on keys that did
//! more, since one that expects no change would pass on them: told a message, left a window or a
//! find prompt open, left the scratch, stopped halfway through a combo or asked the frontend for
//! something, as a save does.

use std::{ops::Range, path::Path};

use wend_term::frame::Area;
use wend_text::{
    Mode,
    text::{Direction, Text},
};
use wend_widgets::keys::KeyPattern;

use super::{Editor, Surface};
use crate::{
    FilePath,
    config::{Chord, Config},
    input::Input,
    output::Output,
    scratch,
};

/// The terminal the keys are typed in: the text has 40 columns and 6 rows, the rest is the
/// line numbers and the status bar. A case about a page or about wrapping counts on it.
const TERMINAL: (u16, u16) = (44, 7);

/// Types `keys` into an editor showing `input` in normal mode, and expects it to show `expected`,
/// still in normal mode.
#[track_caller]
pub(crate) fn check(input: &str, keys: &str, expected: &str) {
    check_modes((Mode::Normal, input), keys, (Mode::Normal, expected));
}

/// As `check`, starting in the mode given with `input` and expecting the one given with
/// `expected`.
#[track_caller]
pub(crate) fn check_modes((from, input): (Mode, &str), keys: &str, (to, expected): (Mode, &str)) {
    let config = Config::default();
    let (cols, rows) = TERMINAL;
    let mut editor = Editor::new(Area::new(cols, rows), &config).expect("the wasm engine starts");
    let (text, range, direction) = parse(input);
    // The keys may leave anything, but what they are held to has to be a marked text too
    parse(expected);
    let file = Input::File {
        path: FilePath::new(Path::new("/a.txt")).expect("the path is absolute"),
        name: Path::new("/a.txt").into(),
        bytes: text.as_bytes().into(),
        line: None,
    };
    apply(&mut editor, file);
    let mut asked = vec![];
    editor.set_mode(from);
    scratch::testing::select(&mut editor.scratch, &range, direction);
    // A selection inside a grapheme is moved to its start, and an empty one covers the next
    assert_eq!(
        marked(editor.scratch.text_box().text()),
        input,
        "the case marks a selection the text can hold"
    );

    if !keys.is_empty() {
        let chord: Chord = keys.parse().expect("the keys are written as a combo");
        for pattern in chord.patterns(config.keys.leader.0) {
            let KeyPattern::Key(key) = pattern else {
                panic!("`<char>` is no key to type, in {keys:?}");
            };
            asked.extend(apply(&mut editor, Input::Key(key)));
        }
    }

    let shown = marked(editor.scratch.text_box().text());
    assert_eq!(
        (editor.mode(), shown.as_str()),
        (to, expected),
        "{keys:?} typed in {from:?} mode on {input:?}"
    );
    assert_eq!(editor.message(), None, "{keys:?} told a message");
    assert!(!editor.overlays.is_open(), "{keys:?} left a window open");
    assert!(
        editor.surface == Surface::Scratch,
        "{keys:?} left the scratch"
    );
    let text_box = editor.scratch.text_box();
    assert!(!text_box.is_finding(), "{keys:?} left the find prompt open");
    assert!(
        !text_box.is_combo_pending(),
        "{keys:?} left a combo pending"
    );
    assert!(
        asked.is_empty(),
        "{keys:?} asked the frontend for {asked:?}"
    );
}

/// Applies `input` and gives the frames it drew back, as a frontend does once they are on the
/// screen, so the next key finds the editor drawn: what follows the cursor is done as it is.
/// Returns what the editor asked the frontend to do.
fn apply(editor: &mut Editor, input: Input) -> Vec<Output> {
    editor.apply(input);
    let mut asked = vec![];
    // Until there is nothing left, as a frame given back can be answered with another
    loop {
        let outputs: Vec<Output> = editor.drain_outputs().collect();
        if outputs.is_empty() {
            return asked;
        }
        for output in outputs {
            match output {
                Output::Frame(frame) => editor.apply(Input::Drawn(frame)),
                // Told on the way, and nothing to answer
                Output::Document { .. } | Output::Wake(_) => {}
                request => asked.push(request),
            }
        }
    }
}

/// The text of `marked`, with the bytes its selection holds and the way it goes.
#[track_caller]
fn parse(marked: &str) -> (String, Range<usize>, Direction) {
    // With a mark of the text's own it is read wrong, and the case starts somewhere else
    assert!(
        marked.matches("#[").count() == 1 && marked.matches("]#").count() == 1,
        "a case holds one `#[` and one `]#`, the marks of its selection: {marked:?}"
    );
    let (before, rest) = marked.split_once("#[").expect("`#[` starts the selection");
    let (inside, after) = rest.split_once("]#").expect("`]#` ends the selection");
    let (selected, direction) = match inside.strip_prefix('|') {
        Some(selected) => (selected, Direction::Backward),
        None => (
            inside.strip_suffix('|').expect("`|` marks the head"),
            Direction::Forward,
        ),
    };
    let text = [before, selected, after].concat();
    (text, before.len()..before.len() + selected.len(), direction)
}

/// `text` with its selection marked in it. A selection of one grapheme goes forward.
fn marked(text: &Text) -> String {
    let selection = text.selection();
    let (open, close) = if selection.head() < selection.anchor() {
        ("#[|", "]#")
    } else {
        ("#[", "|]#")
    };
    let range = text.selected_range();
    let mut marked = text.buffer().rope().to_string();
    marked.insert_str(range.end, close);
    marked.insert_str(range.start, open);
    marked
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_marked_selection_is_read_back_as_it_was_written() {
        check("#[a|]#bc", "", "#[a|]#bc");
        check("a#[bc|]#", "", "a#[bc|]#");
        check("a#[|bc]#d", "", "a#[|bc]#d");
        check("#[|]#", "", "#[|]#");
        check("abc#[|]#", "", "abc#[|]#");
        check("one\nt#[wo\nth|]#ree\n", "", "one\nt#[wo\nth|]#ree\n");
        check("a#[e\u{301}漢|]#b", "", "a#[e\u{301}漢|]#b");
        check("a#[\r\n|]#b", "", "a#[\r\n|]#b");
    }

    #[test]
    #[should_panic(expected = "the case marks a selection the text can hold")]
    fn a_selection_the_text_cannot_hold_fails_its_case() {
        check("a#[|]#bc", "d", "a#[c|]#");
    }

    #[test]
    #[should_panic(expected = "a case holds one `#[` and one `]#`")]
    fn a_text_that_holds_a_mark_of_its_own_fails_its_case() {
        check("#[derive]\n#[a|]#", "", "#[derive]\n#[a|]#");
    }

    #[test]
    #[should_panic(expected = "asked the frontend for [Save")]
    fn keys_that_ask_the_frontend_for_something_fail_their_case() {
        check("#[a|]#", ":w<enter>", "#[a|]#");
    }

    #[test]
    fn keys_are_written_as_the_config_writes_them() {
        check("one\ntwo\n#[t|]#hree", "gs", "#[o|]#ne\ntwo\nthree");
        check("#[o|]#ne", "i<lt><space><esc>", "< #[o|]#ne");
        check("#[o|]#ne two", "wd", "#[t|]#wo");
    }

    #[test]
    fn a_case_starts_and_ends_in_the_modes_it_says() {
        check_modes((Mode::Select, "#[o|]#ne"), "l", (Mode::Select, "#[on|]#e"));
        check_modes((Mode::Insert, "#[o|]#ne"), "x", (Mode::Insert, "x#[o|]#ne"));
        check_modes((Mode::Normal, "#[o|]#ne"), "v", (Mode::Select, "#[o|]#ne"));
    }
}
