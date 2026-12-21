//! Sans-IO state machine for one ACP run over stdio.

use std::collections::HashMap;

use agent_client_protocol_schema::v1::{
    Error as AcpError, NewSessionResponse, PromptResponse, RequestPermissionRequest,
    SessionNotification, SessionUpdate, StopReason, ToolCallStatus, ToolCallUpdate,
};
use serde_json::Value;

use crate::{
    Event, Exit, Lines, Protocol, Reply, Session, Task,
    acp::wire::{self, Incoming},
};

#[derive(Debug, Clone, PartialEq, Eq)]
enum State {
    Unstarted,
    Initializing {
        request_id: u64,
    },
    CreatingSession {
        request_id: u64,
    },
    LoadingSession {
        request_id: u64,
    },
    ConfiguringModel {
        request_id: u64,
        session_id: Box<str>,
        thought_level: Option<Box<str>>,
    },
    ConfiguringThoughtLevel {
        request_id: u64,
        session_id: Box<str>,
    },
    Prompting {
        request_id: u64,
        session_id: Box<str>,
    },
    /// A turn has finished and the session remains warm for follow-up prompts.
    Ready {
        session_id: Box<str>,
    },
    Ended,
}

/// Drives ACP turns from `initialize` through `session/prompt` to completion, keeping the session
/// warm in `Ready` after a turn finishes so follow-up prompts can reuse it.
///
/// Invariants that hold after every public call:
/// - `next_id` is strictly greater than any `request_id` held in `state`.
/// - When `state` is `Ready` or `Ended`, `pending_inputs` is empty.
/// - Once `state` is `Ended`, no further events or requests are emitted.
#[derive(Debug)]
pub(crate) struct AcpProtocol {
    task: Task,
    lines: Lines,
    state: State,
    next_id: u64,
    reply: String,
    pending_inputs: HashMap<Box<str>, Value>,
}

impl AcpProtocol {
    pub(crate) fn new(task: &Task) -> Self {
        let protocol = Self {
            task: task.clone(),
            lines: Lines::new(),
            state: State::Unstarted,
            next_id: 1,
            reply: String::new(),
            pending_inputs: HashMap::new(),
        };
        protocol.check_invariants();
        protocol
    }

