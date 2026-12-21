use std::{num::NonZeroUsize, path::Path, time::Duration};

#[path = "support/grammar.rs"]
mod grammar;
#[path = "support/probe.rs"]
mod probe;

use wend_core::{
    FilePath,
    config::{Config, LanguageSettings},
    editor::Editor,
    frame::{Area, CellPosition, Content, Frame},
    input::{
        Failure, GrammarFiles, HoverAnswer, Input, Message, Mode, OverlayFiles, PreviewFile,
        ShellEvent,
        action::{Action, EditorAction, SearchKind},
        key::{Key, KeyCode},
    },
    output::Output,
    places::Places,
    syntax::{Highlight, LanguageTag},
    theme::{CursorDrawnBy, Theme},
};

/// The path of `name` in the root of the file system.
fn file_path(name: &str) -> FilePath {
    FilePath::new(&Path::new("/").join(name)).expect("a name joined to the root is absolute")
}

/// Applies `input` and hands the frames back the way a frontend does once they are drawn.
/// Returns everything the editor sent.
fn exchange(editor: &mut Editor, input: Input) -> Vec<Output> {
    editor.apply(input);
    let outputs: Vec<Output> = editor.drain_outputs().collect();
    for output in &outputs {
        if let Output::Frame(frame) = output {
            editor.apply(Input::Drawn(frame.clone()));
        }
    }
    outputs
}

/// The last frame among `outputs`, which is what the screen shows once they are all drawn.
fn last_frame(outputs: Vec<Output>) -> Frame {
    outputs
        .into_iter()
        .rev()
        .find_map(|output| match output {
            Output::Frame(frame) => Some(frame),
            _ => None,
        })
        .expect("every input is answered with a frame, because they are all handed back")
}

/// What the screen shows at `at`, by when a message that was told a second before has slid into
/// place, or out.
fn frame_at(editor: &mut Editor, at: Duration) -> Frame {
    let sent = exchange(editor, Input::Tick(at));
    // A tick sends nothing when nothing moved, and then what is on the screen is what there was
    let frame = sent.into_iter().rev().find_map(|output| match output {
        Output::Frame(frame) => Some(frame),
        _ => None,
    });
    frame.unwrap_or_else(|| editor.frame())
}

/// The key press `c` stands for, `\u{1b}` being escape and `\n` enter.
fn key_input(c: char) -> Input {
    let code = match c {
        '\u{1b}' => KeyCode::Esc,
        '\n' => KeyCode::Enter,
        _ => KeyCode::Char(c),
    };
    Input::Key(Key::new(code))
}

/// Presses `keys` one after another, `\u{1b}` being escape and `\n` enter, and returns the
/// last frame the editor drew.
fn press(editor: &mut Editor, keys: &str) -> Frame {
    let mut frame = None;
    for c in keys.chars() {
        frame = Some(last_frame(exchange(editor, key_input(c))));
    }
    frame.expect("there is at least one key to press")
}

/// The part of a config that has no window slide, since a test reads the screen without letting
/// time pass.
const NO_SLIDE: &str = "[animation]\nopen = 0\nclose = 0\n";

/// The default config, with no window sliding, and no cover over a preview that is waited for,
/// which the tests that are about it ask for.
fn still() -> Config {
    covering_after(60_000)
}

/// As `still`, with a preview covered once it has been waited for `milliseconds`.
fn covering_after(milliseconds: u64) -> Config {
    Config::parse(&format!("{NO_SLIDE}loading_delay = {milliseconds}\n"))
        .expect("the animation section is a config")
}

/// The rows under the view that the status bar takes.
const STATUS_ROWS: u16 = 1;

/// An editor whose view is `cols` by `rows`, with a status bar under it, that has opened a
/// plain text file holding `text`.
fn editor(text: &str, cols: u16, rows: u16) -> Editor {
    editor_with(&still(), text, cols, rows)
}

/// An editor as `editor` makes it, with `config`.
fn editor_with(config: &Config, text: &str, cols: u16, rows: u16) -> Editor {
    let mut editor =
        Editor::new(Area::new(cols, rows + STATUS_ROWS), config).expect("the wasm engine starts");
    exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
    let file = Input::File {
        path: file_path("a.txt"),
        name: Path::new("/").join("a.txt").into(),
        bytes: text.as_bytes().into(),
        line: None,
    };
    exchange(&mut editor, file);
    editor
}

/// The columns the line numbers take in front of the text, for a file that is short: three
/// digits and a space.
const GUTTER: u16 = 4;

/// What a row shows to the right of the gutter.
fn row_text(frame: &Frame, row: u16) -> String {
    let text: String = frame
        .row(row)
        .iter()
        .skip(usize::from(GUTTER))
        .filter(|cell| !cell.covered)
        .map(|cell| cell.grapheme.as_str_sanitize())
        .collect();
    text.trim_end().to_owned()
}

/// What a row shows in the gutter, the line numbers in front of the text.
fn gutter_text(frame: &Frame, row: u16) -> String {
    frame
        .row(row)
        .iter()
        .take(usize::from(GUTTER))
        .map(|cell| cell.grapheme.as_str_sanitize())
        .collect()
}

#[cfg(test)]
mod tests {
    use wend_core::input::action::Scope;

    use super::*;

