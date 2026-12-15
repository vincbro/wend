//! How a cell is drawn: the colors, the modifiers and the underline the terminal is told to use.
//!
//! The types hold crossterm's values in private fields and can only be made from what wend
//! supports, so there is one definition of each thing and no table that has to be kept in step
//! with another. A [`Style`] is both the style of a cell, where a field left out is the
//! terminal's default, and a layer of a theme, where it shows through from the layer below.

use std::fmt;

use crossterm::style::{Attribute, Color as CrosstermColor};
use serde::{
    Deserialize, Deserializer,
    de::{Error as _, SeqAccess, Visitor},
};

/// A color: an entry of the terminal's palette, or a true color. The terminal's default is no
/// color at all, which a [`Style`] says with `None`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Color(CrosstermColor);

impl Color {
    #[must_use]
    pub const fn rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(CrosstermColor::Rgb {
            r: red,
            g: green,
            b: blue,
        })
    }

    /// Entry `index` of the terminal's 256 colors.
    #[must_use]
    pub const fn indexed(index: u8) -> Self {
        Self(CrosstermColor::AnsiValue(index))
    }

    pub(crate) const fn to_crossterm(self) -> CrosstermColor {
        self.0
    }
}

/// Reads a color as a theme file writes it: `#rrggbb`.
impl<'de> Deserialize<'de> for Color {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        let digits = text
            .strip_prefix('#')
            .filter(|digits| digits.len() == 6 && digits.chars().all(|c| c.is_ascii_hexdigit()))
            .ok_or_else(|| D::Error::custom(format!("`{text}` is not a color like #c9c7cd")))?;
        let channel = |range| u8::from_str_radix(&digits[range], 16).map_err(D::Error::custom);
        Ok(Self::rgb(channel(0..2)?, channel(2..4)?, channel(4..6)?))
    }
}

/// The text attributes a cell can be drawn with, kept as bits so a layer can add its own to
/// the ones below it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Modifiers(u8);

impl Modifiers {
    pub const NONE: Self = Self(0);
    pub const BOLD: Self = Self(1);
    pub const DIM: Self = Self(1 << 1);
    pub const ITALIC: Self = Self(1 << 2);
    pub const UNDERLINE: Self = Self(1 << 3);
    pub const STRIKETHROUGH: Self = Self(1 << 4);

    /// Every modifier with the name a theme file gives it, the terminal attribute that turns it on
    /// and the one that turns it off. This is the one place that says what a modifier is. Bold
    /// and dim share the attribute that turns them off.
    pub const ALL: [(&'static str, Self, Attribute, Attribute); 5] = [
        (
            "bold",
            Self::BOLD,
            Attribute::Bold,
            Attribute::NormalIntensity,
        ),
        ("dim", Self::DIM, Attribute::Dim, Attribute::NormalIntensity),
        (
            "italic",
            Self::ITALIC,
            Attribute::Italic,
            Attribute::NoItalic,
        ),
        (
            "underline",
            Self::UNDERLINE,
            Attribute::Underlined,
            Attribute::NoUnderline,
        ),
        (
            "strikethrough",
            Self::STRIKETHROUGH,
            Attribute::CrossedOut,
            Attribute::NotCrossedOut,
        ),
    ];

    #[must_use]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    #[must_use]
    pub const fn contains(self, other: Self) -> bool {
        self.0 & other.0 == other.0
    }

    /// Whether any modifier is in both.
    #[must_use]
    pub const fn intersects(self, other: Self) -> bool {
        self.0 & other.0 != 0
    }

    /// These modifiers except the ones in `other`.
    #[must_use]
    pub const fn without(self, other: Self) -> Self {
        Self(self.0 & !other.0)
    }

    /// The modifier called `name`, if there is one.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(known, ..)| *known == name)
            .map(|(_, modifier, ..)| modifier)
    }

    /// The terminal attributes that switch these modifiers on.
    pub(crate) fn attributes(self) -> impl Iterator<Item = Attribute> {
        Self::ALL
            .into_iter()
            .filter(move |(_, modifier, ..)| self.contains(*modifier))
            .map(|(_, _, attribute, _)| attribute)
    }
}

/// Reads the list of names a theme file gives modifiers.
struct ModifierNames;

impl<'de> Visitor<'de> for ModifierNames {
    type Value = Modifiers;

    fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a list of bold, dim, italic, underline and strikethrough")
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut names: A) -> Result<Modifiers, A::Error> {
        let mut modifiers = Modifiers::NONE;
        while let Some(name) = names.next_element::<String>()? {
            let modifier = Modifiers::named(&name)
                .ok_or_else(|| A::Error::custom(format!("unknown modifier `{name}`")))?;
            modifiers = modifiers.union(modifier);
        }
        Ok(modifiers)
    }
}