    fn next_request_id(&mut self) -> u64 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }

    fn fail(&mut self, message: Box<str>, events: &mut Vec<Event>) {
        self.state = State::Ended;
        self.pending_inputs.clear();
        events.push(Event::Failed(message));
    }

    fn handle_line(&mut self, line: &[u8], events: &mut Vec<Event>, outgoing: &mut Vec<u8>) {
        if matches!(self.state, State::Ended | State::Ready { .. }) {
            return;
        }
        let Ok(message) = serde_json::from_slice::<Incoming>(line) else {
            return;
        };
        if let Some(method) = message.method {
            self.handle_agent_message(&method, message.id, message.params, events, outgoing);
            return;
        }
        let Some(id) = message.id.and_then(|value| value.as_u64()) else {
            return;
        };
        self.handle_response(id, message.result, message.error, events, outgoing);
    }

    fn handle_agent_message(
        &mut self,
        method: &str,
        id: Option<Value>,
        params: Option<Value>,
        events: &mut Vec<Event>,
        outgoing: &mut Vec<u8>,
    ) {
        match (method, id) {
            ("session/update", None) => self.handle_update(params, events),
            ("session/request_permission", Some(rpc_id)) => {
                self.handle_permission_request(rpc_id, params, events);
            }
            (_, Some(rpc_id)) => wire::write_method_not_found(&rpc_id, method, outgoing),
            (_, None) => {}
        }
    }

    fn handle_update(&mut self, params: Option<Value>, events: &mut Vec<Event>) {
        let Some(params) = params else {
            return;
        };
        let Ok(notification) = serde_json::from_value::<SessionNotification>(params) else {
            return;
        };
        let loading = matches!(self.state, State::LoadingSession { .. });
        match notification.update {
            SessionUpdate::AgentMessageChunk(_)
            | SessionUpdate::AgentThoughtChunk(_)
            | SessionUpdate::ToolCall(_)
            | SessionUpdate::ToolCallUpdate(_)
                if loading => {}
            SessionUpdate::AgentMessageChunk(chunk) => {
                if let Some(text) = wire::content_text(chunk.content) {
                    self.reply.push_str(&text);
                    events.push(Event::Text(text));
                }
            }
            SessionUpdate::AgentThoughtChunk(chunk) => {
                if let Some(text) = wire::content_text(chunk.content) {
                    events.push(Event::Thinking(text));
                }
            }
            SessionUpdate::ToolCall(call) => events.push(Event::Tool {
                id: call.tool_call_id.0.as_ref().into(),
                name: call.title.into(),
                input: wire::value_to_text(call.raw_input),
            }),
            SessionUpdate::ToolCallUpdate(update) => emit_tool_result(update, events),
            SessionUpdate::SubagentUpdate(update) => {
                if let Some((id, title, state)) = wire::to_subagent_event(update) {
                    events.push(Event::Subagent { id, title, state });
                }
            }
            SessionUpdate::UsageUpdate(update) => {
                events.push(Event::Usage(wire::to_usage(&update)));
            }
            _ => {}
        }
    }

    fn handle_permission_request(
        &mut self,
        rpc_id: Value,
        params: Option<Value>,
        events: &mut Vec<Event>,
    ) {
        let Some(parsed) =
            params.and_then(|value| serde_json::from_value::<RequestPermissionRequest>(value).ok())
        else {
            return;
        };
        let key: Box<str> = rpc_id.to_string().into();
        let request = wire::to_input_request(&key, parsed);
        self.pending_inputs.insert(key, rpc_id);
        events.push(Event::NeedsInput(request));
    }

    fn handle_response(
        &mut self,
        id: u64,
        result: Option<Value>,
        error: Option<AcpError>,
        events: &mut Vec<Event>,
        outgoing: &mut Vec<u8>,
    ) {
        let matches = match &self.state {
            State::Initializing { request_id }
            | State::CreatingSession { request_id }
            | State::LoadingSession { request_id }
            | State::ConfiguringModel { request_id, .. }
            | State::ConfiguringThoughtLevel { request_id, .. }
            | State::Prompting { request_id, .. } => *request_id == id,
            State::Unstarted | State::Ready { .. } | State::Ended => false,
        };
        if !matches {
            return;
        }
        if let Some(err) = error {
            self.fail(
                format!("ACP error ({}): {}", i32::from(err.code), err.message).into(),
                events,
            );
            return;
        }
        let state = self.state.clone();
        match state {
            State::Initializing { .. } => self.after_initialize(outgoing),
            State::CreatingSession { .. } | State::LoadingSession { .. } => {
                self.after_session_open(result, events, outgoing);
            }
            State::ConfiguringModel {
                session_id,
                thought_level,
                ..
            } => {
                if let Some(level) = thought_level {
                    let request_id = self.next_request_id();
                    wire::write_set_config_option(
                        request_id,
                        &session_id,
                        "thought_level",
                        &level,
                        outgoing,
                    );
                    self.state = State::ConfiguringThoughtLevel {
                        request_id,
                        session_id,
                    };
                } else {
                    let prompt = self.task.prompt.clone();
                    self.dispatch_prompt(&session_id, &prompt, outgoing);
                }
            }
            State::ConfiguringThoughtLevel { session_id, .. } => {
                let prompt = self.task.prompt.clone();
                self.dispatch_prompt(&session_id, &prompt, outgoing);
            }
            State::Prompting { session_id, .. } => self.after_prompt(session_id, result, events),
            State::Unstarted | State::Ready { .. } | State::Ended => {}
        }
    }

    fn after_initialize(&mut self, outgoing: &mut Vec<u8>) {
        let request_id = self.next_request_id();
        match &self.task.session {
            Session::New => {
                wire::write_session_new(
                    request_id,
                    &self.task.directory,
                    &self.task.mcp_servers,
                    outgoing,
                );
                self.state = State::CreatingSession { request_id };
            }
            Session::Resume(session_id) => {
                wire::write_session_load(
                    request_id,
                    session_id,
                    &self.task.directory,
                    &self.task.mcp_servers,
                    outgoing,
                );
                self.state = State::LoadingSession { request_id };
            }
        }
    }

    fn after_session_open(
        &mut self,
        result: Option<Value>,
        events: &mut Vec<Event>,
        outgoing: &mut Vec<u8>,
    ) {
        let session_id: Box<str> = match &self.task.session {
            Session::Resume(session_id) => session_id.clone(),
            Session::New => {
                let parsed = result
                    .and_then(|value| serde_json::from_value::<NewSessionResponse>(value).ok());
                let Some(opened) = parsed else {
                    self.fail("ACP session/new returned no sessionId".into(), events);
                    return;
                };
                opened.session_id.0.as_ref().into()
            }
        };
        events.push(Event::Started {
            session: session_id.clone(),
        });
        if let Some(raw_model) = self.task.model.clone() {
            let (model_id, thought_level) = crate::split_model_override(&raw_model);
            let request_id = self.next_request_id();
            wire::write_set_model(request_id, &session_id, model_id, outgoing);
            self.state = State::ConfiguringModel {
                request_id,
                session_id,
                thought_level: thought_level.map(Box::from),
            };
        } else {
            let prompt = self.task.prompt.clone();
            self.dispatch_prompt(&session_id, &prompt, outgoing);
        }
    }

    fn dispatch_prompt(&mut self, session_id: &str, prompt: &str, outgoing: &mut Vec<u8>) {
        let request_id = self.next_request_id();
        wire::write_prompt(request_id, session_id, prompt, outgoing);
        self.state = State::Prompting {
            request_id,
            session_id: session_id.into(),
        };
    }

    fn after_prompt(
        &mut self,
        session_id: Box<str>,
        result: Option<Value>,
        events: &mut Vec<Event>,
    ) {
        let parsed = result.and_then(|value| serde_json::from_value::<PromptResponse>(value).ok());
        let Some(prompt_result) = parsed else {
            self.fail("ACP session/prompt returned no stopReason".into(), events);
            return;
        };
        match prompt_result.stop_reason {
            StopReason::EndTurn | StopReason::MaxTokens | StopReason::MaxTurnRequests => {
                self.state = State::Ready { session_id };
                self.pending_inputs.clear();
                events.push(Event::Finished {
                    reply: self.reply.as_str().into(),
                });
            }
            StopReason::Refusal => self.fail("ACP prompt refused".into(), events),
            StopReason::Cancelled => self.fail("ACP prompt cancelled".into(), events),
            _ => self.fail("ACP prompt stopped unexpectedly".into(), events),
        }
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        match &self.state {
            State::Unstarted => {}
            State::Initializing { request_id }
            | State::CreatingSession { request_id }
            | State::LoadingSession { request_id }
            | State::ConfiguringModel { request_id, .. }
            | State::ConfiguringThoughtLevel { request_id, .. }
            | State::Prompting { request_id, .. } => {
                assert!(
                    self.next_id > *request_id,
                    "next_id must stay strictly ahead of any in-flight request id"
                );
            }
            State::Ready { .. } | State::Ended => {
                assert!(
                    self.pending_inputs.is_empty(),
                    "an idle or ended run keeps no unanswered input requests"
                );
            }
        }
    }
}

