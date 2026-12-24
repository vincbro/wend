//! The messages as an overlay: the layer over all the others, which takes no keys.

use std::time::Duration;

use wend_ui::Handled;
use wend_widgets::notifications::{Notifications, Settings};

use super::{Overlay, Result};
use crate::{
    config::Config,
    input::{action::Action, key::Key},
    output::Output,
};

/// What the config says about the messages.
pub(super) fn settings(config: &Config) -> Settings {
    let (messages, animation) = (config.messages, config.animation);
    Settings {
        history: messages.history,
        info: Duration::from_secs(messages.info_seconds),
        warning: Duration::from_secs(messages.warning_seconds),
        error: Duration::from_secs(messages.error_seconds),
        motion: messages.motion,
        slide_in: animation.message_in.duration(),
        slide_out: animation.message_out.duration(),
        shift: animation.message_move.duration(),
    }
}

impl Overlay for Notifications {
    fn title(&self) -> &'static str {
        "Notifications"
    }

    fn key_press(&mut self, _key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        requests.clear();
        Ok(Handled::Ignored)
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.set_settings(settings(config));
        Ok(())
    }

    fn close(&mut self) -> Option<Output> {
        None
    }

    fn check_invariants(&self) {
        Self::check_invariants(self);
    }
}