impl<'de> Deserialize<'de> for Modifiers {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_seq(ModifierNames)
    }
}

/// The kind of line under a cell, in place of the one the `underline` modifier draws.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Underline {
    Line,
    Double,
    Curly,
    Dotted,
    Dashed,
}

impl Underline {
    /// Every kind with the name a theme file gives it and the terminal attribute that draws it.
    const ALL: [(&'static str, Self, Attribute); 5] = [
        ("line", Self::Line, Attribute::Underlined),
        ("double", Self::Double, Attribute::DoubleUnderlined),
        ("curly", Self::Curly, Attribute::Undercurled),
        ("dotted", Self::Dotted, Attribute::Underdotted),
        ("dashed", Self::Dashed, Attribute::Underdashed),
    ];

    /// The underline called `name`, if there is one.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|(known, ..)| *known == name)
            .map(|(_, kind, _)| kind)
    }

    pub(crate) fn attribute(self) -> Attribute {
        Self::ALL
            .into_iter()
            .find(|(_, kind, _)| *kind == self)
            .map(|(.., attribute)| attribute)
            .expect("every kind is in the table")
    }
}

impl<'de> Deserialize<'de> for Underline {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::named(&name).ok_or_else(|| D::Error::custom(format!("unknown underline `{name}`")))
    }
}

/// How a cell is drawn, or what one layer of a theme changes about it. A field left out is the
/// terminal's default in a cell and shows through from the layers below in a layer, so a layer
/// can say only "bold" or only "a background".
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Style {
    pub foreground: Option<Color>,
    pub background: Option<Color>,
    pub modifiers: Modifiers,
    pub underline: Option<Underline>,
    /// The color of the line alone, the foreground's when none is set.
    pub underline_color: Option<Color>,
}

impl Style {
    /// A style that changes nothing.
    pub const NONE: Self = Self {
        foreground: None,
        background: None,
        modifiers: Modifiers::NONE,
        underline: None,
        underline_color: None,
    };

    /// Lays `top` over this style: a field `top` sets wins, one it leaves out shows through,
    /// and the modifiers of both stay on.
    #[must_use]
    pub fn over(self, top: Self) -> Self {
        Self {
            foreground: top.foreground.or(self.foreground),
            background: top.background.or(self.background),
            modifiers: self.modifiers.union(top.modifiers),
            underline: top.underline.or(self.underline),
            underline_color: top.underline_color.or(self.underline_color),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_union_keeps_both_sets() {
        let both = Modifiers::BOLD.union(Modifiers::ITALIC);

        assert!(both.contains(Modifiers::BOLD), "from the left");
        assert!(both.contains(Modifiers::ITALIC), "from the right");
        assert!(!both.contains(Modifiers::UNDERLINE), "never added");
    }

    #[test]
    fn attributes_lists_what_is_on() {
        let both = Modifiers::BOLD.union(Modifiers::ITALIC);

        assert_eq!(
            both.attributes().collect::<Vec<_>>(),
            [Attribute::Bold, Attribute::Italic]
        );
        assert_eq!(Modifiers::NONE.attributes().count(), 0, "nothing is on");
    }

    #[test]
    fn every_modifier_has_its_own_bit_and_name() {
        let mut seen = Modifiers::NONE;
        for (name, modifier, ..) in Modifiers::ALL {
            assert!(!seen.contains(modifier), "{name} shares a bit");
            assert_eq!(Modifiers::named(name), Some(modifier));
            seen = seen.union(modifier);
        }
    }

    #[test]
    fn every_underline_is_found_by_its_name_and_has_an_attribute() {
        for (name, kind, attribute) in Underline::ALL {
            assert_eq!(Underline::named(name), Some(kind));
            assert_eq!(kind.attribute(), attribute);
        }
    }

    #[test]
    fn a_layer_over_another_keeps_what_it_leaves_out() {
        let bottom = Style {
            foreground: Some(Color::rgb(1, 2, 3)),
            background: Some(Color::rgb(4, 5, 6)),
            modifiers: Modifiers::BOLD,
            ..Style::default()
        };
        let top = Style {
            background: Some(Color::rgb(7, 8, 9)),
            modifiers: Modifiers::ITALIC,
            ..Style::default()
        };

        let both = bottom.over(top);

        assert_eq!(both.foreground, bottom.foreground, "shows through");
        assert_eq!(both.background, top.background, "the top wins");
        assert_eq!(both.modifiers, Modifiers::BOLD.union(Modifiers::ITALIC));
    }
}