impl Protocol for AcpProtocol {
    fn start(&mut self, outgoing: &mut Vec<u8>) {
        outgoing.clear();
        if self.state != State::Unstarted {
            self.check_invariants();
            return;
        }
        let request_id = self.next_request_id();
        wire::write_initialize(request_id, outgoing);
        self.state = State::Initializing { request_id };
        self.check_invariants();
    }

    fn feed(&mut self, bytes: &[u8], events: &mut Vec<Event>, outgoing: &mut Vec<u8>) {
        events.clear();
        outgoing.clear();
        let mut lines_buf = Vec::new();
        self.lines.feed(bytes, |line| lines_buf.push(line.to_vec()));
        for line in lines_buf {
            self.handle_line(&line, events, outgoing);
        }
        self.check_invariants();
    }

    fn reply(&mut self, reply: Reply, outgoing: &mut Vec<u8>) {
        outgoing.clear();
        if matches!(self.state, State::Ended | State::Ready { .. }) {
            self.check_invariants();
            return;
        }
        if let Some(rpc_id) = self.pending_inputs.remove(&reply.id) {
            wire::write_permission_reply(&rpc_id, &reply.choice, outgoing);
        }
        self.check_invariants();
    }

    fn send_prompt(&mut self, prompt: &str, outgoing: &mut Vec<u8>) -> bool {
        outgoing.clear();
        let State::Ready { session_id } = &self.state else {
            self.check_invariants();
            return false;
        };
        let session_id = session_id.clone();
        self.reply.clear();
        self.dispatch_prompt(&session_id, prompt, outgoing);
        self.check_invariants();
        true
    }