    #[test]
    fn typing_inserts_in_front_of_the_cursor() {
        let mut editor = editor("world", 20, 3);
        let frame = press(&mut editor, "ihello ");

        assert_eq!(row_text(&frame, 0), "hello world");
        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(GUTTER + 6, 0)),
            "the cursor stays on the w it started on"
        );
    }

    #[test]
    fn motions_move_the_frame_cursor() {
        let mut editor = editor("one two\nthree", 20, 3);
        let frame = press(&mut editor, "jl");

        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(GUTTER + 1, 1)),
            "on the h of three"
        );
    }

    /// Every row of `frame` as text, with the cursor, which is all a user can tell apart.
    fn screen(frame: &Frame, rows: u16) -> (Vec<String>, Option<CellPosition>) {
        let text = (0..rows).map(|row| row_text(frame, row)).collect();
        (text, frame.cursor())
    }

    #[test]
    fn a_batch_of_keys_leaves_what_the_same_keys_one_by_one_do() {
        // Edits, motions, mode changes and a line break, in a text that scrolls
        let keys = "ihello \u{1b}wdwjjxo\u{1b}kkAend\u{1b}ggGbbcwtext\u{1b}u";
        let text = "one two\nthree four\nfive six\nseven eight\nnine ten";
        let mut one_by_one = editor(text, 20, 3);
        let expected = screen(&press(&mut one_by_one, keys), 3);

        let mut batched = editor(text, 20, 3);
        let mut inputs: Vec<Input> = keys.chars().map(key_input).collect();
        batched.apply_batch(&mut inputs);
        assert!(
            inputs.is_empty(),
            "the batch is taken, so it can be filled again"
        );
        let outputs: Vec<Output> = batched.drain_outputs().collect();
        let frames = outputs
            .iter()
            .filter(|output| matches!(output, Output::Frame(_)))
            .count();

        assert_eq!(frames, 1, "a batch makes one frame");
        assert_eq!(screen(&last_frame(outputs), 3), expected);
    }

    #[test]
    fn an_empty_batch_draws_nothing() {
        let mut editor = editor("abc", 20, 3);
        editor.apply_batch(&mut Vec::new());

        assert_eq!(editor.drain_outputs().count(), 0);
    }

    #[test]
    fn the_gutter_counts_rows_from_the_cursor() {
        let mut editor = editor("a\nb\nc\nd", 20, 4);
        let frame = press(&mut editor, "jj");

        let shown: Vec<_> = (0..4).map(|row| gutter_text(&frame, row)).collect();
        assert_eq!(
            shown,
            ["  2 ", "  1 ", "  3 ", "  1 "],
            "the cursor is on line 3, the other rows are their distance away"
        );
    }

    #[test]
    fn deleting_a_word_removes_it_from_the_frame() {
        let mut editor = editor("hello world", 20, 3);
        let frame = press(&mut editor, "wd");

        assert_eq!(
            row_text(&frame, 0),
            "world",
            "the word and its space are gone"
        );
        assert_eq!(frame.cursor(), Some(CellPosition::new(GUTTER, 0)));
    }

    #[test]
    fn revert_shows_the_clean_text_again() {
        let mut editor = editor("abc", 20, 3);
        let frame = press(&mut editor, "ix\u{1b}u");

        assert_eq!(row_text(&frame, 0), "abc");
    }

    #[test]
    fn jumping_to_the_end_scrolls_it_on_screen() {
        let text: Vec<String> = (0..50).map(|line| line.to_string()).collect();
        let mut editor = editor(&text.join("\n"), 20, 5);
        let frame = press(&mut editor, "ge");

        let cursor = frame.cursor().unwrap();
        assert!(cursor.row < 5, "the cursor is inside the frame");
        assert_eq!(
            row_text(&frame, cursor.row),
            "49",
            "the cursor's row shows the last line"
        );
        assert_eq!(cursor.col, GUTTER + 1, "on the last grapheme, the 9");
    }

    #[test]
    fn the_status_row_names_the_file_and_marks_it_until_it_is_saved() {
        let mut editor = editor("abc\ndef", 40, 3);
        let row = |frame: &Frame| row_text(frame, 3);

        let frame = press(&mut editor, "jl");
        assert!(row(&frame).contains("a.txt   "), "got {}", row(&frame));
        assert!(row(&frame).ends_with("2:2  2 lines"), "got {}", row(&frame));

        let frame = press(&mut editor, "ix\u{1b}");
        assert!(row(&frame).contains("a.txt ●"), "unsaved changes");

        let write = Action::parse(Scope::Scratch, "write").unwrap();
        let rope = exchange(&mut editor, Input::Action(write))
            .into_iter()
            .find_map(|output| match output {
                Output::Save { rope, .. } => Some(rope),
                _ => None,
            })
            .expect("the editor asks for the save");
        let frame = last_frame(exchange(
            &mut editor,
            Input::Saved {
                path: file_path("a.txt"),
                name: Path::new("/a.txt").into(),
                from: Some(file_path("a.txt")),
                rope,
            },
        ));
        assert!(!row(&frame).contains('●'), "only the save changed the row");
    }

    #[test]
    fn the_status_bar_is_the_last_row() {
        let mut editor = editor("abc", 20, 3);
        let frame = press(&mut editor, "l");

        let last: String = frame
            .row(3)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect();
        assert!(
            last.starts_with(" NOR "),
            "the mode, under the scratch: {last}"
        );
        assert_eq!(
            row_text(&frame, 2),
            "",
            "and the scratch's own rows above it"
        );
    }

    #[test]
    fn a_terminal_wider_than_the_text_centers_it() {
        // The gutter and 100 columns of text are 104 wide, so 96 columns are left over
        let mut editor = editor("abc", 200, 3);
        let frame = press(&mut editor, "l");

        let col = |col| {
            frame
                .get(CellPosition::new(col, 0))
                .grapheme
                .as_str_sanitize()
        };
        assert_eq!(col(47), " ", "blank left of the gutter");
        assert_eq!(
            col(52),
            "a",
            "the text starts after 48 columns and the gutter"
        );
        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(53, 0)),
            "the cursor moved to the b, in the centered text"
        );
    }

    /// The editor with the file `name` open, and the outputs that came of opening it.
    fn opened(name: &str, text: &str, cols: u16) -> (Editor, Vec<Output>) {
        let mut editor = Editor::new(Area::new(cols, 3 + STATUS_ROWS), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let file = Input::File {
            path: file_path(name),
            name: Path::new("/").join(name).into(),
            bytes: text.as_bytes().into(),
            line: None,
        };
        let outputs = exchange(&mut editor, file);
        (editor, outputs)
    }

    fn language_asked(outputs: &[Output]) -> Vec<(String, String)> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Language { tag, path } => {
                    Some((tag.as_str().to_owned(), path.display().to_string()))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_file_of_a_language_asks_the_frontend_about_it_once() {
        let (mut editor, outputs) = opened("/src/a.rs", "fn a() {}", 200);

        assert_eq!(
            language_asked(&outputs),
            [("rust".to_owned(), "/src/a.rs".to_owned())],
            "the language comes from the ending, and the file it is asked for goes with it"
        );
        let again = exchange(
            &mut editor,
            Input::File {
                path: file_path("src/b.rs"),
                name: Path::new("/").join("src/b.rs").into(),
                bytes: b"fn b() {}".as_slice().into(),
                line: None,
            },
        );
        assert!(
            language_asked(&again).is_empty(),
            "a second file asks nothing new until answered"
        );
    }

    #[test]
    fn a_file_no_ending_names_asks_nothing() {
        let (_, outputs) = opened("notes.txt", "text", 200);

        assert!(language_asked(&outputs).is_empty(), "it is plain text");
    }

    #[test]
    fn the_answer_for_a_language_sets_the_width_the_text_is_centered_at() {
        let (mut editor, _) = opened("a.rs", "abc", 200);
        let col_of_a = |frame: &Frame| {
            (0..200)
                .find(|&col| {
                    frame
                        .get(CellPosition::new(col, 0))
                        .grapheme
                        .as_str_sanitize()
                        == "a"
                })
                .unwrap()
        };
        let before = last_frame(exchange(
            &mut editor,
            Input::Resize(Area::new(200, 3 + STATUS_ROWS)),
        ));
        assert_eq!(col_of_a(&before), 52, "100 columns of text by default");

        let after = last_frame(exchange(
            &mut editor,
            Input::Language {
                tag: LanguageTag::new("rust"),
                grammar: None,
                settings: LanguageSettings {
                    max_width: Some(40),
                    tab_width: None,
                },
            },
        ));

        assert_eq!(
            col_of_a(&after),
            82,
            "40 columns of text are centered in 200"
        );
    }

    #[test]
    fn the_answer_for_a_language_sets_the_tab_width() {
        let (mut editor, _) = opened("a.rs", "\tx", 200);
        let col_of_x = |frame: &Frame| {
            (0..200)
                .find(|&col| {
                    frame
                        .get(CellPosition::new(col, 0))
                        .grapheme
                        .as_str_sanitize()
                        == "x"
                })
                .unwrap()
        };
        let default = last_frame(exchange(
            &mut editor,
            Input::Resize(Area::new(200, 3 + STATUS_ROWS)),
        ));

        let narrow = last_frame(exchange(
            &mut editor,
            Input::Language {
                tag: LanguageTag::new("rust"),
                grammar: None,
                settings: LanguageSettings {
                    max_width: None,
                    tab_width: NonZeroUsize::new(2),
                },
            },
        ));

        assert_eq!(
            col_of_x(&default) - col_of_x(&narrow),
            2,
            "a tab of 2 instead of 4"
        );
    }

    #[test]
    fn a_file_of_another_language_goes_back_to_the_default_widths() {
        let (mut editor, _) = opened("a.rs", "abc", 200);
        exchange(
            &mut editor,
            Input::Language {
                tag: LanguageTag::new("rust"),
                grammar: None,
                settings: LanguageSettings {
                    max_width: Some(40),
                    tab_width: None,
                },
            },
        );

        let frame = last_frame(exchange(
            &mut editor,
            Input::File {
                path: file_path("b.txt"),
                name: Path::new("/").join("b.txt").into(),
                bytes: b"abc".as_slice().into(),
                line: None,
            },
        ));

        let col = (0..200)
            .find(|&col| {
                frame
                    .get(CellPosition::new(col, 0))
                    .grapheme
                    .as_str_sanitize()
                    == "a"
            })
            .unwrap();
        assert_eq!(col, 52, "plain text is 100 columns wide again");
    }

    #[test]
    fn a_new_config_forgets_what_a_language_said_and_asks_again() {
        let (mut editor, _) = opened("a.rs", "abc", 200);
        exchange(
            &mut editor,
            Input::Language {
                tag: LanguageTag::new("rust"),
                grammar: None,
                settings: LanguageSettings::default(),
            },
        );

        let outputs = exchange(&mut editor, Input::Config(Box::default()));

        assert_eq!(
            language_asked(&outputs).len(),
            1,
            "the answer came from the old config"
        );
    }

    #[test]
    fn a_terminal_with_no_size_has_no_cursor() {
        for (cols, rows) in [(0, 0), (20, 0), (0, 5)] {
            let mut editor = editor("one\ntwo", cols, rows);
            let frame = press(&mut editor, "JK");
            assert_eq!(frame.cursor(), None, "nowhere to show it, {cols}x{rows}");
        }
    }

    #[test]
    fn resizing_to_no_size_and_back_restores_the_cursor() {
        let mut editor = editor("abc", 20, 3);
        let empty = last_frame(exchange(&mut editor, Input::Resize(Area::new(0, 0))));
        assert_eq!(empty.cursor(), None, "nowhere to show it");

        let restored = last_frame(exchange(
            &mut editor,
            Input::Resize(Area::new(20, 3 + STATUS_ROWS)),
        ));
        assert_eq!(
            restored.cursor(),
            Some(CellPosition::new(GUTTER, 0)),
            "back on the first grapheme"
        );
    }

    /// Applies `input` and returns the frames it sent, the way a frontend sees them.
    fn send(editor: &mut Editor, input: Input) -> Vec<Frame> {
        editor.apply(input);
        editor
            .drain_outputs()
            .filter_map(|output| match output {
                Output::Frame(frame) => Some(frame),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn keys_in_frame_out() {
        let mut editor = Editor::new(Area::new(20, 3), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let file = Input::File {
            path: file_path("a.txt"),
            name: Path::new("/").join("a.txt").into(),
            bytes: b"abc".as_slice().into(),
            line: None,
        };
        let opened = send(&mut editor, file);
        assert_eq!(
            row_text(&opened[0], 0),
            "abc",
            "the file shows once it arrives"
        );
        send(
            &mut editor,
            Input::Drawn(opened.into_iter().next().unwrap()),
        );

        send(&mut editor, Input::Key(Key::new(KeyCode::Char('i'))));
        let typed = send(&mut editor, Input::Key(Key::new(KeyCode::Char('x'))));
        assert_eq!(
            row_text(typed.last().unwrap(), 0),
            "xabc",
            "typed in front of the cursor"
        );
    }

    #[test]
    fn highlights_reach_the_frame_once_the_grammar_loads() {
        let mut editor = Editor::new(Area::new(20, 3), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let file = Input::File {
            path: file_path("a.rs"),
            name: Path::new("/").join("a.rs").into(),
            bytes: b"fn main() {}".as_slice().into(),
            line: None,
        };
        let plain = send(&mut editor, file);
        assert_eq!(
            probe::content(plain[0].get(CellPosition::new(GUTTER, 0))),
            Content::Plain,
            "no colors until the grammar is there"
        );

        let loaded = send(&mut editor, rust_language());

        let content = |col: u16| probe::content(loaded[0].get(CellPosition::new(GUTTER + col, 0)));
        assert_eq!(content(0), Content::Text(Highlight::Keyword), "the f of fn");
        assert_eq!(
            content(3),
            Content::Text(Highlight::Function),
            "the m of main"
        );
    }

    fn rust_file() -> Input {
        Input::File {
            path: file_path("a.rs"),
            name: Path::new("/").join("a.rs").into(),
            bytes: b"fn main() {}".as_slice().into(),
            line: None,
        }
    }

    #[test]
    fn the_grammar_is_asked_for_once() {
        let mut editor = Editor::new(Area::new(20, 3), &still()).expect("the wasm engine starts");
        editor.apply(rust_file());
        for c in ['i', 'x', 'y'] {
            editor.apply(Input::Key(Key::new(KeyCode::Char(c))));
        }

        let requests = editor
            .drain_outputs()
            .filter(|output| matches!(output, Output::Language { .. }))
            .count();

        assert_eq!(
            requests, 1,
            "typing while the grammar is on its way doesn't ask again"
        );
    }

    #[test]
    fn a_grammar_that_fails_to_load_leaves_the_text_plain() {
        let mut editor = Editor::new(Area::new(100, 3), &still()).expect("the wasm engine starts");
        let opened = send(&mut editor, rust_file());
        send(
            &mut editor,
            Input::Drawn(opened.into_iter().next().unwrap()),
        );

        let frames = send(
            &mut editor,
            Input::Language {
                tag: LanguageTag::new("rust"),
                grammar: Some(GrammarFiles {
                    wasm: b"not wasm".as_slice().into(),
                    highlights: b"".as_slice().into(),
                    injections: Box::default(),
                    overlays: Box::default(),
                }),
                settings: LanguageSettings::default(),
            },
        );

        assert!(
            row_text(&frames[0], 0).starts_with("fn main() {}"),
            "the text is still there"
        );
        assert_eq!(
            probe::content(frames[0].get(CellPosition::new(GUTTER, 0))),
            Content::Plain,
            "without a grammar it is plain text"
        );
        assert!(
            editor
                .message()
                .is_some_and(|message| message.starts_with("syntax failed")),
            "and the user is told why"
        );
        send(
            &mut editor,
            Input::Drawn(frames.into_iter().next().unwrap()),
        );
        send(&mut editor, Input::Key(Key::new(KeyCode::Char('i'))));
        let typed = send(&mut editor, Input::Key(Key::new(KeyCode::Char('x'))));
        assert!(
            row_text(typed.last().unwrap(), 0).starts_with("xfn main() {}"),
            "the editor keeps taking input"
        );
    }

    fn rust_language() -> Input {
        let (wasm, highlights) =
            grammar::rust_grammar().expect("the grammar of the tests is built");
        Input::Language {
            tag: LanguageTag::new("rust"),
            grammar: Some(GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: Box::default(),
                overlays: Box::default(),
            }),
            settings: LanguageSettings::default(),
        }
    }

    /// Markdown as the default config has it: the block grammar, and the inline grammar over
    /// the `inline` nodes of it.
    fn markdown_language() -> Input {
        let (wasm, highlights) =
            grammar::grammar("markdown").expect("the grammar of the tests is built");
        let (inline_wasm, inline_highlights) =
            grammar::grammar("markdown_inline").expect("the grammar of the tests is built");
        Input::Language {
            tag: LanguageTag::new("markdown"),
            grammar: Some(GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: grammar::injections("markdown")
                    .expect("the grammar of the tests is built")
                    .into(),
                overlays: Box::new([OverlayFiles {
                    tag: LanguageTag::new("markdown_inline"),
                    wasm: inline_wasm.into(),
                    highlights: inline_highlights.into(),
                    on: Box::new([Box::from("inline"), Box::from("pipe_table_cell")]),
                }]),
            }),
            settings: LanguageSettings::default(),
        }
    }

    /// The answer of the frontend to `Output::Grammar` for Rust, as the grammar of a file is.
    fn rust_grammar_answer() -> Input {
        let (wasm, highlights) =
            grammar::rust_grammar().expect("the grammar of the tests is built");
        Input::Grammar {
            tag: LanguageTag::new("rust"),
            grammar: Some(GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: Box::default(),
                overlays: Box::default(),
            }),
        }
    }

    /// The grammars the editor asked the frontend for in `outputs`.
    fn grammars_asked(outputs: &[Output]) -> Vec<String> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Grammar { tag } => Some(tag.as_str().to_owned()),
                _ => None,
            })
            .collect()
    }

    /// An editor that shows the Markdown text `text` with the grammars of Markdown loaded, and
    /// what it asked for since.
    fn markdown_with(text: &str) -> (Editor, Vec<Output>) {
        let mut editor = Editor::new(Area::new(40, 8), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        editor.apply(Input::File {
            path: file_path("a.md"),
            name: Path::new("/").join("a.md").into(),
            bytes: text.as_bytes().into(),
            line: None,
        });
        editor.apply(markdown_language());
        let outputs = editor.drain_outputs().collect();
        (editor, outputs)
    }

    /// The content of the cells of row `row` of the last frame the editor made, from the first
    /// column of the text.
    fn row_of(editor: &mut Editor, row: u16) -> Vec<Content> {
        let frame = editor.frame();
        (0..30)
            .map(|col| probe::content(frame.get(CellPosition::new(GUTTER + col, row))))
            .collect()
    }

    #[test]
    fn a_fenced_block_is_colored_as_the_language_it_names_once_its_grammar_arrives() {
        let (mut editor, outputs) = markdown_with("```rust\nfn a() {}\n```\n");
        assert_eq!(
            grammars_asked(&outputs),
            ["rust"],
            "the block names a language, and the grammar of it is asked for"
        );
        assert_eq!(
            row_of(&mut editor, 1)[0],
            Content::Text(Highlight::Raw),
            "until it arrives the block is raw text"
        );

        editor.apply(rust_grammar_answer());

        let row = row_of(&mut editor, 1);
        assert_eq!(row[0], Content::Text(Highlight::Keyword), "the f of fn");
        assert_eq!(row[3], Content::Text(Highlight::Function), "the a of a()");
    }

    #[test]
    fn a_language_that_is_loaded_already_is_not_asked_for() {
        let mut editor = Editor::new(Area::new(40, 8), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        editor.apply(Input::File {
            path: file_path("a.md"),
            name: Path::new("/").join("a.md").into(),
            bytes: "```rust\nfn a() {}\n```\n".as_bytes().into(),
            line: None,
        });
        editor.apply(rust_language());
        editor.drain_outputs().for_each(drop);

        editor.apply(markdown_language());

        assert_eq!(
            grammars_asked(&editor.drain_outputs().collect::<Vec<_>>()),
            Vec::<String>::new(),
            "the loader has Rust, so there is nothing to ask for"
        );
        assert_eq!(row_of(&mut editor, 1)[0], Content::Text(Highlight::Keyword));
    }

    #[test]
    fn a_fence_can_name_a_language_by_one_of_its_names() {
        let (_, outputs) = markdown_with("```rs\nfn a() {}\n```\n");

        assert_eq!(grammars_asked(&outputs), ["rust"], "rs is a name of rust");
    }

    #[test]
    fn a_fence_that_names_no_language_asks_for_nothing_and_stays_raw() {
        let (mut editor, outputs) = markdown_with("```klingon\nfn a() {}\n```\n");

        assert_eq!(grammars_asked(&outputs), Vec::<String>::new());
        assert_eq!(row_of(&mut editor, 1)[0], Content::Text(Highlight::Raw));
    }

    /// How many cells of the screen are colored as a keyword.
    fn keywords(editor: &mut Editor) -> usize {
        let frame = editor.frame();
        let is_keyword = |cell| probe::content(cell) == Content::Text(Highlight::Keyword);
        frame.iter().filter(|(_, cell)| is_keyword(cell)).count()
    }

    #[test]
    fn the_docs_of_a_server_are_highlighted_as_markdown_and_their_fenced_code_as_its_language() {
        let mut editor = Editor::new(Area::new(60, 12), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        editor.apply(Input::File {
            path: file_path("a.txt"),
            name: Path::new("/").join("a.txt").into(),
            bytes: b"one two".as_slice().into(),
            line: None,
        });
        editor.apply(Input::Action(
            Action::parse(Scope::Scratch, "hover").unwrap(),
        ));
        let id = editor
            .drain_outputs()
            .find_map(|output| match output {
                Output::Hover { id, .. } => Some(id),
                _ => None,
            })
            .expect("it asks");
        let text = "```rust\nfn a() {}\n```".into();
        editor.apply(Input::Hover {
            id,
            answer: HoverAnswer::Docs {
                text,
                is_markdown: true,
            },
        });
        assert_eq!(
            keywords(&mut editor),
            0,
            "plain until the grammars are there"
        );

        editor.apply(markdown_language());
        let outputs: Vec<_> = editor.drain_outputs().collect();
        assert_eq!(grammars_asked(&outputs), ["rust"], "what the fence names");
        editor.apply(rust_grammar_answer());

        assert_eq!(
            keywords(&mut editor),
            2,
            "the `fn` of the code in the fence"
        );
    }

    #[test]
    fn a_broken_fenced_grammar_is_not_asked_for_again() {
        let (mut editor, outputs) = markdown_with("```rust\nfn a() {}\n```\n");
        assert_eq!(grammars_asked(&outputs), ["rust"]);

        editor.apply(Input::Grammar {
            tag: LanguageTag::new("rust"),
            grammar: Some(GrammarFiles {
                wasm: b"not wasm".as_slice().into(),
                highlights: Box::default(),
                injections: Box::default(),
                overlays: Box::default(),
            }),
        });
        let after: Vec<_> = editor.drain_outputs().collect();

        assert_eq!(
            grammars_asked(&after),
            Vec::<String>::new(),
            "a grammar that failed to load is marked unavailable and not requested again"
        );
    }

    #[test]
    fn a_language_that_failed_to_load_is_not_asked_for_again_in_a_fence() {
        let mut editor = Editor::new(Area::new(40, 8), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        editor.apply(Input::File {
            path: file_path("a.md"),
            name: Path::new("/").join("a.md").into(),
            bytes: "```rust\nfn a() {}\n```\n".as_bytes().into(),
            line: None,
        });
        editor.apply(Input::Language {
            tag: LanguageTag::new("rust"),
            grammar: None,
            settings: LanguageSettings::default(),
        });
        editor.drain_outputs().for_each(drop);

        editor.apply(markdown_language());
        let after: Vec<_> = editor.drain_outputs().collect();

        assert_eq!(
            grammars_asked(&after),
            Vec::<String>::new(),
            "a language with no grammar is already known unavailable"
        );
    }

    #[test]
    fn the_inline_grammar_is_no_language_to_ask_for() {
        let (_, outputs) = markdown_with("some *text* and a [link](x)\n");

        assert_eq!(
            grammars_asked(&outputs),
            Vec::<String>::new(),
            "the injections of Markdown name markdown_inline, which only overlays it"
        );
    }

    #[test]
    fn a_language_is_asked_for_once_even_by_two_names_and_not_again_when_there_is_none() {
        let (mut editor, outputs) =
            markdown_with("```rust\nfn a() {}\n```\n\n```rs\nfn b() {}\n```\n");
        assert_eq!(
            grammars_asked(&outputs),
            ["rust"],
            "rust and rs are one language, which is asked for once"
        );
        editor.apply(Input::Grammar {
            tag: LanguageTag::new("rust"),
            grammar: None,
        });
        editor.apply(Input::Key(Key::new(KeyCode::Char('i'))));
        editor.apply(Input::Key(Key::new(KeyCode::Char('x'))));

        assert_eq!(
            grammars_asked(&editor.drain_outputs().collect::<Vec<_>>()),
            Vec::<String>::new(),
            "it said there is none, so it isn't asked again, by the answer or by the keys after"
        );
        assert_eq!(row_of(&mut editor, 1)[1], Content::Text(Highlight::Raw));
    }

    /// What the cells of row `row` of the text of `a.md` are, from the first column of the text,
    /// once the grammars are loaded.
    fn markdown_row(text: &str, row: u16) -> Vec<Content> {
        let mut editor = Editor::new(Area::new(40, 6), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        send(
            &mut editor,
            Input::File {
                path: file_path("a.md"),
                name: Path::new("/").join("a.md").into(),
                bytes: text.as_bytes().into(),
                line: None,
            },
        );
        let loaded = send(&mut editor, markdown_language());
        (0..30)
            .map(|col| probe::content(loaded[0].get(CellPosition::new(GUTTER + col, row))))
            .collect()
    }

    #[test]
    fn the_inline_parts_of_markdown_are_colored_by_the_inline_grammar() {
        let row = markdown_row("some *text* and **bold**\n", 0);

        assert_eq!(row[5], Content::Text(Highlight::Punctuation), "the first *");
        assert_eq!(row[6], Content::Text(Highlight::Emphasis), "the t of text");
        assert_eq!(row[18], Content::Text(Highlight::Strong), "the b of bold");
        assert_eq!(row[0], Content::Plain, "the words around them stay plain");
    }

    #[test]
    fn a_heading_has_the_colors_of_both_grammars() {
        let row = markdown_row("# a *b*\n", 0);

        assert_eq!(
            row[2],
            Content::Text(Highlight::Heading),
            "the a, from the block grammar"
        );
        assert_eq!(
            row[5],
            Content::Text(Highlight::Emphasis),
            "the b, from the inline grammar, over the heading's"
        );
    }

    #[test]
    fn the_text_of_a_code_block_is_not_inline_markdown() {
        let row = markdown_row("```\n*not*\n```\n", 1);

        assert_eq!(
            row[1],
            Content::Text(Highlight::Raw),
            "the n of not is raw text, and no emphasis"
        );
    }

    #[test]
    fn an_emphasis_does_not_reach_from_one_paragraph_into_the_next() {
        let row = markdown_row("a *b\n\nc* d\n", 0);
        let next = markdown_row("a *b\n\nc* d\n", 2);

        assert_eq!(
            row[3],
            Content::Plain,
            "the b is no emphasis, as nothing closes it"
        );
        assert_eq!(
            next[0],
            Content::Plain,
            "nor is the c, as nothing opened it"
        );
    }

    #[test]
    fn the_cells_of_a_table_are_inline_markdown() {
        let row = markdown_row("| a | *b* |\n| - | - |\n| c | d |\n", 0);

        assert_eq!(
            row[7],
            Content::Text(Highlight::Emphasis),
            "the b in the second cell"
        );
    }

    #[test]
    fn a_quote_marker_is_not_part_of_the_inline_text() {
        let row = markdown_row("> a\n> *b*\n", 1);

        assert_eq!(
            row[3],
            Content::Text(Highlight::Emphasis),
            "the b, on the second line of the quote"
        );
    }

    #[test]
    fn a_second_file_of_a_loaded_language_is_highlighted_without_asking_again() {
        let mut editor = Editor::new(Area::new(20, 3), &still()).expect("the wasm engine starts");
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        exchange(&mut editor, rust_file());
        exchange(&mut editor, rust_language());

        let second = Input::File {
            path: file_path("b.rs"),
            name: Path::new("/").join("b.rs").into(),
            bytes: b"fn other() {}".as_slice().into(),
            line: None,
        };
        let outputs = exchange(&mut editor, second);

        assert!(
            !outputs
                .iter()
                .any(|output| matches!(output, Output::Language { .. })),
            "the grammar is already here, nobody needs to send it again"
        );
        let frame = outputs
            .into_iter()
            .find_map(|output| match output {
                Output::Frame(frame) => Some(frame),
                _ => None,
            })
            .expect("a frame is drawn for the new file");
        assert_eq!(
            probe::content(frame.get(CellPosition::new(GUTTER, 0))),
            Content::Text(Highlight::Keyword),
            "the fn of the second file"
        );
    }

    #[test]
    fn open_test_overlay_opens_two_windows_that_take_the_keys_until_escape() {
        let mut editor = editor("abc", 100, 20);

        let frame = send(
            &mut editor,
            Input::Action(Action::Editor(EditorAction::OpenTestOverlay)),
        )
        .pop()
        .expect("a frame is drawn");
        let window_row = (0..21)
            .map(|row| row_text(&frame, row))
            .find(|row| row.contains("left window"))
            .expect("the left window is drawn");
        assert!(
            window_row.contains("right window"),
            "the right window is next to it: {window_row}"
        );

        let outputs: Vec<Output> = "ihello"
            .chars()
            .flat_map(|c| exchange(&mut editor, key_input(c)))
            .collect();
        assert!(
            outputs.is_empty(),
            "no key reaches the text, so there is nothing to draw: {outputs:?}"
        );
        assert_eq!(editor.mode(), Mode::Normal, "and not to the editor's mode");

        let frame = press(&mut editor, "\u{1b}");
        assert_eq!(row_text(&frame, 0), "abc", "the editor is back as it was");
        assert!(
            (0..21).all(|row| !row_text(&frame, row).contains("window")),
            "and the windows are gone"
        );
        let frame = press(&mut editor, "l");
        assert!(frame.cursor().is_some(), "the editor takes keys again");
    }

    /// Everything on the last row of `frame`, the status bar's, without the trailing blanks.
    fn bottom_row(frame: &Frame) -> String {
        let last = frame.area().rows - 1;
        let text: String = frame
            .row(last)
            .iter()
            .map(|cell| cell.grapheme.as_str_sanitize())
            .collect();
        text.trim_end().to_owned()
    }

    /// What is typed in the command line of `frame`, none when it isn't there.
    fn typed_command(frame: &Frame) -> Option<String> {
        (0..frame.area().rows).find_map(|row| {
            let text: String = frame
                .row(row)
                .iter()
                .map(|cell| cell.grapheme.as_str_sanitize())
                .collect();
            let (_, after) = text.split_once("│: ")?;
            Some(after.split('│').next()?.trim_end().to_owned())
        })
    }

    #[test]
    fn a_window_rises_from_under_the_screen_and_the_keys_go_to_it_at_once() {
        let mut editor = editor_with(&Config::default(), "abc", 100, 20);

        let outputs = exchange(&mut editor, key_input(':'));
        let wake = outputs.iter().find_map(|output| match output {
            Output::Wake(at) => Some(*at),
            _ => None,
        });
        assert!(wake.is_some(), "it asks for the time of the next step");
        assert_eq!(
            typed_command(&last_frame(outputs)),
            None,
            "it is under the screen"
        );

        let frame = press(&mut editor, "w");
        assert_eq!(typed_command(&frame), None, "no time has passed");
        assert_eq!(row_text(&frame, 0), "abc", "and the key is not the text's");

        let frame = frame_at(&mut editor, Duration::from_secs(10));
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("w"),
            "it has risen, and the key was the window's"
        );
    }

    #[test]
    fn a_window_that_closes_is_seen_going_down_though_the_keys_are_the_editors_at_once() {
        let mut editor = editor_with(&Config::default(), "abc", 100, 20);
        press(&mut editor, ":w");
        let frame = frame_at(&mut editor, Duration::from_secs(10));
        assert_eq!(typed_command(&frame).as_deref(), Some("w"));

        let frame = press(&mut editor, "\u{1b}\u{1b}");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("w"),
            "it is still there as it leaves"
        );
        assert_eq!(editor.mode(), Mode::Normal, "but the keys are the editor's");

        let frame = frame_at(&mut editor, Duration::from_secs(20));
        assert_eq!(typed_command(&frame), None, "it is gone");
    }

    #[test]
    fn a_command_runs_the_action_it_names_after_closing_the_command_line() {
        let mut editor = editor("abc", 100, 20);
        press(&mut editor, "l");

        let frame = press(&mut editor, ":");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some(""),
            "the command line floats over the editor, empty"
        );
        assert!(
            bottom_row(&frame).starts_with(" NOR "),
            "and leaves the status bar alone"
        );

        let frame = press(&mut editor, "left\n");
        assert_eq!(typed_command(&frame), None, "the command line is gone");
        assert_eq!(
            frame.cursor(),
            Some(CellPosition::new(frame.cursor().unwrap().col, 0)),
            "and the cursor is back in the text"
        );
    }

    #[test]
    fn a_command_moves_the_text_and_not_the_command_line() {
        let mut editor = editor("abc", 100, 20);
        let start = press(&mut editor, "l").cursor().unwrap();

        let frame = press(&mut editor, ":left\n");

        assert_eq!(
            frame.cursor().unwrap().col + 1,
            start.col,
            "the cursor of the text went one left"
        );
    }

    /// The row of `frame` that has `message` in the popup, at the right edge.
    fn popup_row(frame: &Frame, message: &str) -> Option<u16> {
        (0..frame.area().rows).find(|&row| {
            let text: String = frame
                .row(row)
                .iter()
                .map(|cell| cell.grapheme.as_str_sanitize())
                .collect();
            text.ends_with(&format!("│ {message} │"))
        })
    }

    /// An editor showing `abc` with a theme that leaves the cursor to the terminal.
    fn with_terminal_cursor() -> Editor {
        let mut editor = editor("abc", 100, 20);
        let theme = Theme {
            cursor_drawn_by: CursorDrawnBy::Terminal,
            ..probe::theme()
        };
        exchange(&mut editor, Input::Theme(Box::new(theme)));
        editor
    }

    fn selected_at(frame: &Frame, offset: u16) -> Option<Mode> {
        probe::selected(frame.get(CellPosition::new(GUTTER + offset, 0)))
    }

    #[test]
    fn the_cell_under_the_terminals_cursor_has_no_selection_color() {
        let mut editor = with_terminal_cursor();

        let frame = press(&mut editor, "l");

        assert_eq!(selected_at(&frame, 1), None);
    }

    #[test]
    fn a_selection_keeps_its_color_up_to_and_under_the_terminals_cursor() {
        let mut editor = with_terminal_cursor();

        let frame = press(&mut editor, "vll");

        assert_eq!(selected_at(&frame, 0), Some(Mode::Select));
        assert_eq!(selected_at(&frame, 1), Some(Mode::Select));
        assert_eq!(selected_at(&frame, 2), Some(Mode::Select), "the head");
    }

    #[test]
    fn a_box_without_the_terminals_cursor_keeps_the_selection_color_on_its_head() {
        let mut editor = with_terminal_cursor();

        let frame = press(&mut editor, ":");

        assert_eq!(selected_at(&frame, 0), Some(Mode::Normal));
    }

    #[test]
    fn a_message_pops_up_at_the_top_and_stays_until_its_time_is_up() {
        let mut editor = editor("abc", 100, 20);

        press(&mut editor, ":xyz\n");
        let frame = frame_at(&mut editor, Duration::from_secs(1));
        assert_eq!(popup_row(&frame, "unknown action `xyz`"), Some(1));
        assert!(
            bottom_row(&frame).starts_with(" NOR "),
            "the row is as it was"
        );
        let frame = press(&mut editor, "l");
        assert_eq!(
            popup_row(&frame, "unknown action `xyz`"),
            Some(1),
            "a key doesn't hide it"
        );

        frame_at(&mut editor, Duration::from_secs(8));
        let frame = frame_at(&mut editor, Duration::from_secs(9));
        assert_eq!(popup_row(&frame, "unknown action `xyz`"), None);
        assert_eq!(editor.messages().count(), 1, "it stays in the history");
    }

    #[test]
    fn the_config_says_how_borders_are_drawn() {
        for (name, corner) in [
            ("rounded", "╭"),
            ("square", "┌"),
            ("double", "╔"),
            ("thick", "┏"),
        ] {
            let config = Config::parse(&format!("border = \"{name}\"\n{NO_SLIDE}")).unwrap();
            let mut editor = Editor::new(Area::new(40, 10), &config).unwrap();
            exchange(&mut editor, Input::Theme(Box::new(probe::theme())));

            let frame = press(&mut editor, ":");

            let drawn = frame
                .iter()
                .any(|(_, cell)| cell.grapheme.as_str_sanitize() == corner);
            assert!(drawn, "{name}");
        }
    }

    #[test]
    fn a_message_is_drawn_over_an_open_overlay() {
        let mut editor = editor("abc", 20, 5);
        press(&mut editor, ":");

        let failure = Failure::Config {
            reason: "x".repeat(40).into(),
        };
        exchange(&mut editor, Input::Message(Message::Failed(failure)));
        let frame = frame_at(&mut editor, Duration::from_secs(1));

        assert_eq!(
            popup_row(&frame, &"x".repeat(16)),
            Some(2),
            "wrapped, over the command line"
        );
    }

    #[test]
    fn an_overlay_opened_later_goes_under_a_message_and_still_gets_the_keys() {
        let mut editor = editor("abc", 100, 20);
        press(&mut editor, ":xyz\n");
        frame_at(&mut editor, Duration::from_secs(1));

        let frame = press(&mut editor, ":a");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("a"),
            "the message lets the keys through to the command line"
        );
        assert_eq!(popup_row(&frame, "unknown action `xyz`"), Some(1));

        let frame = press(&mut editor, "\u{1b}\u{1b}");
        assert_eq!(typed_command(&frame), None, "escape closed the window");
        assert_eq!(
            popup_row(&frame, "unknown action `xyz`"),
            Some(1),
            "and not the message"
        );
    }

    #[test]
    fn the_command_line_opens_in_insert_mode_and_escape_closes_it_from_normal_mode() {
        let mut editor = editor("abc", 100, 20);

        let frame = press(&mut editor, ":a");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("a"),
            "it types at once"
        );

        let frame = press(&mut editor, "\u{1b}o");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("a"),
            "o opens no second line"
        );

        let frame = press(&mut editor, "\u{1b}");
        assert_eq!(
            typed_command(&frame).as_deref(),
            Some("a"),
            "esc in insert mode only leaves it"
        );
        let frame = press(&mut editor, "\u{1b}");
        assert_eq!(typed_command(&frame), None, "esc in normal mode closes it");
    }

    #[test]
    fn the_command_line_keeps_its_box_in_a_small_terminal() {
        let mut editor = editor("abc", 12, 3);

        let frame = press(&mut editor, ":ab");

        assert!(
            frame.cursor().is_some(),
            "the cursor is in the box, whatever room there is"
        );
    }

    #[test]
    fn a_save_that_has_nowhere_to_go_is_told_and_the_editor_goes_on() {
        let mut editor = Editor::new(Area::new(80, 4), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));

        press(&mut editor, ":w\n");
        let frame = frame_at(&mut editor, Duration::from_secs(1));

        let said = "the file shown has no path to save to";
        let row = popup_row(&frame, said).expect("it pops up");
        assert_eq!(
            probe::content(frame.get(CellPosition::new(frame.area().cols - 3, row))),
            Content::Error,
            "in the style of an error"
        );
        assert_eq!(
            probe::content(frame.get(CellPosition::new(frame.area().cols - 1, row))),
            Content::Error,
            "and so is its outline"
        );
        let frame = press(&mut editor, "ia");
        assert!(
            row_text(&frame, 0).starts_with("a "),
            "and the editor takes keys"
        );
    }

    #[test]
    fn what_the_frontend_failed_at_is_said_with_its_reason() {
        let mut editor = Editor::new(Area::new(80, 4), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let failures = [
            (
                Failure::Read {
                    path: Path::new("a.txt").into(),
                    reason: "no such file".into(),
                },
                "failed to read a.txt: no such file",
            ),
            (
                Failure::Write {
                    path: Path::new("b.txt").into(),
                    reason: "disk full".into(),
                },
                "failed to write b.txt: disk full",
            ),
        ];

        for ((failure, said), second) in failures.into_iter().zip(1..) {
            exchange(&mut editor, Input::Message(Message::Failed(failure)));
            let frame = frame_at(&mut editor, Duration::from_secs(second));

            assert!(popup_row(&frame, said).is_some(), "{said}");
            assert_eq!(editor.message(), Some(said));
        }
    }

    #[test]
    fn a_grammar_that_never_comes_may_be_asked_for_again() {
        let mut editor = Editor::new(Area::new(40, 4), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let asks = |outputs: Vec<Output>| {
            outputs
                .iter()
                .filter(|output| matches!(output, Output::Language { .. }))
                .count()
        };
        assert_eq!(asks(exchange(&mut editor, rust_file())), 1, "asked once");
        assert_eq!(
            asks(exchange(&mut editor, rust_file_named("b.rs"))),
            0,
            "and not again while it is awaited"
        );

        let outputs = exchange(
            &mut editor,
            Input::Message(Message::Failed(Failure::Language {
                tag: LanguageTag::new("rust"),
                reason: "not found".into(),
            })),
        );
        assert_eq!(asks(outputs), 0);
        assert_eq!(editor.message(), Some("no grammar for rust: not found"));

        assert_eq!(
            asks(exchange(&mut editor, rust_file_named("c.rs"))),
            1,
            "it isn't awaited any more, so a new file asks"
        );
    }

    fn rust_file_named(name: &str) -> Input {
        Input::File {
            path: file_path(name),
            name: Path::new("/").join(name).into(),
            bytes: b"fn main() {}".as_slice().into(),
            line: None,
        }
    }
}

/// The search overlay, with a fake frontend that answers from a list of files.
#[cfg(test)]
mod search {
    use super::*;

    const FILES: [&str; 3] = ["src/main.rs", "src/lib.rs", "README.md"];

    /// Presses `keys` and returns everything the editor sent, frames included.
    fn keys(editor: &mut Editor, keys: &str) -> Vec<Output> {
        let mut all = vec![];
        for c in keys.chars() {
            let code = match c {
                '\u{1b}' => KeyCode::Esc,
                '\n' => KeyCode::Enter,
                _ => KeyCode::Char(c),
            };
            all.extend(exchange(editor, Input::Key(Key::new(code))));
        }
        all
    }

    /// The searches in `outputs`, as their id and query.
    fn asked(outputs: &[Output]) -> Vec<(u64, String)> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Search { id, query, .. } => Some((*id, query.to_string())),
                _ => None,
            })
            .collect()
    }

    /// The files `outputs` asked to read.
    fn read(outputs: &[Output]) -> Vec<String> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Read { path, .. } => Some(path.display().to_string()),
                _ => None,
            })
            .collect()
    }

    /// What the frontend answers to a search: the files that hold the query.
    fn answer(editor: &mut Editor, id: u64, query: &str) -> Vec<Output> {
        let text: Vec<&str> = FILES
            .iter()
            .copied()
            .filter(|file| file.contains(query))
            .collect();
        exchange(
            editor,
            Input::SearchResults {
                id,
                text: text.join("\n").into(),
            },
        )
    }

    fn text(frame: &Frame) -> String {
        (0..frame.area().rows)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn opened() -> Editor {
        let mut editor = editor("abc", 100, 20);
        let outputs = keys(&mut editor, " f");
        assert_eq!(
            asked(&outputs),
            [(1, String::new())],
            "an empty query first"
        );
        answer(&mut editor, 1, "");
        editor
    }

    /// What the screen shows once the search has grown or shrunk to what was found.
    fn settled(editor: &mut Editor) -> Frame {
        frame_at(editor, Duration::from_secs(1))
    }

    #[test]
    fn the_search_grows_to_what_was_found_over_time() {
        let mut editor = editor("abc", 100, 20);
        keys(&mut editor, " f");
        let at_once = last_frame(answer(&mut editor, 1, ""));
        assert!(!text(&at_once).contains("src/main.rs"), "not at once");

        let shown = settled(&mut editor);

        assert!(text(&shown).contains("README.md"));
    }

    #[test]
    fn the_search_closes_over_the_results_there_were() {
        let mut editor = opened();
        settled(&mut editor);
        let outputs = keys(&mut editor, "z");
        let (id, query) = asked(&outputs).pop().unwrap();

        let at_once = last_frame(answer(&mut editor, id, &query));
        assert!(text(&at_once).contains("src/main.rs"), "still there");

        let closed = frame_at(&mut editor, Duration::from_secs(2));
        assert!(!text(&closed).contains("src/main.rs"));
    }

    #[test]
    fn enter_opens_nothing_while_the_search_closes_over_old_results() {
        let mut editor = opened();
        settled(&mut editor);
        let outputs = keys(&mut editor, "z");
        let (id, query) = asked(&outputs).pop().unwrap();
        answer(&mut editor, id, &query);

        let outputs = keys(&mut editor, "\n");

        assert_eq!(read(&outputs), Vec::<String>::new());
    }

    /// The files `outputs` asked to preview, as the number asked with and the path.
    fn previews(outputs: &[Output]) -> Vec<(u64, String)> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Preview { id, path } => Some((*id, path.display().to_string())),
                _ => None,
            })
            .collect()
    }

    fn read_as(editor: &mut Editor, id: u64, name: &str, text: &str) -> Vec<Output> {
        let file = PreviewFile::Text {
            path: file_path(name),
            text: text.into(),
        };
        exchange(editor, Input::Preview { id, file })
    }

    /// A search of `kind` on a screen with room for a preview, with `found` as its results, and
    /// the number the preview of the first result was asked for with.
    fn with_results(kind: SearchKind, found: &str) -> (Editor, u64) {
        with_results_in(&still(), kind, found)
    }

    /// As `with_results`, with `config`.
    fn with_results_in(config: &Config, kind: SearchKind, found: &str) -> (Editor, u64) {
        let mut editor = editor_with(config, "abc", 160, 30);
        let open = Action::Editor(EditorAction::OpenSearch(kind));
        exchange(&mut editor, Input::Action(open));
        let outputs = exchange(
            &mut editor,
            Input::SearchResults {
                id: 1,
                text: found.into(),
            },
        );
        let id = previews(&outputs).pop().expect("a preview is asked for").0;
        settled(&mut editor);
        (editor, id)
    }

    #[test]
    fn the_first_result_is_asked_for_as_a_preview() {
        let mut editor = editor("abc", 160, 30);
        keys(&mut editor, " f");

        let outputs = answer(&mut editor, 1, "");

        assert_eq!(previews(&outputs), [(2, "/src/main.rs".to_owned())]);
    }

    #[test]
    fn moving_down_the_results_asks_for_the_next_file() {
        let (mut editor, _) = with_results(SearchKind::Files, "one.txt\ntwo.txt");

        let outputs = keys(&mut editor, "\u{1b}j");

        let paths: Vec<_> = previews(&outputs)
            .into_iter()
            .map(|asked| asked.1)
            .collect();
        assert_eq!(paths, ["/two.txt"]);
    }

    #[test]
    fn another_line_of_the_same_file_is_not_asked_for_again() {
        let (mut editor, _) = with_results(SearchKind::Text, "one.txt:1:a\none.txt:2:b");

        let outputs = keys(&mut editor, "\u{1b}j");

        assert_eq!(previews(&outputs), []);
    }

    #[test]
    fn the_preview_is_beside_the_search_before_there_is_a_file_and_the_search_stays_put() {
        let mut editor = editor("abc", 160, 30);
        keys(&mut editor, " f");
        let empty = frame_at(&mut editor, Duration::from_secs(2));
        let outputs = answer(&mut editor, 1, "");
        let id = previews(&outputs).pop().unwrap().0;
        let found = frame_at(&mut editor, Duration::from_secs(3));

        let read = last_frame(read_as(&mut editor, id, "one.txt", "inside the file"));

        let first_corner = |frame: &Frame| {
            frame
                .row(2)
                .iter()
                .position(|cell| cell.grapheme.as_str_sanitize() == "╭")
        };
        let corners = |frame: &Frame| {
            (0..30)
                .flat_map(|row| frame.row(row).iter())
                .filter(|cell| cell.grapheme.as_str_sanitize() == "╭")
                .count()
        };
        assert_eq!(
            corners(&empty),
            2,
            "the box of the search and the box of the preview"
        );
        assert_eq!(
            first_corner(&found),
            first_corner(&empty),
            "the search is where it was"
        );
        assert_eq!(first_corner(&read), first_corner(&empty));
        assert!(
            text(&read).contains("inside the file"),
            "at once, with nothing to slide"
        );
    }

    #[test]
    fn a_file_that_takes_long_to_read_is_covered_with_a_spinner_until_it_comes() {
        // Not settled, which would be a second of waiting
        let mut editor = editor_with(&covering_after(50), "abc", 160, 30);
        let open = Action::Editor(EditorAction::OpenSearch(SearchKind::Files));
        exchange(&mut editor, Input::Action(open));
        let found = Input::SearchResults {
            id: 1,
            text: "one.txt".into(),
        };
        let outputs = exchange(&mut editor, found);
        let id = previews(&outputs).pop().expect("a preview is asked for").0;
        let ms = Duration::from_millis;

        let early = frame_at(&mut editor, ms(30));
        assert!(
            !text(&early).contains("Loading"),
            "not yet, so a quick file flashes nothing"
        );

        let late = frame_at(&mut editor, ms(100));
        assert!(text(&late).contains("Loading"), "after the delay");

        let read = last_frame(read_as(&mut editor, id, "one.txt", "inside the file"));
        assert!(
            !text(&read).contains("Loading"),
            "the file takes its place at once"
        );
        assert!(text(&read).contains("inside the file"));
    }

    #[test]
    fn with_no_delay_the_cover_is_up_as_soon_as_the_file_is_asked_for() {
        let mut editor = editor_with(&covering_after(0), "abc", 160, 30);
        let open = Action::Editor(EditorAction::OpenSearch(SearchKind::Files));
        exchange(&mut editor, Input::Action(open));
        let found = Input::SearchResults {
            id: 1,
            text: "one.txt".into(),
        };

        let asked = last_frame(exchange(&mut editor, found));

        assert!(text(&asked).contains("Loading"), "with no time passed");
    }

    #[test]
    fn with_no_delay_the_results_are_covered_from_the_key_until_they_come() {
        let mut editor = editor_with(&covering_after(0), "abc", 100, 30);
        let opened = last_frame(keys(&mut editor, " f"));
        assert!(text(&opened).contains("Loading"), "from the key");

        let found = Input::SearchResults {
            id: 1,
            text: "one.txt\ntwo.txt".into(),
        };
        exchange(&mut editor, found);
        let shown = frame_at(&mut editor, Duration::from_secs(1));

        assert!(text(&shown).contains("two.txt"), "they pop in");
        assert!(!text(&shown).contains("Loading"), "and the cover is gone");
    }

    #[test]
    fn with_no_delay_typing_covers_the_results_there_were_until_the_new_ones_come() {
        let mut editor = editor_with(&covering_after(0), "abc", 100, 30);
        keys(&mut editor, " f");
        let found = Input::SearchResults {
            id: 1,
            text: "one.txt\ntwo.txt".into(),
        };
        exchange(&mut editor, found);
        assert!(!text(&frame_at(&mut editor, Duration::from_secs(1))).contains("Loading"));

        let typed = last_frame(keys(&mut editor, "o"));

        assert!(text(&typed).contains("Loading"), "answered at once");
    }

    #[test]
    fn a_file_that_comes_before_the_delay_flashes_no_cover() {
        let mut editor = editor_with(&covering_after(50), "abc", 160, 30);
        let open = Action::Editor(EditorAction::OpenSearch(SearchKind::Files));
        exchange(&mut editor, Input::Action(open));
        let found = Input::SearchResults {
            id: 1,
            text: "one.txt".into(),
        };
        let id = previews(&exchange(&mut editor, found)).pop().unwrap().0;
        read_as(&mut editor, id, "one.txt", "inside the file");

        for at in (0..600).step_by(50) {
            let frame = frame_at(&mut editor, Duration::from_millis(at));
            assert!(!text(&frame).contains("Loading"), "at {at} ms");
        }
    }

    #[test]
    fn the_file_before_stays_in_sight_until_the_cover_is_due() {
        let (mut editor, first) =
            with_results_in(&covering_after(50), SearchKind::Files, "one.txt\ntwo.txt");
        read_as(&mut editor, first, "one.txt", "the first file");
        let ms = Duration::from_millis;
        let start = ms(1000);
        frame_at(&mut editor, start);
        let outputs = keys(&mut editor, "\u{1b}j");
        let second = previews(&outputs).pop().unwrap().0;

        let soon = text(&frame_at(&mut editor, start + ms(30)));
        assert!(soon.contains("the first file") && !soon.contains("Loading"));

        let covered = text(&frame_at(&mut editor, start + ms(100)));
        assert!(covered.contains("Loading") && !covered.contains("the first file"));

        let read = text(&last_frame(read_as(
            &mut editor,
            second,
            "two.txt",
            "the second file",
        )));
        assert!(read.contains("the second file") && !read.contains("Loading"));
    }

    #[test]
    fn the_preview_is_empty_again_when_nothing_is_found() {
        let (mut editor, id) = with_results(SearchKind::Files, "one.txt");
        read_as(&mut editor, id, "one.txt", "inside the file");
        frame_at(&mut editor, Duration::from_secs(2));
        let outputs = keys(&mut editor, "z");
        let (search, query) = asked(&outputs).pop().unwrap();

        answer(&mut editor, search, &query);

        let gone = frame_at(&mut editor, Duration::from_secs(3));
        assert!(!text(&gone).contains("inside the file"));
    }

    #[test]
    fn a_narrow_screen_shows_no_preview() {
        let mut editor = editor("abc", 100, 20);
        keys(&mut editor, " f");
        let outputs = answer(&mut editor, 1, "");
        let id = previews(&outputs).pop().unwrap().0;

        read_as(&mut editor, id, "src/main.rs", "inside the file");

        let shown = frame_at(&mut editor, Duration::from_secs(2));
        assert!(!text(&shown).contains("inside the file"));
    }

    #[test]
    fn an_answer_to_a_preview_that_was_replaced_is_dropped() {
        let (mut editor, first) = with_results(SearchKind::Files, "one.txt\ntwo.txt");
        let outputs = keys(&mut editor, "\u{1b}j");
        let second = previews(&outputs).pop().unwrap().0;
        read_as(&mut editor, second, "two.txt", "the second");

        read_as(&mut editor, first, "one.txt", "the first");

        let shown = text(&frame_at(&mut editor, Duration::from_secs(2)));
        assert!(shown.contains("the second") && !shown.contains("the first"));
    }

    #[test]
    fn a_text_result_is_previewed_at_its_line() {
        let (mut editor, id) = with_results(SearchKind::Text, "long.txt:150:row 150");
        let lines: Vec<String> = (1..=300).map(|line| format!("row {line}.")).collect();
        let long = lines.join("\n");

        read_as(&mut editor, id, "long.txt", &long);

        let shown = text(&frame_at(&mut editor, Duration::from_secs(2)));
        assert!(shown.contains("row 150."), "the line of the result");
        assert!(!shown.contains("row 1."), "and so not the start");
    }

    #[test]
    fn a_file_that_cannot_be_previewed_says_why() {
        let (mut editor, id) = with_results(SearchKind::Files, "a.bin");
        let file = PreviewFile::Unavailable {
            reason: "not a text file".into(),
        };

        exchange(&mut editor, Input::Preview { id, file });

        let shown = text(&frame_at(&mut editor, Duration::from_secs(2)));
        assert!(shown.contains("not a text file"));
    }

    #[test]
    fn an_open_file_is_previewed_with_its_unsaved_edits() {
        let mut editor = editor("on disk", 160, 30);
        keys(&mut editor, "iunsaved \u{1b} f");
        let outputs = exchange(
            &mut editor,
            Input::SearchResults {
                id: 1,
                text: "a.txt".into(),
            },
        );
        let id = previews(&outputs).pop().unwrap().0;
        settled(&mut editor);

        read_as(&mut editor, id, "a.txt", "stale text");

        let shown = text(&frame_at(&mut editor, Duration::from_secs(2)));
        assert!(
            shown.contains("unsaved on disk"),
            "the text as it is edited"
        );
        assert!(!shown.contains("stale text"), "not what the disk has");
    }

    #[test]
    fn a_preview_asks_for_the_language_of_its_file() {
        let (mut editor, id) = with_results(SearchKind::Files, "main.rs");

        let outputs = read_as(&mut editor, id, "main.rs", "fn main() {}");

        assert!(outputs.iter().any(|output| matches!(
            output,
            Output::Language { tag, .. } if tag.as_str() == "rust"
        )));
    }

    #[test]
    fn a_preview_that_is_never_drawn_leaves_the_editor_idle() {
        let mut editor = editor("abc", 100, 20);
        let open = Action::Editor(EditorAction::OpenSearch(SearchKind::Text));
        exchange(&mut editor, Input::Action(open));
        let found = Input::SearchResults {
            id: 1,
            text: "a.txt:1:x".into(),
        };
        let id = previews(&exchange(&mut editor, found)).pop().unwrap().0;
        read_as(&mut editor, id, "a.txt", "x");
        for seconds in 2..5 {
            exchange(&mut editor, Input::Tick(Duration::from_secs(seconds)));
        }

        let outputs = exchange(&mut editor, Input::Tick(Duration::from_secs(5)));

        assert!(
            !outputs
                .iter()
                .any(|output| matches!(output, Output::Frame(_))),
            "nothing on screen changed, so nothing is drawn"
        );
    }

    #[test]
    fn a_preview_is_highlighted_once_the_grammar_of_its_file_arrives() {
        let (mut editor, id) = with_results(SearchKind::Files, "main.rs");
        read_as(&mut editor, id, "main.rs", "fn main() {}");
        let keyword = |frame: &Frame| {
            let cells = (0..frame.area().rows).flat_map(|row| frame.row(row).windows(7));
            let mut found = cells.filter(|cells| {
                let text: String = cells.iter().map(|c| c.grapheme.as_str_sanitize()).collect();
                text == "fn main"
            });
            probe::content(&found.next().expect("the text is shown")[0])
        };
        let plain = frame_at(&mut editor, Duration::from_secs(2));
        assert_eq!(keyword(&plain), Content::Plain, "no grammar yet");

        let (wasm, highlights) =
            grammar::rust_grammar().expect("the grammar of the tests is built");
        let language = Input::Language {
            tag: LanguageTag::new("rust"),
            grammar: Some(GrammarFiles {
                wasm: wasm.into(),
                highlights: highlights.into(),
                injections: Box::default(),
                overlays: Box::default(),
            }),
            settings: LanguageSettings::default(),
        };
        let colored = last_frame(exchange(&mut editor, language));

        assert_eq!(keyword(&colored), Content::Text(Highlight::Keyword));
    }

    fn tab(editor: &mut Editor) -> Vec<Output> {
        exchange(editor, Input::Key(Key::new(KeyCode::Tab)))
    }

    /// Lines that say which file they are of and which line they are.
    fn numbered(name: &str) -> String {
        let lines: Vec<String> = (1..=300).map(|line| format!("{name} {line}.")).collect();
        lines.join("\n")
    }

    /// A search with two files found and the first, which is long, in the preview.
    fn with_a_preview() -> Editor {
        let (mut editor, id) = with_results(SearchKind::Files, "one.txt\ntwo.txt");
        read_as(&mut editor, id, "one.txt", &numbered("one"));
        frame_at(&mut editor, Duration::from_secs(2));
        editor
    }

    #[test]
    fn the_search_and_the_preview_are_as_tall_as_each_other_at_most() {
        let found: Vec<String> = (0..100).map(|file| format!("{file}.txt")).collect();
        let (mut editor, id) = with_results(SearchKind::Files, &found.join("\n"));
        read_as(&mut editor, id, "0.txt", "inside");

        let shown = text(&frame_at(&mut editor, Duration::from_secs(3)));

        let rows: Vec<&str> = shown.lines().collect();
        let tops: Vec<_> = (0..rows.len())
            .filter(|&row| rows[row].matches('╭').count() == 2)
            .collect();
        let bottoms: Vec<_> = (0..rows.len())
            .filter(|&row| rows[row].matches('╰').count() == 2)
            .collect();
        assert_eq!(tops.len(), 1, "the two begin on the same row");
        assert_eq!(bottoms.len(), 1, "and end on the same row");
        assert_eq!(bottoms[0] + 1 - tops[0], 31 * 80 / 100, "80% of the screen");
    }

    #[test]
    fn tab_moves_to_the_preview_and_enter_opens_it_where_the_cursor_is() {
        let mut editor = with_a_preview();

        tab(&mut editor);
        let outputs = keys(&mut editor, "jjj\n");

        assert!(
            outputs.iter().any(|output| matches!(
                output,
                Output::Read { path, line: Some(4) } if &**path == Path::new("/one.txt")
            )),
            "the keys moved in the file, and its fourth line was picked"
        );
    }

    #[test]
    fn tab_again_gives_the_keys_back_to_the_query() {
        let mut editor = with_a_preview();

        tab(&mut editor);
        tab(&mut editor);
        let outputs = keys(&mut editor, "o");

        let queries: Vec<_> = asked(&outputs).into_iter().map(|asked| asked.1).collect();
        assert_eq!(queries, ["o"]);
    }

    #[test]
    fn tab_again_gives_the_keys_back_to_the_results() {
        let mut editor = with_a_preview();
        keys(&mut editor, "\u{1b}");

        tab(&mut editor);
        tab(&mut editor);
        let outputs = keys(&mut editor, "j");

        let paths: Vec<_> = previews(&outputs)
            .into_iter()
            .map(|asked| asked.1)
            .collect();
        assert_eq!(paths, ["/two.txt"], "j moved in the results");
    }

    #[test]
    fn escape_in_the_preview_goes_back_and_leaves_the_search_open() {
        let mut editor = with_a_preview();
        keys(&mut editor, "\u{1b}");

        tab(&mut editor);
        let outputs = keys(&mut editor, "\u{1b}j");

        let paths: Vec<_> = previews(&outputs)
            .into_iter()
            .map(|asked| asked.1)
            .collect();
        assert_eq!(
            paths,
            ["/two.txt"],
            "the search is open, with the keys in the results"
        );
    }

    #[test]
    fn i_in_the_preview_goes_to_the_query() {
        let mut editor = with_a_preview();

        tab(&mut editor);
        let outputs = keys(&mut editor, "io");

        let queries: Vec<_> = asked(&outputs).into_iter().map(|asked| asked.1).collect();
        assert_eq!(queries, ["o"]);
    }

    #[test]
    fn tab_does_nothing_without_a_preview() {
        let mut editor = opened();

        tab(&mut editor);
        let outputs = keys(&mut editor, "o");

        let queries: Vec<_> = asked(&outputs).into_iter().map(|asked| asked.1).collect();
        assert_eq!(queries, ["o"], "the query kept the keys");
    }

    #[test]
    fn a_preview_there_is_no_longer_room_for_gives_the_keys_back() {
        let mut editor = with_a_preview();

        tab(&mut editor);
        exchange(&mut editor, Input::Resize(Area::new(100, 31)));
        let outputs = keys(&mut editor, "o");

        let queries: Vec<_> = asked(&outputs).into_iter().map(|asked| asked.1).collect();
        assert_eq!(queries, ["o"]);
    }

    #[test]
    fn a_preview_keeps_its_scroll_until_the_file_changes() {
        let mut editor = with_a_preview();
        keys(&mut editor, "\u{1b}");
        tab(&mut editor);
        keys(&mut editor, &"j".repeat(150));

        let same = text(&last_frame(tab(&mut editor)));
        assert!(same.contains("one 150."), "leaving it keeps the place");

        let outputs = keys(&mut editor, "j");
        let id = previews(&outputs).pop().unwrap().0;
        let shown = read_as(&mut editor, id, "two.txt", &numbered("two"));

        let other = text(&last_frame(shown));
        assert!(other.contains("two 1."), "another file starts at the top");
    }

    #[test]
    fn a_preview_has_the_tab_width_of_its_language() {
        let (mut editor, id) = with_results(SearchKind::Files, "main.rs");
        read_as(&mut editor, id, "main.rs", "a\n\tb");
        let language = Input::Language {
            tag: LanguageTag::new("rust"),
            grammar: None,
            settings: LanguageSettings {
                tab_width: NonZeroUsize::new(9),
                ..LanguageSettings::default()
            },
        };
        exchange(&mut editor, language);

        let shown = text(&frame_at(&mut editor, Duration::from_secs(2)));

        assert!(shown.contains("│a "), "the first line is at the left edge");
        assert!(shown.contains("│         b "), "the tab is nine columns");
    }

    #[test]
    fn a_preview_keeps_the_tab_width_of_its_language_through_a_config_reload() {
        let (mut editor, id) = with_results(SearchKind::Files, "main.rs");
        read_as(&mut editor, id, "main.rs", "a\n\tb");
        let language = Input::Language {
            tag: LanguageTag::new("rust"),
            grammar: None,
            settings: LanguageSettings {
                tab_width: NonZeroUsize::new(9),
                ..LanguageSettings::default()
            },
        };
        exchange(&mut editor, language);
        frame_at(&mut editor, Duration::from_secs(2));

        let reload = Input::Config(still().into());
        let shown = text(&last_frame(exchange(&mut editor, reload)));

        assert!(
            shown.contains("│         b "),
            "the tab is still nine columns"
        );
    }

    #[test]
    fn a_file_that_arrives_closes_the_search_typed_in_the_one_before() {
        let mut editor = with_a_preview();
        keys(&mut editor, "\u{1b}");
        let outputs = keys(&mut editor, "j");
        let id = previews(&outputs).pop().unwrap().0;
        tab(&mut editor);
        let typing = text(&last_frame(keys(&mut editor, "/")));
        assert!(
            typing.contains("│/ "),
            "the prompt is open over the first file"
        );

        let shown = text(&last_frame(read_as(&mut editor, id, "two.txt", "short")));

        assert!(shown.contains("│short "), "the other file is shown");
        assert!(!shown.contains("│/ "), "without the prompt");
    }

    #[test]
    fn a_short_screen_still_has_room_for_the_results() {
        let (mut editor, _) = with_results(SearchKind::Files, "aaa.txt\nbbb.txt\nccc.txt");

        let resized = exchange(&mut editor, Input::Resize(Area::new(100, 8)));

        let shown = text(&last_frame(resized));
        assert!(shown.contains("ccc.txt"), "all three fit in eight rows");
    }

    #[test]
    fn the_results_are_shown_under_the_query() {
        let mut editor = opened();

        let frame = settled(&mut editor);

        let shown = text(&frame);
        assert!(shown.contains("src/main.rs"), "the first result");
        assert!(shown.contains("README.md"), "and the last");
    }

    #[test]
    fn typing_asks_for_a_new_search_with_the_next_id() {
        let mut editor = opened();

        let outputs = keys(&mut editor, "rs");

        assert_eq!(
            asked(&outputs),
            [(2, "r".to_owned()), (3, "rs".to_owned())],
            "one search per change of the text"
        );
    }

    #[test]
    fn enter_opens_the_first_result_of_the_newest_search() {
        let mut editor = opened();
        let outputs = keys(&mut editor, "lib");
        let (id, query) = asked(&outputs).pop().unwrap();
        answer(&mut editor, id, &query);

        let outputs = keys(&mut editor, "\n");

        assert_eq!(read(&outputs), ["/src/lib.rs"]);
        assert!(
            !text(&last_frame(outputs)).contains("README.md"),
            "the search is closed"
        );
    }

    #[test]
    fn an_answer_to_an_older_search_is_dropped() {
        let mut editor = opened();
        keys(&mut editor, "r");

        answer(&mut editor, 1, "");
        let outputs = keys(&mut editor, "\n");

        assert!(
            read(&outputs).is_empty(),
            "the results of search 1 are not the ones for `r`, so enter waits"
        );
    }

    #[test]
    fn enter_before_the_answer_waits_for_it_and_picks_the_first_result() {
        let mut editor = opened();
        keys(&mut editor, "md");
        let outputs = keys(&mut editor, "\n");
        assert!(read(&outputs).is_empty(), "nothing to pick from yet");

        let outputs = answer(&mut editor, 3, "md");

        assert_eq!(read(&outputs), ["/README.md"]);
    }

    #[test]
    fn leaving_the_query_moves_to_the_results_and_enter_picks_the_row_the_cursor_is_on() {
        let mut editor = opened();

        let outputs = keys(&mut editor, "\u{1b}jj\n");

        assert_eq!(read(&outputs), ["/README.md"], "two rows down");
    }

    #[test]
    fn the_results_refuse_edits_and_i_goes_back_to_the_query() {
        let mut editor = opened();
        keys(&mut editor, "\u{1b}");

        let outputs = keys(&mut editor, "dxu");
        assert!(asked(&outputs).is_empty(), "nothing typed, nothing asked");
        let outputs = keys(&mut editor, "i");
        assert_eq!(asked(&outputs).len(), 0, "i asks for nothing");
        let outputs = keys(&mut editor, "z");

        assert_eq!(
            asked(&outputs),
            [(2, "z".to_owned())],
            "typing is in the query again"
        );
        assert_eq!(
            editor.mode(),
            Mode::Normal,
            "the scratch under it never had the keys"
        );
    }

    #[test]
    fn the_text_search_asks_for_text_and_picking_opens_the_file_at_the_line() {
        let mut editor = editor("abc", 40, 10);

        let outputs = keys(&mut editor, " /");
        assert!(
            outputs.iter().any(|output| matches!(
                output,
                Output::Search {
                    id: 1,
                    kind: SearchKind::Text,
                    ..
                }
            )),
            "the text search is asked for"
        );
        exchange(
            &mut editor,
            Input::SearchResults {
                id: 1,
                text: "a.txt:3:three\nb.txt:1:x".into(),
            },
        );
        let outputs = keys(&mut editor, "\n");
        assert_eq!(read(&outputs), ["/a.txt"], "the file of the result");
        let asked_line = outputs.iter().find_map(|output| match output {
            Output::Read { line, .. } => Some(*line),
            _ => None,
        });
        assert_eq!(asked_line, Some(Some(3)), "the line goes with the request");

        let lines = "one\ntwo\nthree\nfour";
        let frame = last_frame(exchange(
            &mut editor,
            Input::File {
                path: file_path("a.txt"),
                name: Path::new("/").join("a.txt").into(),
                bytes: lines.as_bytes().into(),
                line: Some(3),
            },
        ));

        assert_eq!(
            frame.cursor().expect("a cursor").row,
            2,
            "on the third line"
        );
    }

    #[test]
    fn escape_twice_closes_the_search() {
        let mut editor = opened();

        let frame = last_frame(keys(&mut editor, "\u{1b}\u{1b}"));

        assert!(!text(&frame).contains("src/main.rs"), "closed");
    }

    #[test]
    fn a_failed_search_is_said_in_the_status_bar_and_leaves_the_results() {
        let mut editor = opened();
        keys(&mut editor, "x");

        exchange(
            &mut editor,
            Input::Message(Message::Failed(Failure::Search {
                id: 2,
                reason: "fzf: not found".into(),
            })),
        );
        let frame = frame_at(&mut editor, Duration::from_secs(1));

        assert!(text(&frame).contains("fzf: not found"), "the reason");
        assert!(text(&frame).contains("src/main.rs"), "the results stay");
    }
}

