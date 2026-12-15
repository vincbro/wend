//! What the user does to the terminal, as the editor wants to hear it: a key, or a new size.
//!
//! Everything else the terminal reports is dropped here, so nobody else has to know about it.

use std::{
    io,
    time::{Duration, Instant},
};

use crossterm::event::{
    self, Event as CrosstermEvent, KeyCode as CrosstermKeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};

use crate::frame::Area;

/// A key with the modifiers held down with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub code: KeyCode,
    pub modifiers: Modifiers,
}

impl Key {
    #[must_use]
    pub fn new(code: KeyCode) -> Self {
        Self {
            code,
            modifiers: Modifiers::default(),
        }
    }

    /// The character the key types, none for a named key or one held with control or alt.
    #[must_use]
    pub fn character(self) -> Option<char> {
        match self.code {
            KeyCode::Char(character) if !self.modifiers.control && !self.modifiers.alt => {
                Some(character)
            }
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum KeyCode {
    Char(char),
    Enter,
    Esc,
    Backspace,
    Tab,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub struct Modifiers {
    pub alt: bool,
    pub control: bool,
    /// Never set on a `KeyCode::Char`, whose character already is the shifted one: `H`,
    /// not shift and `h`. The keymap binds characters that way, so shift is dropped from them.
    pub shift: bool,
}

/// Something the user did that the editor hears of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Key(Key),
    /// The terminal has this many columns and rows now.
    Resize(Area),
}

/// Waits for the next event the editor hears of, and skips what it has no use for.
///
/// # Errors
///
/// If the terminal can't be read, as when it is closed or detached.
pub fn read() -> io::Result<Event> {
    loop {
        if let Some(event) = from_crossterm(&event::read()?) {
            return Ok(event);
        }
    }
}

/// Waits for the next event the editor hears of, for at most `timeout` and for as long as it takes
/// when there is none. Returns none when the time ran out first, which is a time to do what was
/// waited to do.
///
/// # Errors
///
/// If the terminal can't be read, as when it is closed or detached.
pub fn read_timeout(timeout: Option<Duration>) -> io::Result<Option<Event>> {
    let Some(timeout) = timeout else {
        return read().map(Some);
    };
    let deadline = Instant::now() + timeout;
    loop {
        // An event that is there is read even when the time is already up
        if !event::poll(deadline.saturating_duration_since(Instant::now()))? {
            return Ok(None);
        }
        if let Some(event) = from_crossterm(&event::read()?) {
            return Ok(Some(event));
        }
    }
}

/// Turns a terminal event into an event of ours, none for the ones the editor has no use for.
fn from_crossterm(event: &CrosstermEvent) -> Option<Event> {
    match *event {
        CrosstermEvent::Resize(cols, rows) => Some(Event::Resize(Area::new(cols, rows))),
        CrosstermEvent::Key(key_event) if key_event.kind != KeyEventKind::Release => {
            key_from(key_event).map(Event::Key)
        }
        _ => None,
    }
}

fn key_from(key_event: KeyEvent) -> Option<Key> {
    let code = match key_event.code {
        CrosstermKeyCode::Backspace => KeyCode::Backspace,
        CrosstermKeyCode::Enter => KeyCode::Enter,
        CrosstermKeyCode::Esc => KeyCode::Esc,
        CrosstermKeyCode::Tab | CrosstermKeyCode::BackTab => KeyCode::Tab,
        CrosstermKeyCode::Char(c) => KeyCode::Char(c),
        _ => return None,
    };
    let is_shifted = key_event.modifiers.contains(KeyModifiers::SHIFT)
        || key_event.code == CrosstermKeyCode::BackTab;
    let modifiers = Modifiers {
        alt: key_event.modifiers.contains(KeyModifiers::ALT),
        control: key_event.modifiers.contains(KeyModifiers::CONTROL),
        // A character is already the shifted one, and the keymap binds it that way
        shift: is_shifted && !matches!(code, KeyCode::Char(_)),
    };
    Some(Key { code, modifiers })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key_event(code: CrosstermKeyCode, modifiers: KeyModifiers) -> KeyEvent {
        KeyEvent::new(code, modifiers)
    }

    #[test]
    fn shifted_characters_drop_shift() {
        let key = key_from(key_event(CrosstermKeyCode::Char('H'), KeyModifiers::SHIFT)).unwrap();
        assert_eq!(
            key,
            Key::new(KeyCode::Char('H')),
            "the keymap binds H, not shift and H"
        );
    }

    #[test]
    fn back_tab_is_shift_tab() {
        let key = key_from(key_event(CrosstermKeyCode::BackTab, KeyModifiers::SHIFT)).unwrap();
        assert_eq!(key.code, KeyCode::Tab);
        assert!(
            key.modifiers.shift,
            "shift stays on keys that aren't characters"
        );
    }

    #[test]
    fn control_stays_on_characters() {
        let key = key_from(key_event(
            CrosstermKeyCode::Char('s'),
            KeyModifiers::CONTROL,
        ))
        .unwrap();
        assert!(key.modifiers.control);
    }

    #[test]
    fn a_key_that_types_a_character_says_it_unless_control_or_alt_is_held() {
        assert_eq!(Key::new(KeyCode::Char('a')).character(), Some('a'));
        let held = Key {
            code: KeyCode::Char('a'),
            modifiers: Modifiers {
                control: true,
                ..Modifiers::default()
            },
        };
        assert_eq!(held.character(), None);
        assert_eq!(Key::new(KeyCode::Enter).character(), None);
    }

    #[test]
    fn resize_becomes_an_event() {
        assert_eq!(
            from_crossterm(&CrosstermEvent::Resize(80, 24)),
            Some(Event::Resize(Area::new(80, 24)))
        );
    }

    #[test]
    fn key_releases_are_dropped() {
        let mut release = key_event(CrosstermKeyCode::Char('j'), KeyModifiers::NONE);
        release.kind = KeyEventKind::Release;
        assert!(
            from_crossterm(&CrosstermEvent::Key(release)).is_none(),
            "or j would move twice"
        );
    }

    #[test]
    fn a_key_the_editor_has_no_use_for_is_dropped() {
        let up = key_event(CrosstermKeyCode::Up, KeyModifiers::NONE);
        assert!(from_crossterm(&CrosstermEvent::Key(up)).is_none());
    }
}