    fn cancel(&mut self, outgoing: &mut Vec<u8>) {
        outgoing.clear();
        if let State::Prompting { session_id, .. } = &self.state {
            wire::write_cancel(session_id, outgoing);
        }
        self.check_invariants();
    }

    fn finish(&mut self, exit: Exit, stderr: &[u8], events: &mut Vec<Event>) {
        events.clear();
        let mut lines_buf = Vec::new();
        self.lines.finish(|line| lines_buf.push(line.to_vec()));
        let mut ignored_outgoing = Vec::new();
        for line in lines_buf {
            self.handle_line(&line, events, &mut ignored_outgoing);
        }
        match &self.state {
            State::Ended => {}
            State::Ready { .. } => {
                self.state = State::Ended;
            }
            State::Unstarted
            | State::Initializing { .. }
            | State::CreatingSession { .. }
            | State::LoadingSession { .. }
            | State::ConfiguringModel { .. }
            | State::ConfiguringThoughtLevel { .. }
            | State::Prompting { .. } => {
                let reason = format_exit(exit, stderr);
                self.fail(reason.into(), events);
            }
        }
        self.check_invariants();
    }
}

fn emit_tool_result(update: ToolCallUpdate, events: &mut Vec<Event>) {
    let is_error = match update.fields.status {
        Some(ToolCallStatus::Completed) => false,
        Some(ToolCallStatus::Failed) => true,
        _ => return,
    };
    events.push(Event::ToolResult {
        id: update.tool_call_id.0.as_ref().into(),
        output: wire::tool_output_text(update.fields.raw_output, update.fields.content),
        is_error,
    });
}