/// Finding in the text with `/`, `n` and `p`.
#[cfg(test)]
mod find {
    use super::*;

    fn text(frame: &Frame) -> String {
        (0..frame.area().rows)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The text the cursor's selection covers, read off the frame.
    fn selected(frame: &Frame) -> String {
        frame
            .iter()
            .filter(|(_, cell)| probe::selected(cell).is_some())
            .map(|(_, cell)| cell.grapheme.as_str_sanitize())
            .collect()
    }

    #[test]
    fn typing_selects_the_first_match_and_enter_keeps_it() {
        let mut editor = editor("one two\nthree two", 40, 10);

        let frame = press(&mut editor, "/tw");
        assert_eq!(selected(&frame), "tw", "the match as it is typed");
        let frame = press(&mut editor, "o\n");

        assert_eq!(selected(&frame), "two");
        assert!(!text(&frame).contains("/ two"), "the prompt is closed");
    }

    #[test]
    fn escape_puts_the_selection_back() {
        let mut editor = editor("one two", 40, 10);
        press(&mut editor, "l");

        let frame = press(&mut editor, "/two\u{1b}");

        assert_eq!(selected(&frame), "n", "the cursor is where it was");
    }

    /// The column the cursor is on, past the gutter.
    fn column(frame: &Frame) -> u16 {
        frame.cursor().expect("a cursor").col - GUTTER
    }

    #[test]
    fn n_and_p_move_between_matches_and_wrap() {
        let mut editor = editor("x1 x2 x3", 40, 10);
        assert_eq!(column(&press(&mut editor, "/x\n")), 0, "the first match");

        assert_eq!(column(&press(&mut editor, "n")), 3);
        assert_eq!(column(&press(&mut editor, "n")), 6);
        assert_eq!(column(&press(&mut editor, "n")), 0, "wraps to the first");
        assert_eq!(column(&press(&mut editor, "p")), 6, "and back to the last");
    }

    #[test]
    fn d_deletes_the_match() {
        let mut editor = editor("one two three", 40, 10);

        let frame = press(&mut editor, "/two\nd");

        assert!(text(&frame).contains("one  three"), "{}", text(&frame));
    }

    #[test]
    fn a_missing_match_leaves_the_cursor_where_it_was() {
        let mut editor = editor("one two", 40, 10);

        let frame = press(&mut editor, "/zzz");

        assert_eq!(selected(&frame), "o");
    }

    fn numbered(count: usize) -> String {
        (0..count)
            .map(|line| format!("line {line}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn a_match_off_screen_is_scrolled_to_the_middle() {
        let mut editor = editor(&numbered(100), 40, 20);

        let frame = press(&mut editor, "/line 50\n");

        assert_eq!(frame.cursor().expect("a cursor").row, 10, "the middle row");
        assert!(text(&frame).contains("line 50"));
    }

    #[test]
    fn a_match_already_in_view_stays_where_it_is() {
        let mut editor = editor(&numbered(100), 40, 20);

        let frame = press(&mut editor, "/line 3\n");

        assert_eq!(
            frame.cursor().expect("a cursor").row,
            3,
            "the text didn't move"
        );
    }

    #[test]
    fn a_match_under_the_prompt_is_moved_clear_of_it() {
        let mut editor = editor(&numbered(100), 40, 20);

        let frame = press(&mut editor, "/line 18");

        assert_eq!(
            text(&frame).matches("line 18").count(),
            2,
            "in the prompt, and in the text where the prompt doesn't cover it"
        );
    }

    #[test]
    fn escape_puts_the_scroll_back_with_the_selection() {
        let mut editor = editor(&numbered(100), 40, 20);

        let frame = press(&mut editor, "/line 50");
        assert!(text(&frame).contains("line 50"), "scrolled to the match");
        let frame = press(&mut editor, "\u{1b}");

        assert!(text(&frame).contains("line 0"), "back at the top");
        assert!(
            !text(&frame).contains("line 50"),
            "and not where the match was"
        );
    }

    #[test]
    fn open_at_puts_the_cursor_on_the_line_of_a_file_that_is_already_shown() {
        let mut editor = editor(&numbered(10), 40, 10);

        let outputs = exchange(
            &mut editor,
            Input::Action(Action::Editor(EditorAction::OpenAt {
                path: Path::new("a.txt").into(),
                line: 5,
            })),
        );
        assert!(
            outputs
                .iter()
                .any(|output| matches!(output, Output::Read { line: Some(5), .. })),
            "the file is read again, and the line goes with the request"
        );
        let frame = last_frame(exchange(
            &mut editor,
            Input::File {
                path: file_path("a.txt"),
                name: Path::new("/").join("a.txt").into(),
                bytes: numbered(10).as_bytes().into(),
                line: Some(5),
            },
        ));

        assert_eq!(frame.cursor().expect("a cursor").row, 4, "the fifth line");
    }
}

#[cfg(test)]
mod documents {
    use std::path::Path;

    use wend_core::{
        editor::Editor,
        frame::Area,
        input::{
            Failure, Input, Message,
            action::{Action, Scope},
            key::{Key, KeyCode},
        },
        output::Output,
    };

    use super::{editor, exchange, file_path, still};

    /// What the frontend was told of documents: the path, the version and the text.
    fn told(outputs: &[Output]) -> Vec<(String, u64, String)> {
        outputs
            .iter()
            .filter_map(|output| match output {
                Output::Document {
                    path,
                    version,
                    rope,
                    ..
                } => Some((
                    path.as_path().display().to_string(),
                    *version,
                    rope.to_string(),
                )),
                _ => None,
            })
            .collect()
    }

    fn key(c: char) -> Input {
        Input::Key(Key::new(KeyCode::Char(c)))
    }

    fn file(path: &str, text: &str) -> Input {
        Input::File {
            path: file_path(path),
            name: Path::new("/").join(path).into(),
            bytes: text.as_bytes().into(),
            line: None,
        }
    }

    #[test]
    fn a_file_that_arrives_is_told_once() {
        let mut editor = editor("abc", 20, 3);
        let outputs = exchange(&mut editor, Input::Resize(Area::new(20, 4)));

        assert!(
            told(&outputs).is_empty(),
            "nothing changed, so nothing is said"
        );

        let outputs = exchange(&mut editor, file("b.txt", "x"));
        assert_eq!(
            told(&outputs),
            [("/b.txt".to_owned(), 0, "x".to_owned())],
            "with its whole text"
        );
    }

    #[test]
    fn an_edit_is_told_with_its_version_and_the_new_text() {
        let mut editor = editor("abc", 20, 3);
        exchange(&mut editor, key('i'));

        let outputs = exchange(&mut editor, key('x'));

        assert_eq!(
            told(&outputs),
            [("/a.txt".to_owned(), 1, "xabc".to_owned())],
            "one edit since the file was loaded"
        );
    }

    #[test]
    fn a_batch_is_told_once_with_every_edit_in_order() {
        let mut editor = editor("abc", 20, 3);
        let mut batch = vec![key('i'), key('x'), key('y'), key('z')];
        editor.apply_batch(&mut batch);
        let outputs: Vec<Output> = editor.drain_outputs().collect();

        let told = told(&outputs);
        assert_eq!(told.len(), 1, "one document for the batch");
        assert_eq!(told[0].1, 3, "after the three edits");
        assert_eq!(told[0].2, "xyzabc");
        let document = outputs
            .iter()
            .position(|output| matches!(output, Output::Document { .. }))
            .unwrap();
        let frame = outputs
            .iter()
            .position(|output| matches!(output, Output::Frame(_)))
            .unwrap();
        assert!(
            document < frame,
            "what is said of the text comes before the frame"
        );
    }

    #[test]
    fn a_revert_is_told_as_a_change() {
        let mut editor = editor("abc", 20, 3);
        exchange(&mut editor, key('i'));
        exchange(&mut editor, key('x'));
        exchange(&mut editor, Input::Key(Key::new(KeyCode::Esc)));

        let outputs = exchange(&mut editor, key('u'));

        assert_eq!(
            told(&outputs),
            [("/a.txt".to_owned(), 2, "abc".to_owned())],
            "the revert is a change too"
        );
    }

    #[test]
    fn a_buffer_with_no_path_is_never_told() {
        let mut editor = Editor::new(Area::new(20, 4), &still()).unwrap();
        exchange(&mut editor, key('i'));

        let outputs = exchange(&mut editor, key('x'));

        assert!(told(&outputs).is_empty(), "there is no path to say it by");
    }

    #[test]
    fn a_save_is_told_of_the_text_before_it_is_written() {
        let mut editor = editor("abc", 20, 3);
        let mut batch = vec![
            key('i'),
            key('x'),
            Input::Action(Action::parse(Scope::Scratch, "write").unwrap()),
        ];
        editor.apply_batch(&mut batch);
        let outputs: Vec<Output> = editor.drain_outputs().collect();

        let document = outputs
            .iter()
            .position(|output| matches!(output, Output::Document { .. }))
            .expect("the text is told");
        let write = outputs
            .iter()
            .position(|output| matches!(output, Output::Save { .. }))
            .expect("the text is written");
        assert!(
            document < write,
            "a server never hears of the save before the text"
        );
        assert_eq!(told(&outputs).len(), 1, "and it isn't told twice");
    }

    #[test]
    fn a_save_that_fails_leaves_the_text_unsaved() {
        let mut editor = editor("abc", 20, 3);
        exchange(&mut editor, key('i'));
        exchange(&mut editor, key('x'));
        exchange(&mut editor, Input::Key(Key::new(KeyCode::Esc)));
        let write = Action::parse(Scope::Scratch, "write").unwrap();
        exchange(&mut editor, Input::Action(write));
        exchange(
            &mut editor,
            Input::Message(Message::Failed(Failure::Write {
                path: Path::new("/a.txt").into(),
                reason: "disk full".into(),
            })),
        );

        let outputs = exchange(&mut editor, key('u'));

        assert_eq!(
            told(&outputs),
            [("/a.txt".to_owned(), 2, "abc".to_owned())],
            "a revert still goes back to what is on disk"
        );
    }

    #[test]
    fn a_document_that_is_hidden_is_told_of_its_changes_too() {
        let mut editor = editor("abc", 20, 3);
        let mut batch = vec![key('i'), key('x'), file("b.txt", "other")];
        editor.apply_batch(&mut batch);
        let outputs: Vec<Output> = editor.drain_outputs().collect();

        let mut paths: Vec<_> = told(&outputs).into_iter().map(|(path, ..)| path).collect();
        paths.sort();
        assert_eq!(
            paths,
            ["/a.txt", "/b.txt"],
            "the one left behind is told as well"
        );
    }

    #[test]
    fn the_language_of_a_file_goes_with_it() {
        let mut editor = editor("abc", 20, 3);

        let outputs = exchange(&mut editor, file("src/a.rs", "fn a() {}"));

        let language = outputs.iter().find_map(|output| match output {
            Output::Document { language, .. } => Some(language.clone()),
            _ => None,
        });
        assert_eq!(
            language.flatten().map(|tag| tag.as_str().to_owned()),
            Some("rust".to_owned()),
            "the ending says it, as the config has it"
        );
    }
}

#[cfg(test)]
mod trust {
    use super::*;

    #[test]
    fn the_folder_is_trusted_only_by_picking_yes() {
        let mut editor = Editor::new(Area::new(80, 24), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let mut answer = |keys: &str| {
            let start = Input::Start {
                places: Places::new(Path::new("/work"), None),
                is_trusted: false,
            };
            let mut outputs = exchange(&mut editor, start);
            for c in keys.chars() {
                outputs.extend(exchange(&mut editor, key_input(c)));
            }
            outputs.into_iter().find_map(|output| match output {
                Output::Trust { folder, trusted } => Some((folder, trusted)),
                _ => None,
            })
        };
        let work: Box<Path> = Path::new("/work").into();

        assert_eq!(answer("\n"), Some((work.clone(), false)), "starts on no");
        assert_eq!(answer("j\n"), Some((work, true)));
        assert_eq!(answer("\u{1b}"), None, "closing answers nothing");
    }
}

#[cfg(test)]
mod growable {
    use super::*;

    /// The rows of `frame` as text.
    fn screen(frame: &Frame) -> Vec<String> {
        (0..frame.area().rows)
            .map(|row| {
                frame
                    .row(row)
                    .iter()
                    .filter(|cell| !cell.covered)
                    .map(|cell| cell.grapheme.as_str_sanitize())
                    .collect()
            })
            .collect()
    }

    /// The first row of the topmost float, and how many rows it takes.
    fn float(frame: &Frame) -> (usize, usize) {
        let rows = screen(frame);
        let top = rows
            .iter()
            .position(|row| row.contains('╭'))
            .expect("a float");
        let bottom = rows
            .iter()
            .position(|row| row.contains('╰'))
            .expect("a float");
        (top, bottom - top + 1)
    }

    fn press(editor: &mut Editor, keys: &str) -> Frame {
        let outputs = keys
            .chars()
            .flat_map(|c| exchange(editor, key_input(c)))
            .collect();
        last_frame(outputs)
    }

    #[test]
    fn the_search_grows_and_shrinks_with_what_is_found_and_keeps_its_top() {
        let mut editor = Editor::new(Area::new(80, 40), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let empty = last_frame(exchange(
            &mut editor,
            Input::Action(Action::Editor(EditorAction::OpenSearch(SearchKind::Files))),
        ));
        let mut seconds = 0;
        let mut found = |lines: usize| {
            let text = "a.txt\n".repeat(lines);
            exchange(
                &mut editor,
                Input::SearchResults {
                    id: 1,
                    text: text.into(),
                },
            );
            // By then it has grown or shrunk to them
            seconds += 1;
            float(&frame_at(&mut editor, Duration::from_secs(seconds)))
        };
        let top = float(&empty).0;

        assert_eq!(float(&empty), (top, 3), "only the query");
        assert_eq!(found(2), (top, 6), "the line and two results");
        assert_eq!(found(100), (top, 32), "at most 80% of the screen");
        assert_eq!(found(0), (top, 3));
    }

    #[test]
    fn the_command_line_grows_as_its_text_wraps() {
        let mut editor = Editor::new(Area::new(20, 20), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));

        let short = float(&press(&mut editor, ":abc"));
        let long = float(&press(&mut editor, "defghijklmnop"));

        assert_eq!(short.1, 3);
        assert!(long.1 > 3, "got {long:?}");
        assert_eq!(long.0, short.0, "the top stays");
    }

    #[test]
    fn a_long_folder_is_shown_whole_in_the_question_about_it() {
        let mut editor = Editor::new(Area::new(40, 20), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let folder = format!("/{}/the-end", "a".repeat(60));
        let start = Input::Start {
            places: Places::new(Path::new(&folder), None),
            is_trusted: false,
        };

        let frame = last_frame(exchange(&mut editor, start));

        let shown: String = screen(&frame)
            .iter()
            .map(|row| row.trim_matches(|c| " │↩".contains(c)).to_owned())
            .collect();
        assert!(shown.contains("the-end?"), "got {shown}");
    }
}

#[cfg(test)]
mod frames {
    use super::*;

    fn drawn(outputs: &[Output]) -> bool {
        outputs
            .iter()
            .any(|output| matches!(output, Output::Frame(_)))
    }

    #[test]
    fn what_changes_nothing_on_screen_draws_no_frame() {
        let mut editor = Editor::new(Area::new(20, 5), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let first = exchange(&mut editor, Input::Resize(Area::new(20, 5)));
        assert!(drawn(&first), "the first frame");

        for input in [
            Input::Shell {
                id: 9,
                event: ShellEvent::Exit(None),
            },
            Input::SearchResults {
                id: 9,
                text: "a".into(),
            },
            Input::Start {
                places: Places::new(Path::new("/p"), None),
                is_trusted: true,
            },
        ] {
            let outputs = exchange(&mut editor, input);
            assert!(
                !drawn(&outputs),
                "nothing that is shown changed: {outputs:?}"
            );
        }

        let typed = exchange(&mut editor, key_input('i'));
        assert!(drawn(&typed), "the mode changed");
    }
}

#[cfg(test)]
mod diagnostics {
    use std::iter;

    use wend_core::{
        diagnostics::{Diagnostic, Position, Ranges, Severity, Unit},
        server::{ServerKey, ServerState},
    };

    use super::*;

    /// The columns of the first row of `frame` that are drawn as wrong, and how badly.
    fn marked(frame: &Frame) -> Vec<(u16, Severity)> {
        frame
            .iter()
            .filter(|(position, _)| position.row == 0)
            .filter_map(|(position, cell)| Some((position.col, probe::diagnostic(cell)?)))
            .collect()
    }

    #[test]
    fn what_a_server_finds_is_drawn_under_its_text_and_moves_with_it() {
        let mut editor = editor("text", 20, 4);
        let found = Input::Diagnostics {
            path: file_path("a.txt"),
            server: "fake".into(),
            version: None,
            unit: Unit::Utf16,
            items: Box::new([Diagnostic {
                start: Position { line: 0, column: 1 },
                end: Position { line: 0, column: 3 },
                severity: Severity::Warning,
                message: "m".into(),
                source: None,
                code: None,
            }]),
        };

        let before = marked(&last_frame(exchange(&mut editor, found)));
        let after = marked(&press(&mut editor, "ix"));

        let columns = |marked: &[(u16, Severity)]| -> Vec<u16> {
            assert!(
                marked
                    .iter()
                    .all(|(_, severity)| *severity == Severity::Warning)
            );
            marked.iter().map(|(col, _)| *col).collect()
        };
        let (before, after) = (columns(&before), columns(&after));
        assert_eq!(before.len(), 2, "the two letters in the range");
        assert_eq!(
            after,
            [before[0] + 1, before[1] + 1],
            "one column on, past what was typed"
        );
    }

    #[test]
    fn what_is_said_of_a_server_replaces_what_was_said_before() {
        let mut editor = editor("text", 20, 4);
        let key = ServerKey {
            name: "fake".into(),
            root: Path::new("/").into(),
        };
        for state in [ServerState::Starting, ServerState::Ready] {
            let key = key.clone();
            exchange(&mut editor, Input::Server { key, state });
        }

        assert_eq!(
            editor.servers().iter().collect::<Vec<_>>(),
            [(&key, &ServerState::Ready)]
        );
    }

    #[test]
    fn what_a_server_finds_is_kept_until_it_says_otherwise() {
        let mut editor = editor("text", 20, 4);
        let path = file_path("a.txt");
        let found = |items: Box<[Diagnostic]>| Input::Diagnostics {
            path: path.clone(),
            server: "fake".into(),
            version: None,
            unit: Unit::Utf16,
            items,
        };
        let diagnostic = Diagnostic {
            start: Position { line: 0, column: 1 },
            end: Position { line: 0, column: 3 },
            severity: Severity::Warning,
            message: "m".into(),
            source: None,
            code: None,
        };

        exchange(&mut editor, found(Box::new([diagnostic.clone()])));

        let reports = editor.diagnostics().reports(&path);
        assert_eq!(reports.len(), 1, "one server has said something");
        assert_eq!(
            reports[0].ranges(),
            &Ranges::Placed(iter::once(1..3).collect()),
            "bytes of the open text"
        );
        assert_eq!(editor.diagnostics().total().warnings, 1);

        exchange(&mut editor, found(Box::default()));
        assert_eq!(editor.diagnostics().reports(&path), [], "cleared");
        assert_eq!(editor.diagnostics().total().warnings, 0);
    }
}

#[cfg(test)]
mod servers {
    use wend_core::{
        input::action::{Action, Scope},
        server::{ServerKey, ServerState},
    };

    use super::*;

    fn key() -> ServerKey {
        ServerKey {
            name: "rust-analyzer".into(),
            root: Path::new("/p").into(),
        }
    }

    fn screen(frame: &Frame) -> String {
        frame
            .iter()
            .filter(|(_, cell)| !cell.covered)
            .map(|(_, cell)| cell.grapheme.as_str_sanitize())
            .collect()
    }

    fn started() -> Editor {
        let mut editor = Editor::new(Area::new(100, 12), &still()).unwrap();
        exchange(&mut editor, Input::Theme(Box::new(probe::theme())));
        let file = Input::File {
            path: file_path("p/a.rs"),
            name: Path::new("/p/a.rs").into(),
            bytes: b"fn a() {}".as_slice().into(),
            line: None,
        };
        exchange(&mut editor, file);
        editor
    }

    #[test]
    fn the_status_row_shows_the_server_of_the_file() {
        let mut editor = started();

        let state = ServerState::Ready;
        let frame = last_frame(exchange(&mut editor, Input::Server { key: key(), state }));

        assert!(screen(&frame).contains("● rust-analyzer  rust"));
    }

    #[test]
    fn the_list_closed_while_searching_opens_again_without_the_search() {
        let mut editor = started();
        let state = ServerState::Ready;
        exchange(&mut editor, Input::Server { key: key(), state });
        press(&mut editor, ":lsp\n");
        let shown = screen(&press(&mut editor, "/zq"));
        assert!(shown.contains("/ zq"), "searching: {shown}");
        let open = Action::parse(Scope::Scratch, "lsp");
        let outputs = exchange(&mut editor, Input::Action(open.unwrap()));
        let shown = screen(&last_frame(outputs));
        assert!(!shown.contains("/ zq"), "the search is over: {shown}");
    }

    #[test]
    fn the_list_of_servers_opens_the_log_of_the_one_picked() {
        let mut editor = started();
        let state = ServerState::Ready;
        exchange(&mut editor, Input::Server { key: key(), state });
        exchange(
            &mut editor,
            Input::ServerLog {
                key: key(),
                text: "loaded the workspace\n".into(),
            },
        );

        let frame = press(&mut editor, ":lsp\n");
        assert!(
            screen(&frame).contains("● rust-analyzer  p  ready  E0 W0"),
            "{}",
            screen(&frame)
        );

        let frame = press(&mut editor, "\n");
        assert!(screen(&frame).contains("loaded the workspace"));

        let more = Input::ServerLog {
            key: key(),
            text: "and more\n".into(),
        };
        let frame = last_frame(exchange(&mut editor, more));
        assert!(screen(&frame).contains("and more"), "while it is open");
    }
}

#[cfg(test)]
mod problems {
    use wend_core::{
        diagnostics::{Diagnostic, Position, Severity, Unit},
        input::action::Scope,
        server::{ServerKey, ServerState},
    };

    use super::*;

    fn at(line: u32, severity: Severity, message: &str) -> Diagnostic {
        Diagnostic {
            start: Position { line, column: 4 },
            end: Position { line, column: 7 },
            severity,
            message: message.into(),
            source: Some("rustc".into()),
            code: None,
        }
    }

    /// An editor on three lines, with an error on the second and a warning on the third.
    fn with_problems() -> Editor {
        let mut editor = editor("one two\nthe bad\nand odd", 80, 12);
        let items = [
            at(2, Severity::Warning, "odd thing"),
            at(1, Severity::Error, "bad thing\nand why"),
        ];
        exchange(
            &mut editor,
            Input::Diagnostics {
                path: file_path("a.txt"),
                server: "ra".into(),
                version: None,
                unit: Unit::Utf16,
                items: items.into(),
            },
        );
        editor
    }

    fn line(editor: &mut Editor, keys: &str) -> usize {
        let frame = press(editor, keys);
        let cursor = frame.cursor().expect("the cursor is on screen");
        usize::from(cursor.row)
    }

    #[test]
    fn the_jumps_go_through_the_diagnostics_in_the_order_of_the_text() {
        let mut editor = with_problems();

        assert_eq!(line(&mut editor, "gn"), 1);
        assert_eq!(line(&mut editor, "gn"), 2);
        assert_eq!(line(&mut editor, "gn"), 2, "there is none after");
        assert_eq!(editor.message(), Some("no diagnostic after the cursor"));
        assert_eq!(line(&mut editor, "gp"), 1);
        assert_eq!(line(&mut editor, "gN"), 2);
        assert_eq!(line(&mut editor, "gP"), 1);
    }

    fn screen(frame: &Frame) -> String {
        frame
            .iter()
            .filter(|(_, cell)| !cell.covered)
            .map(|(_, cell)| cell.grapheme.as_str_sanitize())
            .collect()
    }

    /// The rows of the screen of `editor` after a draw of all of it.
    fn rows_of(editor: &mut Editor) -> Vec<String> {
        let frame = editor.frame();
        (0..frame.area().rows)
            .map(|row| row_text(&frame, row))
            .collect()
    }

    #[test]
    fn each_line_with_a_problem_says_it_after_its_text() {
        let mut editor = with_problems();

        let rows = rows_of(&mut editor);

        assert!(!rows[0].contains('●'), "{rows:?}");
        assert!(
            rows[1].starts_with("the bad    ● bad thing (rustc)"),
            "{rows:?}"
        );
        assert!(
            rows[2].starts_with("and odd    ● odd thing (rustc)"),
            "{rows:?}"
        );
    }

    #[test]
    fn the_config_says_what_is_written_after_a_line() {
        let mut editor = with_problems();
        let config = Config::parse(
            "[diagnostics]\ninline = \"error\"\nmarker = \"\"\ngap = 1\nshow_source = false\n",
        )
        .unwrap();

        exchange(&mut editor, Input::Config(Box::new(config)));
        let rows = rows_of(&mut editor);

        assert_eq!(rows[1], "the bad bad thing");
        assert_eq!(rows[2], "and odd", "a warning is below the level");
    }

    #[test]
    fn the_cursor_on_flagged_text_opens_a_box_that_takes_the_place_of_the_line_note() {
        let mut editor = with_problems();

        let shown = screen(&press(&mut editor, "gn"));
        assert!(shown.contains("│ bad thing"), "{shown}");
        assert!(shown.contains("│ and why (rustc)"), "{shown}");
        assert!(!shown.contains("● bad thing"), "the box says it: {shown}");

        let shown = screen(&press(&mut editor, "\u{1b}i"));
        assert!(!shown.contains('╭'), "hidden while typing: {shown}");
        assert!(shown.contains("● bad thing"), "{shown}");

        let shown = screen(&press(&mut editor, "\u{1b}gs"));
        assert!(!shown.contains('╭'), "not on anything flagged: {shown}");
        assert!(shown.contains("● bad thing"), "{shown}");
    }

    #[test]
    fn the_box_goes_above_the_cursor_when_there_is_no_room_below() {
        let mut editor = editor("a\nb\nc\nd\none two", 60, 5);
        // So the cursor can be on the bottom row
        let config = Config::parse("[scroll]\nmargin = 0\n").unwrap();
        exchange(&mut editor, Input::Config(Box::new(config)));
        let items = [at(4, Severity::Error, "low")];
        exchange(
            &mut editor,
            Input::Diagnostics {
                path: file_path("a.txt"),
                server: "ra".into(),
                version: None,
                unit: Unit::Utf16,
                items: items.into(),
            },
        );

        let frame = press(&mut editor, "gn");

        let box_row = (0..5).find(|&row| row_text(&frame, row).contains('╭'));
        assert!(box_row.expect("a box") < frame.cursor().unwrap().row);
    }

    #[test]
    fn the_window_of_the_file_lists_them_all_and_jumps_to_the_one_picked() {
        let mut editor = with_problems();

        let frame = press(&mut editor, " D");
        let shown = screen(&frame);
        assert!(shown.contains("2:5  error: bad thing"), "{shown}");
        assert!(shown.contains("  and why (rustc)"), "{shown}");
        assert!(shown.contains("3:5  warning: odd thing (rustc)"), "{shown}");

        let frame = press(&mut editor, "jj\n");
        assert!(!screen(&frame).contains("3:5"), "it closed");
        assert_eq!(frame.cursor().unwrap().row, 2, "on the warning");
    }

    #[test]
    fn the_window_closes_when_another_file_is_shown_and_follows_a_server_that_ends() {
        let mut editor = with_problems();
        let shown = screen(&press(&mut editor, " D"));
        assert!(shown.contains("odd thing"), "{shown}");

        let ended = Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new("/").into(),
            },
            state: ServerState::Untrusted,
        };
        let shown = screen(&last_frame(exchange(&mut editor, ended)));
        assert!(!shown.contains("odd thing"), "{shown}");

        let other = Input::File {
            path: file_path("b.txt"),
            name: Path::new("/b.txt").into(),
            bytes: b"other".as_slice().into(),
            line: None,
        };
        let frame = last_frame(exchange(&mut editor, other));
        assert!(!screen(&frame).contains('╭'), "{}", screen(&frame));
    }

    #[test]
    fn leader_d_gives_the_keys_to_the_box_and_escape_takes_them_back() {
        let mut editor = with_problems();

        press(&mut editor, " d");
        assert_eq!(editor.message(), Some("no diagnostics on this line"));

        // On the line, before the flagged text
        let shown = screen(&press(&mut editor, "j d"));
        assert!(shown.contains("│ bad thing"), "{shown}");
        assert!(!shown.contains("│ odd thing"), "{shown}");
        let text = editor.scratch().buffer().rope().clone();

        press(&mut editor, "jx");
        assert_eq!(*editor.scratch().buffer().rope(), text, "read-only");
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(
            shown.contains("│ bad thing"),
            "the selected row used the key: {shown}"
        );
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(!shown.contains("│ bad thing"), "closed: {shown}");
    }

    /// An editor whose box has the keys, with the cursor before the flagged text, so the box is
    /// only on screen for as long as it has them.
    fn reading() -> Editor {
        let mut editor = with_problems();
        let shown = screen(&press(&mut editor, "j d"));
        assert!(shown.contains("│ bad thing"), "{shown}");
        editor
    }

    #[track_caller]
    fn closes_the_box(input: Input) {
        let mut editor = reading();
        exchange(&mut editor, input);
        let shown = rows_of(&mut editor).concat();
        assert!(!shown.contains("│ bad thing"), "{shown}");
    }

    #[test]
    fn a_text_box_action_from_outside_closes_the_box() {
        let action = Action::parse(Scope::Scratch, "normal_mode").unwrap();
        closes_the_box(Input::Action(action));
    }

    #[test]
    fn a_new_config_closes_the_box() {
        closes_the_box(Input::Config(Box::default()));
    }

    #[test]
    fn a_server_that_ends_closes_the_box() {
        closes_the_box(Input::Server {
            key: ServerKey {
                name: "ra".into(),
                root: Path::new("/").into(),
            },
            state: ServerState::Untrusted,
        });
    }

    #[test]
    fn another_file_closes_the_box() {
        closes_the_box(Input::File {
            path: file_path("b.txt"),
            name: Path::new("/b.txt").into(),
            bytes: b"other".as_slice().into(),
            line: None,
        });
    }

    #[test]
    fn a_window_takes_the_place_of_the_box() {
        let mut editor = reading();
        let action = Action::parse(Scope::Scratch, "file_diagnostics").unwrap();
        exchange(&mut editor, Input::Action(action));
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(
            !shown.contains("│ bad thing"),
            "it doesn't come back: {shown}"
        );
        assert!(
            !shown.contains("3:5"),
            "one escape closed the window: {shown}"
        );
    }

    #[test]
    fn a_box_closed_while_searching_opens_again_without_the_search() {
        let mut editor = reading();
        press(&mut editor, "/why");
        let action = Action::parse(Scope::Scratch, "normal_mode").unwrap();
        exchange(&mut editor, Input::Action(action));
        let shown = screen(&press(&mut editor, " d"));
        assert!(shown.contains("bad thing"), "open again: {shown}");
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(
            !shown.contains("│ bad thing"),
            "one escape closes it: {shown}"
        );
    }

    #[test]
    fn a_window_closed_while_searching_opens_again_without_the_search() {
        let mut editor = with_problems();
        let open = || Input::Action(Action::parse(Scope::Scratch, "file_diagnostics").unwrap());
        exchange(&mut editor, open());
        let shown = screen(&press(&mut editor, "/zq"));
        assert!(shown.contains("/ zq"), "searching: {shown}");
        // Opening it again closes it first, with the search still open
        let shown = screen(&last_frame(exchange(&mut editor, open())));
        assert!(!shown.contains("/ zq"), "the search is over: {shown}");
    }

    #[test]
    fn escape_closes_the_search_of_the_box_before_the_box() {
        let mut editor = reading();
        press(&mut editor, "/why");
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(
            shown.contains("│ bad thing"),
            "the search used the key: {shown}"
        );
        let shown = screen(&press(&mut editor, "\u{1b}"));
        assert!(!shown.contains("│ bad thing"), "closed: {shown}");
    }
}
