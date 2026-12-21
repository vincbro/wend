//! Sans-IO ACP probe that runs `initialize` -> `session/new` to discover available models and
//! reasoning levels without sending a prompt.

use std::path::Path;

use agent_client_protocol_schema::v1::NewSessionResponse;

use crate::{
    Lines, ModelGroup,
    acp::wire::{self, Incoming},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProbeState {
    Unstarted,
    Initializing,
    CreatingSession,
    Done,
}

/// Outcome of feeding bytes into [`AcpModelProbe`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProbeOutcome {
    Pending,
    Ready(Box<[ModelGroup]>),
    Failed(Box<str>),
}

/// Lightweight sans-IO state machine for discovering an ACP runner's model catalog.
#[derive(Debug)]
pub struct AcpModelProbe {
    directory: Box<Path>,
    lines: Lines,
    state: ProbeState,
}

impl AcpModelProbe {
    #[must_use]
    pub fn new(directory: &Path) -> Self {
        Self {
            directory: directory.into(),
            lines: Lines::new(),
            state: ProbeState::Unstarted,
        }
    }

    /// Writes the initial `initialize` JSON-RPC line into `outgoing`.
    pub fn start(&mut self, outgoing: &mut Vec<u8>) {
        if self.state != ProbeState::Unstarted {
            return;
        }
        wire::write_initialize(1, outgoing);
        self.state = ProbeState::Initializing;
    }

    /// Feeds stdout bytes from the ACP child process and returns the probe outcome.
    pub fn feed(&mut self, bytes: &[u8], outgoing: &mut Vec<u8>) -> ProbeOutcome {
        if self.state == ProbeState::Done {
            return ProbeOutcome::Pending;
        }
        let mut outcome = ProbeOutcome::Pending;
        let mut raw_lines = Vec::new();
        self.lines.feed(bytes, |line| raw_lines.push(line.to_vec()));
        for line in raw_lines {
            outcome = self.handle_line(&line, outgoing);
            if !matches!(outcome, ProbeOutcome::Pending) {
                break;
            }
        }
        outcome
    }

    fn handle_line(&mut self, line: &[u8], outgoing: &mut Vec<u8>) -> ProbeOutcome {
        let Ok(message) = serde_json::from_slice::<Incoming>(line) else {
            return ProbeOutcome::Pending;
        };
        let Some(id) = message.id.and_then(|value| value.as_u64()) else {
            return ProbeOutcome::Pending;
        };
        if let Some(err) = message.error {
            self.state = ProbeState::Done;
            return ProbeOutcome::Failed(
                format!("ACP error ({}): {}", i32::from(err.code), err.message).into(),
            );
        }
        match (self.state, id) {
            (ProbeState::Initializing, 1) => {
                wire::write_session_new(2, &self.directory, &[], outgoing);
                self.state = ProbeState::CreatingSession;
                ProbeOutcome::Pending
            }
            (ProbeState::CreatingSession, 2) => {
                self.state = ProbeState::Done;
                let parsed = message
                    .result
                    .and_then(|value| serde_json::from_value::<NewSessionResponse>(value).ok());
                let Some(response) = parsed else {
                    return ProbeOutcome::Failed(
                        "ACP session/new returned invalid response".into(),
                    );
                };
                let groups = response
                    .config_options
                    .as_deref()
                    .map(wire::extract_model_groups)
                    .unwrap_or_default();
                ProbeOutcome::Ready(groups)
            }
            _ => ProbeOutcome::Pending,
        }
    }
}
