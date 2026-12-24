use std::collections::VecDeque;

use wend_harness::{Choice, InputRequest, OptionKind, Reply, RunId};
use wend_term::{
    canvas::{Canvas, Element},
    frame::Rect,
    theme::Tag,
};
use wend_text::Mode;
use wend_ui::Handled;
use wend_widgets::window::{Fitted, Shape};

use super::{Overlay, Result, widgets::PromptChoices};
use crate::{
    config::{Config, Target},
    input::{
        action::{Action, OverlayAction, OverlayKind, PermissionAction},
        key::{Key, KeyCode},
    },
    output::{HarnessOutput, Output},
    text_box::StyledText,
};

const WIDTH: u8 = 75;
const MAX_HEIGHT: u16 = 18;
const MAX_HEADER_ROWS: u16 = 4;

/// Floating overlay that presents an agent's mid-run permission request as a [`PromptChoices`]
/// (`j`/`k` + `Enter` to answer, `Esc` to cancel).
///
/// After every public call `body` maintains its read-only invariants. `check_invariants` checks
/// them.
#[derive(Debug)]
pub(crate) struct PermissionOverlay {
    body: PromptChoices,
    pending: Option<(RunId, InputRequest)>,
    queued: VecDeque<(RunId, InputRequest)>,
    answer: Option<Output>,
}

impl PermissionOverlay {
    pub(crate) fn new(config: &Config) -> Result<Self> {
        let body = PromptChoices::new(
            config,
            Target::Overlay(OverlayKind::Permission),
            MAX_HEADER_ROWS,
        )?;
        let overlay = Self {
            body,
            pending: None,
            queued: VecDeque::new(),
            answer: None,
        };
        overlay.check_invariants();
        Ok(overlay)
    }

    pub(crate) fn open(&mut self, run: RunId, request: InputRequest) {
        if self.pending.is_some() {
            self.queued.push_back((run, request));
            self.refresh_header();
            self.check_invariants();
            return;
        }
        self.show_request(run, request);
        self.answer = None;
        self.check_invariants();
    }

    fn show_request(&mut self, run: RunId, request: InputRequest) {
        let mut styled = StyledText::new();
        for (index, option) in request.options.iter().enumerate() {
            if index > 0 {
                styled.newline();
            }
            let color = match option.kind {
                OptionKind::AllowOnce | OptionKind::AllowAlways => Tag::DiffAdded,
                OptionKind::RejectOnce | OptionKind::RejectAlways => Tag::Error,
                OptionKind::Other => Tag::Info,
            };
            styled.push_styled(&option.label, color);
        }
        if request.options.is_empty() {
            styled.push_styled("(no options — press Esc to cancel)", Tag::LineNumber);
        }
        self.body.set_choices_styled(&mut styled);
        self.pending = Some((run, request));
        self.refresh_header();
    }

    fn refresh_header(&mut self) {
        let Some((_, request)) = &self.pending else {
            return;
        };
        let mut styled = StyledText::new();
        styled.push_styled(&format!("[{:?}] ", request.kind), Tag::Warning);
        if !self.queued.is_empty() {
            styled.push_styled(
                &format!("(+{} queued) ", self.queued.len()),
                Tag::LineNumber,
            );
        }
        styled.push(&request.prompt);
        self.body.set_header_styled(&mut styled);
    }
}

