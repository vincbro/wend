//! The colors the scenes draw with, a stand-in for a theme: just enough of one to look like the
//! editor. Each is a `Style` that says only what it changes, laid over the plain text with
//! `Style::over`, as the editor's theme does.

use wend_term::style::{Color, Modifiers, Style, Underline};

const fn color(red: u8, green: u8, blue: u8) -> Color {
    Color::rgb(red, green, blue)
}

const fn foreground(red: u8, green: u8, blue: u8) -> Style {
    Style {
        foreground: Some(color(red, green, blue)),
        ..Style::NONE
    }
}

const fn background(red: u8, green: u8, blue: u8) -> Style {
    Style {
        background: Some(color(red, green, blue)),
        ..Style::NONE
    }
}

const fn bold(style: Style) -> Style {
    Style {
        modifiers: style.modifiers.union(Modifiers::BOLD),
        ..style
    }
}

/// The bottom of every cell: its text and background color.
pub(crate) const PLAIN: Style = Style {
    foreground: Some(color(201, 199, 205)),
    background: Some(color(24, 24, 29)),
    ..Style::NONE
};

pub(crate) const DIM: Style = foreground(110, 110, 125);
pub(crate) const BORDER: Style = foreground(110, 120, 150);
pub(crate) const TITLE: Style = bold(foreground(232, 200, 140));

pub(crate) const KEYWORD: Style = foreground(197, 134, 192);
pub(crate) const STRING: Style = foreground(152, 195, 121);
pub(crate) const COMMENT: Style = Style {
    modifiers: Modifiers::ITALIC,
    ..foreground(98, 104, 120)
};
pub(crate) const FUNCTION: Style = foreground(97, 175, 239);
pub(crate) const NUMBER: Style = foreground(209, 154, 102);
pub(crate) const MACRO: Style = foreground(86, 182, 194);

pub(crate) const LINE_NUMBER: Style = foreground(84, 88, 104);
pub(crate) const CURRENT_LINE_NUMBER: Style = bold(foreground(200, 200, 215));
pub(crate) const CURRENT_LINE: Style = background(36, 37, 46);
pub(crate) const SELECTION: Style = background(62, 68, 96);
pub(crate) const CURSOR: Style = Style {
    foreground: Some(color(24, 24, 29)),
    background: Some(color(220, 220, 235)),
    ..Style::NONE
};
pub(crate) const STATUS: Style = Style {
    foreground: Some(color(170, 170, 185)),
    background: Some(color(38, 39, 50)),
    ..Style::NONE
};
pub(crate) const STATUS_NORMAL: Style = bold(Style {
    foreground: Some(color(24, 24, 29)),
    background: Some(color(129, 161, 193)),
    ..Style::NONE
});

pub(crate) const ERROR: Style = foreground(224, 108, 117);
pub(crate) const WARNING: Style = foreground(229, 192, 123);
pub(crate) const OK: Style = foreground(152, 195, 121);
/// The line under text that has something wrong with it, in the color of its severity.
pub(crate) const fn underlined(severity: Style) -> Style {
    Style {
        underline: Some(Underline::Curly),
        underline_color: severity.foreground,
        ..Style::NONE
    }
}

/// What an overlay's choice that the cursor is on looks like.
pub(crate) const CHOSEN: Style = bold(background(52, 58, 84));
