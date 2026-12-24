//! Cases for keys, written as markup: a text with its selection marked in it, the keys typed
//! into an editor that shows it, and the text and the selection they are expected to leave.
//!
//! The selection is marked as Helix marks it, `#[` and `]#` around the graphemes it holds and
//! `|` at the end the head is on: `#[ab|]#c` has its head on the `b`, `#[|ab]#c` on the `a`. A
//! cursor is `#[a|]#`, and `#[|]#` is a cursor at the end of the text, where no grapheme is.
//!
//! The keys are written as a config writes a combo, `gs`, `<C-x>`, `ihello<esc>`, and they run
//! what the default config binds them to, the whole editor taking them.

use std::{ops::Range, path::Path};

use wend_term::frame::Area;
use wend_text::{
    Mode,
    text::{Direction, Text},
};

use super::Editor;
use crate::{
    FilePath,
    config::{Chord, Config},
    input::{Input, key::KeyPattern},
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
    editor.apply(Input::File {
        path: FilePath::new(Path::new("/a.txt")).expect("the path is absolute"),
        name: Path::new("/a.txt").into(),
        bytes: text.as_bytes().into(),
        line: None,
    });
    editor.set_mode(from);
    scratch::testing::select(&mut editor.scratch, &range, direction);

    if !keys.is_empty() {
        let chord: Chord = keys.parse().expect("the keys are written as a combo");
        for pattern in chord.patterns(config.keys.leader.0) {
            let KeyPattern::Key(key) = pattern else {
                panic!("`<char>` is no key to type, in {keys:?}");
            };
            editor.apply(Input::Key(key));
        }
    }

    let shown = marked(editor.scratch.text_box().text());
    assert_eq!(
        (editor.mode(), shown.as_str()),
        (to, expected),
        "{keys:?} typed in {from:?} mode on {input:?}"
    );
}

/// The text of `marked`, with the bytes its selection holds and the way it goes.
#[track_caller]
fn parse(marked: &str) -> (String, Range<usize>, Direction) {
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