impl Overlay for PermissionOverlay {
    fn title(&self) -> &'static str {
        "Permission"
    }

    fn footer_hint(&self) -> Option<&'static str> {
        Some("Enter reply · Esc cancel")
    }

    fn key_press(&mut self, key: Key, requests: &mut Vec<Action>) -> Result<Handled> {
        if key == Key::new(KeyCode::Esc)
            && self.body.mode() == Mode::Normal
            && !self.body.is_combo_pending()
            && !self.queued.is_empty()
        {
            if let Some((run, request)) = self.pending.take() {
                self.answer = Some(Output::Harness(HarnessOutput::ReplyPermission {
                    run,
                    reply: Reply {
                        id: request.id,
                        choice: Choice::Cancel,
                    },
                }));
            }
            if let Some((next_run, next_request)) = self.queued.pop_front() {
                self.show_request(next_run, next_request);
            }
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        let handled = self.body.key_press(key, requests);
        let picked = requests.iter().any(|action| {
            matches!(
                action,
                Action::Overlay(OverlayAction::Permission(PermissionAction::Pick))
            )
        });
        if !picked {
            self.check_invariants();
            return Ok(handled);
        }
        requests.retain(|action| {
            !matches!(
                action,
                Action::Overlay(OverlayAction::Permission(PermissionAction::Pick))
            )
        });
        if let Some((run, request)) = self.pending.take() {
            let choice = request
                .options
                .get(self.body.head_line())
                .map_or(Choice::Cancel, |option| Choice::Option(option.id.clone()));
            self.answer = Some(Output::Harness(HarnessOutput::ReplyPermission {
                run,
                reply: Reply {
                    id: request.id,
                    choice,
                },
            }));
        }
        if let Some((next_run, next_request)) = self.queued.pop_front() {
            self.show_request(next_run, next_request);
            self.check_invariants();
            return Ok(Handled::Consumed);
        }
        self.check_invariants();
        Ok(Handled::Close)
    }

    fn close(&mut self) -> Option<Output> {
        let cancelled = self.pending.take().map(|(run, request)| {
            Output::Harness(HarnessOutput::ReplyPermission {
                run,
                reply: Reply {
                    id: request.id,
                    choice: Choice::Cancel,
                },
            })
        });
        // Any remaining queued requests are dropped when the overlay is force-closed; interactive
        // Esc promotes queued items one by one in `key_press` instead of reaching `close`.
        self.queued.clear();
        self.check_invariants();
        cancelled
    }

    fn set_config(&mut self, config: &Config) -> Result<()> {
        self.body.set_config(config)?;
        self.check_invariants();
        Ok(())
    }

    fn take_output(&mut self) -> Option<Output> {
        self.answer.take()
    }

    fn shape(&self) -> Option<Shape> {
        Some(Shape::Content(Fitted {
            cols: WIDTH,
            rows: MAX_HEIGHT,
        }))
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        self.body.check_invariants();
        assert!(
            self.pending.is_some() || self.queued.is_empty(),
            "queued permission requests never remain when no active request is shown"
        );
    }
}

impl Element for PermissionOverlay {
    fn is_dirty(&self) -> bool {
        self.body.is_dirty()
    }

    fn rows(&mut self, cols: u16, max: u16) -> u16 {
        self.body.rows(cols, max)
    }

    fn render(&mut self, rect: Rect, canvas: &mut Canvas<'_>) {
        self.body.render(rect, canvas);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use wend_harness::{InputKind, InputOption, OptionKind, Orchestra, Task};
    use wend_term::frame::Area;

    use super::*;
    use crate::{input::key::KeyCode, probe};

    fn sample_run_id() -> RunId {
        let mut orchestra = Orchestra::new();
        let mut effects = Vec::new();
        orchestra.submit("agy", Task::new("test", Path::new(".")), &mut effects)
    }

    fn sample_request() -> InputRequest {
        InputRequest {
            id: "req-1".into(),
            kind: InputKind::Execute,
            prompt: "Run cargo test".into(),
            options: vec![
                InputOption {
                    id: "allow".into(),
                    label: "Allow once".into(),
                    kind: OptionKind::AllowOnce,
                },
                InputOption {
                    id: "deny".into(),
                    label: "Deny".into(),
                    kind: OptionKind::RejectOnce,
                },
            ]
            .into(),
        }
    }

    #[test]
    fn picking_an_option_emits_reply_and_closes() {
        let config = Config::default();
        let mut overlay = PermissionOverlay::new(&config).expect("default config builds overlay");
        overlay.open(sample_run_id(), sample_request());
        probe::draw(&mut overlay.body, Rect::new(0, 0, Area::new(80, 6)));

        let mut requests = Vec::new();
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Char('j')), &mut requests)
                .expect("moves down"),
            Handled::Consumed
        );
        assert_eq!(
            overlay
                .key_press(Key::new(KeyCode::Enter), &mut requests)
                .expect("picks option"),
            Handled::Close
        );
        assert!(matches!(
            overlay.take_output(),
            Some(Output::Harness(HarnessOutput::ReplyPermission {
                reply: Reply {
                    choice: Choice::Option(ref id),
                    ..
                },
                ..
            })) if &**id == "deny"
        ));
    }

    #[test]
    fn closing_without_picking_cancels_the_request() {
        let config = Config::default();
        let mut overlay = PermissionOverlay::new(&config).expect("default config builds overlay");
        overlay.open(sample_run_id(), sample_request());
        assert!(matches!(
            overlay.close(),
            Some(Output::Harness(HarnessOutput::ReplyPermission {
                reply: Reply {
                    choice: Choice::Cancel,
                    ..
                },
                ..
            }))
        ));
    }

    #[test]
    fn escape_after_a_combo_start_cancels_no_request() {
        let config = Config::default();
        let mut overlay = PermissionOverlay::new(&config).expect("default config builds overlay");
        overlay.open(sample_run_id(), sample_request());
        overlay.open(sample_run_id(), sample_request());
        let mut requests = Vec::new();

        for code in [KeyCode::Char('g'), KeyCode::Esc] {
            assert_eq!(
                overlay
                    .key_press(Key::new(code), &mut requests)
                    .expect("handles key"),
                Handled::Consumed
            );
        }
        assert!(overlay.take_output().is_none());
    }
}