fn format_exit(exit: Exit, stderr: &[u8]) -> String {
    let how = match exit {
        Exit::Code(code) => format!("exited with code {code}"),
        Exit::Killed => "was killed".into(),
    };
    let tail = String::from_utf8_lossy(stderr);
    let tail = tail.trim();
    if tail.is_empty() {
        format!("ACP agent {how} before finishing")
    } else {
        format!("ACP agent {how}: {tail}")
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::{Choice, OptionKind, SubagentState};

    fn task() -> Task {
        Task::new("say hi", Path::new("/work"))
    }

    fn outgoing_json(outgoing: &[u8]) -> Value {
        serde_json::from_slice(outgoing).expect("outgoing line is JSON")
    }

    #[test]
    fn full_turn_streams_thinking_tools_subagents_text_and_finishes() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        assert_eq!(outgoing_json(&outgoing)["method"], "initialize");

        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );
        assert_eq!(outgoing_json(&outgoing)["method"], "session/new");

        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"sess-1\"}}\n",
            &mut events,
            &mut outgoing,
        );
        assert_eq!(
            events,
            [Event::Started {
                session: "sess-1".into()
            }]
        );
        assert_eq!(outgoing_json(&outgoing)["method"], "session/prompt");

        let stream = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-1\",\"update\":{\"sessionUpdate\":\"agent_thought_chunk\",\"content\":{\"type\":\"text\",\"text\":\"thinking\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-1\",\"update\":{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"t1\",\"title\":\"Read main.rs\",\"rawInput\":{\"path\":\"main.rs\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-1\",\"update\":{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"t1\",\"status\":\"completed\",\"rawOutput\":\"fn main() {}\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-1\",\"update\":{\"sessionUpdate\":\"subagent_update\",\"sessionId\":\"child-1\",\"title\":\"Researcher\",\"state\":{\"state\":\"running\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"hi\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n",
        );
        protocol.feed(stream.as_bytes(), &mut events, &mut outgoing);
        assert_eq!(outgoing, b"");
        assert_eq!(
            events,
            [
                Event::Thinking("thinking".into()),
                Event::Tool {
                    id: "t1".into(),
                    name: "Read main.rs".into(),
                    input: "{\"path\":\"main.rs\"}".into(),
                },
                Event::ToolResult {
                    id: "t1".into(),
                    output: "fn main() {}".into(),
                    is_error: false,
                },
                Event::Subagent {
                    id: "child-1".into(),
                    title: Some("Researcher".into()),
                    state: SubagentState::Running,
                },
                Event::Text("hi".into()),
                Event::Finished { reply: "hi".into() },
            ]
        );

        protocol.finish(Exit::Code(0), b"", &mut events);
        assert_eq!(events, []);
    }

    #[test]
    fn permission_request_emits_needs_input_and_writes_reply() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"s1\"}}\n",
            &mut events,
            &mut outgoing,
        );
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":9,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"s1\",\"toolCall\":{\"toolCallId\":\"c1\",\"title\":\"Edit lib.rs\"},\"options\":[{\"optionId\":\"allow-1\",\"name\":\"Allow once\",\"kind\":\"allow_once\"}]}}\n",
            &mut events,
            &mut outgoing,
        );

        let [Event::NeedsInput(request)] = events.as_slice() else {
            panic!("expected NeedsInput, got {events:?}");
        };
        assert_eq!(&*request.id, "9");
        assert_eq!(&*request.prompt, "Edit lib.rs");
        assert_eq!(request.options[0].kind, OptionKind::AllowOnce);

        protocol.reply(
            Reply {
                id: request.id.clone(),
                choice: Choice::Option("allow-1".into()),
            },
            &mut outgoing,
        );
        let sent = outgoing_json(&outgoing);
        assert_eq!(sent["id"], 9);
        assert_eq!(sent["result"]["outcome"]["outcome"], "selected");
        assert_eq!(sent["result"]["outcome"]["optionId"], "allow-1");
    }

    #[test]
    fn resume_sends_session_load_and_model_sets_config_option() {
        let mut task = task();
        task.session = Session::Resume("prev-1".into());
        task.model = Some("gemini-pro".into());

        let mut protocol = AcpProtocol::new(&task);
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );
        let load = outgoing_json(&outgoing);
        assert_eq!(load["method"], "session/load");
        assert_eq!(load["params"]["sessionId"], "prev-1");

        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n",
            &mut events,
            &mut outgoing,
        );
        assert_eq!(
            events,
            [Event::Started {
                session: "prev-1".into()
            }]
        );
        let set_model = outgoing_json(&outgoing);
        assert_eq!(set_model["method"], "session/set_config_option");
        assert_eq!(set_model["params"]["value"], "gemini-pro");

        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{}}\n",
            &mut events,
            &mut outgoing,
        );
        assert_eq!(outgoing_json(&outgoing)["method"], "session/prompt");
    }

    #[test]
    fn rpc_error_fails_the_run_immediately() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"error\":{\"code\":-32603,\"message\":\"boom\"}}\n",
            &mut events,
            &mut outgoing,
        );
        assert_eq!(events, [Event::Failed("ACP error (-32603): boom".into())]);
    }

    #[test]
    fn premature_exit_fails_with_stderr() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.finish(Exit::Code(2), b"not logged in\n", &mut events);
        let [Event::Failed(why)] = events.as_slice() else {
            panic!("expected Failed, got {events:?}");
        };
        assert!(
            why.contains("code 2") && why.contains("not logged in"),
            "{why}"
        );
    }

    #[test]
    fn mcp_servers_are_included_in_session_new() {
        let mut task = task();
        task.mcp_servers = [crate::McpServer {
            name: "wend".into(),
            command: "/usr/local/bin/wend".into(),
            args: ["mcp".into(), "--root".into(), "/work".into()].into(),
        }]
        .into();

        let mut protocol = AcpProtocol::new(&task);
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );

        let sent = outgoing_json(&outgoing);
        assert_eq!(sent["method"], "session/new");
        let servers = sent["params"]["mcpServers"]
            .as_array()
            .expect("mcpServers array");
        assert_eq!(servers.len(), 1);
        assert_eq!(servers[0]["name"], "wend");
        assert_eq!(servers[0]["command"], "/usr/local/bin/wend");
        assert_eq!(
            servers[0]["args"],
            serde_json::json!(["mcp", "--root", "/work"])
        );
    }

    #[test]
    fn replay_updates_are_suppressed_while_loading_session() {
        let mut task = task();
        task.session = Session::Resume("prev-1".into());

        let mut protocol = AcpProtocol::new(&task);
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );

        let replay = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"prev-1\",\"update\":{\"sessionUpdate\":\"agent_thought_chunk\",\"content\":{\"type\":\"text\",\"text\":\"old thought\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"prev-1\",\"update\":{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"old-t1\",\"title\":\"Old read\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"prev-1\",\"update\":{\"sessionUpdate\":\"tool_call_update\",\"toolCallId\":\"old-t1\",\"status\":\"completed\",\"rawOutput\":\"old\"}}}\n",
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"prev-1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"old reply\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n",
        );
        protocol.feed(replay.as_bytes(), &mut events, &mut outgoing);
        assert_eq!(
            events,
            [Event::Started {
                session: "prev-1".into()
            }],
            "replayed history chunks are suppressed while loading"
        );

        // New turn output after session/load finishes streams normally without old reply text
        let live = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"prev-1\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"fresh\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n",
        );
        protocol.feed(live.as_bytes(), &mut events, &mut outgoing);
        assert_eq!(
            events,
            [
                Event::Text("fresh".into()),
                Event::Finished {
                    reply: "fresh".into()
                },
            ]
        );
    }

    #[test]
    fn send_prompt_on_warm_ready_session_reuses_session_without_reinitializing() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"sess-warm\"}}\n",
            &mut events,
            &mut outgoing,
        );
        // Not ready yet while prompting
        assert!(!protocol.send_prompt("too early", &mut outgoing));

        let turn1 = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-warm\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"first\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{\"stopReason\":\"end_turn\"}}\n",
        );
        protocol.feed(turn1.as_bytes(), &mut events, &mut outgoing);
        assert_eq!(
            events,
            [
                Event::Text("first".into()),
                Event::Finished {
                    reply: "first".into()
                },
            ]
        );

        assert!(protocol.send_prompt("follow up", &mut outgoing));
        let sent = outgoing_json(&outgoing);
        assert_eq!(sent["method"], "session/prompt");
        assert_eq!(sent["id"], 4);
        assert_eq!(sent["params"]["sessionId"], "sess-warm");

        let turn2 = concat!(
            "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"sess-warm\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"second\"}}}}\n",
            "{\"jsonrpc\":\"2.0\",\"id\":4,\"result\":{\"stopReason\":\"end_turn\"}}\n",
        );
        protocol.feed(turn2.as_bytes(), &mut events, &mut outgoing);
        assert_eq!(
            events,
            [
                Event::Text("second".into()),
                Event::Finished {
                    reply: "second".into()
                },
            ],
            "reply buffer resets between turns"
        );

        protocol.finish(Exit::Code(0), b"", &mut events);
        assert_eq!(events, []);
    }

    #[test]
    fn cancel_sends_session_cancel_notification_while_prompting() {
        let mut protocol = AcpProtocol::new(&task());
        let mut events = Vec::new();
        let mut outgoing = Vec::new();

        protocol.start(&mut outgoing);
        protocol.cancel(&mut outgoing);
        assert!(outgoing.is_empty(), "cancel before prompting sends nothing");

        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"protocolVersion\":1}}\n",
            &mut events,
            &mut outgoing,
        );
        protocol.feed(
            b"{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{\"sessionId\":\"sess-cancel\"}}\n",
            &mut events,
            &mut outgoing,
        );

        protocol.cancel(&mut outgoing);
        let sent = outgoing_json(&outgoing);
        assert_eq!(sent["jsonrpc"], "2.0");
        assert_eq!(sent["method"], "session/cancel");
        assert!(sent.get("id").is_none(), "session/cancel is a notification");
        assert_eq!(sent["params"]["sessionId"], "sess-cancel");
    }
}
