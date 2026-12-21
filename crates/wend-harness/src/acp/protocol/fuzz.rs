//! Drives `AcpProtocol` with random byte chunks, replies and exits to verify its invariants hold
//! and that `finish` always leaves the run ended.

use std::path::Path;

use proptest::{collection, prelude::*};

use super::AcpProtocol;
use crate::{Choice, Event, Exit, Protocol, Reply, Session, Task};

#[derive(Debug, Clone)]
enum Step {
    Feed(Vec<u8>),
    Reply(String, bool),
    SendPrompt(String),
    Cancel,
}

fn line() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        Just(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n".to_vec()),
        Just(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"s1\"}}\n".to_vec()),
        Just(b"{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n".to_vec()),
        Just(b"{\"jsonrpc\":\"2.0\",\"id\":2,\"error\":{\"code\":-1,\"message\":\"err\"}}\n".to_vec()),
        Just(b"{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"s1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"x\"}}}}\n".to_vec()),
        Just(b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"s1\",\"toolCall\":{\"toolCallId\":\"c1\"},\"options\":[{\"optionId\":\"ok\",\"name\":\"Allow\",\"kind\":\"allow_once\"}]}}\n".to_vec()),
        Just(b"not json\n".to_vec()),
        Just(b"{\"partial\":".to_vec()),
    ]
}

fn step() -> impl Strategy<Value = Step> {
    prop_oneof![
        4 => line().prop_map(Step::Feed),
        1 => (prop_oneof![Just("9".to_owned()), Just("other".to_owned())], any::<bool>())
            .prop_map(|(id, allow)| Step::Reply(id, allow)),
        1 => Just(Step::SendPrompt("follow up".to_owned())),
        1 => Just(Step::Cancel),
    ]
}

proptest! {
    #[test]
    fn random_sequences_never_break_invariants_and_finish_ends_the_run(
        steps in collection::vec(step(), 0..40),
        resume in any::<bool>(),
        with_model in any::<bool>(),
        exit_code in prop_oneof![Just(Exit::Code(0)), Just(Exit::Code(1)), Just(Exit::Killed)],
    ) {
        let mut task = Task::new("hi", Path::new("/work"));
        if resume {
            task.session = Session::Resume("s1".into());
        }
        if with_model {
            task.model = Some("m1".into());
        }
        let mut protocol = AcpProtocol::new(&task);
        let mut events = Vec::new();
        let mut outgoing = Vec::new();
        let mut failed = false;
        let mut finished_turn = false;

        protocol.start(&mut outgoing);
        for step in steps {
            events.clear();
            match step {
                Step::Feed(bytes) => protocol.feed(&bytes, &mut events, &mut outgoing),
                Step::Reply(id, allow) => {
                    let choice = if allow {
                        Choice::Option("ok".into())
                    } else {
                        Choice::Cancel
                    };
                    protocol.reply(Reply { id: id.into(), choice }, &mut outgoing);
                }
                Step::SendPrompt(prompt) => {
                    if protocol.send_prompt(&prompt, &mut outgoing) {
                        prop_assert!(!failed, "failed protocol never accepts prompts");
                        finished_turn = false;
                    }
                }
                Step::Cancel => protocol.cancel(&mut outgoing),
            }
            for event in &events {
                match event {
                    Event::Finished { .. } => {
                        prop_assert!(!failed, "failed protocol never finishes");
                        finished_turn = true;
                    }
                    Event::Failed(_) => {
                        prop_assert!(!failed, "a run fails at most once");
                        failed = true;
                    }
                    _ => {}
                }
            }
        }

        protocol.finish(exit_code, b"", &mut events);
        let ended_now = events
            .iter()
            .any(|event| matches!(event, Event::Finished { .. } | Event::Failed(_)));
        prop_assert!(
            failed || finished_turn || ended_now,
            "after finish the run has ended"
        );
    }
}
