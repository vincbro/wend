use wend_core::input::Input;
use wend_term::event::Event;

/// Turns what the user did to the terminal into an input for the editor.
pub(crate) fn to_input(event: Event) -> Input {
    match event {
        Event::Key(key) => Input::Key(key),
        Event::Resize(area) => Input::Resize(area),
    }
}

#[cfg(test)]
mod tests {
    use wend_term::{
        event::{Key, KeyCode},
        frame::Area,
    };

    use super::*;

    #[test]
    fn a_key_becomes_a_key_input() {
        let key = Key::new(KeyCode::Char('j'));

        assert!(matches!(to_input(Event::Key(key)), Input::Key(found) if found == key));
    }

    #[test]
    fn resize_becomes_an_input() {
        assert!(matches!(
            to_input(Event::Resize(Area::new(80, 24))),
            Input::Resize(Area { cols: 80, rows: 24 })
        ));
    }
}
