//! The documents the benches of the syntax are run over, here and in the frontend, so that what
//! one of them says about a kind of document is about the same text in the other.

use std::fmt::{self, Write as _};

/// Lines that look like source code, cycled to fill a file. The same as the session bench of
/// `wend-core`.
const LINES: [&str; 9] = [
    "fn wrap(buffer: &Buffer, area: Area) -> Wrap {",
    "    let width = area.width().min(100); // keep lines readable",
    "    for (row, slot) in slots.iter().enumerate() {",
    "        // 漢字とかなが混ざったコメント",
    "        let name = \"café naïve résumé 🦀\";",
    "\tif slot.is_blank() {",
    "    }",
    "",
    "    let message = \"a line long enough to wrap on any terminal, so scrolling and \
     moving through it go through the wrapped row paths of the wrap, which a file of \
     short lines never touches, and it keeps going a little longer to wrap twice\";",
];

/// The same Rust for the same `len` on every run, cut on a char boundary.
fn code(len: usize) -> String {
    let mut text = String::with_capacity(len + 256);
    for line in LINES.iter().cycle() {
        if text.len() >= len {
            break;
        }
        text.push_str(line);
        text.push('\n');
    }
    let mut end = len.min(text.len());
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
    text
}

/// What a document is, which decides its text, its name and so its grammars.
#[derive(Debug, Clone, Copy)]
pub enum Kind {
    /// Rust code.
    Rust,
    /// Markdown as it is written: headings, paragraphs with emphasis, code and links, lists,
    /// quotes and tables.
    Prose,
    /// The same, with a block of Rust code after every paragraph, which is a layer of its own.
    Fences,
    /// A paragraph of fifty bytes after another, which is the most nodes a size of document has.
    Tiny,
    /// All of it one paragraph, which is one node of the size of the document.
    Giant,
}

impl Kind {
    pub const ALL: [Self; 5] = [
        Self::Rust,
        Self::Prose,
        Self::Fences,
        Self::Tiny,
        Self::Giant,
    ];

    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Rust => "rust",
            Self::Prose => "prose",
            Self::Fences => "fences",
            Self::Tiny => "tiny",
            Self::Giant => "giant",
        }
    }

    /// The name of a file of this kind, whose ending says its language.
    #[must_use]
    pub fn file(self) -> &'static str {
        match self {
            Self::Rust => "bench.rs",
            _ => "bench.md",
        }
    }

    /// The same text for the same `len` on every run, cut on a char boundary.
    #[must_use]
    pub fn text(self, len: usize) -> String {
        let mut text = match self {
            Self::Rust => return code(len),
            Self::Prose => blocks(len, false),
            Self::Fences => blocks(len, true),
            Self::Tiny => repeated(len, |n, out| {
                write!(
                    out,
                    "A short paragraph number {n} with *emphasis* in it.\n\n"
                )
            }),
            Self::Giant => repeated(len, |_, out| {
                out.write_str(
                    "A very long paragraph with *emphasis* and **strong** words and `code`, \
                     a [link](https://example.com) and plain text, that goes on without a break. ",
                )
            }),
        };
        let mut end = len.min(text.len());
        while !text.is_char_boundary(end) {
            end -= 1;
        }
        text.truncate(end);
        text
    }
}

/// Calls `piece` with 0, 1, 2, ... until the text is `len` long.
fn repeated(len: usize, piece: impl Fn(usize, &mut String) -> fmt::Result) -> String {
    let mut text = String::with_capacity(len + 512);
    let mut n = 0;
    while text.len() < len {
        piece(n, &mut text).expect("writing to a String works");
        n += 1;
    }
    text
}

/// Markdown made of blocks of every kind, and after each paragraph a fenced block of Rust code
/// if `fences` says so.
fn blocks(len: usize, fences: bool) -> String {
    repeated(len, |n, out| {
        write!(
            out,
            "# Heading number {n}\n\n\
             A paragraph with *emphasis*, **strong text**, `inline code` and a [link](https://example.com/{n}). \
             It runs long enough to wrap on a terminal, and then a little longer than that, so that \
             the wrapped rows are looked at as well.\n\n\
             - a list item with *emphasis*\n- another one with `code`\n\n\
             > a quote with **strong** words\n> that goes on to a second line\n\n\
             | a | b |\n| - | - |\n| c | *d* |\n\n"
        )?;
        if fences {
            out.write_str("```rust\n")?;
            for line in &LINES[..5] {
                writeln!(out, "{line}")?;
            }
            out.write_str("```\n\n")?;
        }
        Ok(())
    })
}
