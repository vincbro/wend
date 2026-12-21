//! Bridges `agent-client-protocol-schema` v1 types to `wend-harness` events and JSON-RPC lines.

use std::path::Path;

use agent_client_protocol_schema::{
    MaybeUndefined, ProtocolVersion,
    v1::{
        CancelNotification, ContentBlock, Error as AcpError, Implementation, InitializeRequest,
        LoadSessionRequest, McpServer as AcpMcpServer, McpServerStdio, NewSessionRequest,
        PermissionOptionKind, PromptRequest, RequestPermissionOutcome, RequestPermissionRequest,
        RequestPermissionResponse, SelectedPermissionOutcome, SessionConfigKind,
        SessionConfigOption, SessionConfigOptionCategory, SessionConfigSelectOption,
        SessionConfigSelectOptions, SessionId, SetSessionConfigOptionRequest, StateUpdate,
        SubagentUpdate, ToolCallContent, ToolKind, UsageUpdate,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{
    Choice, InputKind, InputOption, InputRequest, McpServer, ModelGroup, OptionKind,
    RawModelOption, SubagentState, Usage, group_models,
};

/// Any JSON-RPC 2.0 envelope received from an ACP agent.
#[derive(Debug, Deserialize)]
pub(crate) struct Incoming {
    pub(crate) id: Option<Value>,
    pub(crate) method: Option<String>,
    pub(crate) params: Option<Value>,
    pub(crate) result: Option<Value>,
    pub(crate) error: Option<AcpError>,
}

pub(crate) fn write_initialize(id: u64, outgoing: &mut Vec<u8>) {
    let params = InitializeRequest::new(ProtocolVersion::V1)
        .client_info(Implementation::new("wend", env!("CARGO_PKG_VERSION")));
    write_request(id, "initialize", &params, outgoing);
}

pub(crate) fn write_session_new(
    id: u64,
    directory: &Path,
    mcp_servers: &[McpServer],
    outgoing: &mut Vec<u8>,
) {
    let params = NewSessionRequest::new(directory.to_path_buf())
        .mcp_servers(to_acp_mcp_servers(mcp_servers));
    write_request(id, "session/new", &params, outgoing);
}

pub(crate) fn write_session_load(
    id: u64,
    session_id: &str,
    directory: &Path,
    mcp_servers: &[McpServer],
    outgoing: &mut Vec<u8>,
) {
    let params = LoadSessionRequest::new(session_id.to_owned(), directory.to_path_buf())
        .mcp_servers(to_acp_mcp_servers(mcp_servers));
    write_request(id, "session/load", &params, outgoing);
}

pub(crate) fn write_set_config_option(
    id: u64,
    session_id: &str,
    option_id: &str,
    value: &str,
    outgoing: &mut Vec<u8>,
) {
    let params =
        SetSessionConfigOptionRequest::new(session_id.to_owned(), option_id.to_owned(), value);
    write_request(id, "session/set_config_option", &params, outgoing);
}

pub(crate) fn write_set_model(id: u64, session_id: &str, model: &str, outgoing: &mut Vec<u8>) {
    write_set_config_option(id, session_id, "model", model, outgoing);
}

pub(crate) fn extract_model_groups(options: &[SessionConfigOption]) -> Box<[ModelGroup]> {
    let mut raw_models = Vec::new();
    let mut thought_levels = Vec::new();
    for option in options {
        let is_model = matches!(option.category, Some(SessionConfigOptionCategory::Model))
            || option.id.0.as_ref() == "model";
        let is_thought = matches!(
            option.category,
            Some(SessionConfigOptionCategory::ThoughtLevel)
        ) || matches!(
            option.id.0.as_ref(),
            "thought_level" | "reasoning_effort" | "effort"
        );
        if !is_model && !is_thought {
            continue;
        }
        let SessionConfigKind::Select(select) = &option.kind else {
            continue;
        };
        let target = if is_model {
            &mut raw_models
        } else {
            &mut thought_levels
        };
        push_select_options(&select.options, target);
    }
    group_models(&raw_models, &thought_levels)
}

fn push_select_options(options: &SessionConfigSelectOptions, target: &mut Vec<RawModelOption>) {
    match options {
        SessionConfigSelectOptions::Ungrouped(items) => push_option_items(items, target),
        SessionConfigSelectOptions::Grouped(groups) => {
            for group in groups {
                push_option_items(&group.options, target);
            }
        }
        _ => {}
    }
}

fn push_option_items(items: &[SessionConfigSelectOption], target: &mut Vec<RawModelOption>) {
    for item in items {
        target.push(RawModelOption {
            id: item.value.0.as_ref().into(),
            name: item.name.as_str().into(),
        });
    }
}

pub(crate) fn write_prompt(id: u64, session_id: &str, prompt: &str, outgoing: &mut Vec<u8>) {
    let params = PromptRequest::new(session_id.to_owned(), vec![ContentBlock::from(prompt)]);
    write_request(id, "session/prompt", &params, outgoing);
}

pub(crate) fn write_cancel(session_id: &str, outgoing: &mut Vec<u8>) {
    let params = CancelNotification::new(SessionId::new(session_id.to_owned()));
    let message = json!({
        "jsonrpc": "2.0",
        "method": "session/cancel",
        "params": params,
    });
    write_line(&message, outgoing);
}

fn to_acp_mcp_servers(servers: &[McpServer]) -> Vec<AcpMcpServer> {
    servers
        .iter()
        .map(|server| {
            let args: Vec<String> = server.args.iter().map(ToString::to_string).collect();
            AcpMcpServer::Stdio(
                McpServerStdio::new(server.name.as_ref(), server.command.as_ref()).args(args),
            )
        })
        .collect()
}

pub(crate) fn write_permission_reply(id: &Value, choice: &Choice, outgoing: &mut Vec<u8>) {
    let outcome = match choice {
        Choice::Option(option_id) => RequestPermissionOutcome::Selected(
            SelectedPermissionOutcome::new(option_id.to_string()),
        ),
        Choice::Cancel => RequestPermissionOutcome::Cancelled,
    };
    let response = RequestPermissionResponse::new(outcome);
    let message = json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": response,
    });
    write_line(&message, outgoing);
}

pub(crate) fn write_method_not_found(id: &Value, method: &str, outgoing: &mut Vec<u8>) {
    let error = AcpError::method_not_found().data(format!("method not supported: {method}"));
    let message = json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": error,
    });
    write_line(&message, outgoing);
}

pub(crate) fn to_input_request(id_key: &str, request: RequestPermissionRequest) -> InputRequest {
    let prompt = request
        .tool_call
        .fields
        .title
        .unwrap_or_else(|| "permission requested".into());
    let kind = input_kind(request.tool_call.fields.kind, &prompt);
    let options = request
        .options
        .into_iter()
        .map(|option| InputOption {
            id: option.option_id.0.as_ref().into(),
            label: option.name.into(),
            kind: option_kind(option.kind),
        })
        .collect();
    InputRequest {
        id: id_key.into(),
        prompt: prompt.into(),
        kind,
        options,
    }
}

fn input_kind(kind: Option<ToolKind>, prompt: &str) -> InputKind {
    match kind {
        Some(ToolKind::Read | ToolKind::Search | ToolKind::Think | ToolKind::Fetch) => {
            InputKind::ReadOnly
        }
        Some(ToolKind::Edit | ToolKind::Delete | ToolKind::Move) => InputKind::Edit,
        Some(ToolKind::Execute) => InputKind::Execute,
        Some(_) | None => {
            if looks_read_only(prompt) {
                InputKind::ReadOnly
            } else {
                InputKind::Other
            }
        }
    }
}

fn looks_read_only(prompt: &str) -> bool {
    let lower = prompt.trim_start().to_ascii_lowercase();
    [
        "file ", "read ", "read_", "list ", "list_", "search ", "grep ", "find ", "glob ", "view ",
    ]
    .iter()
    .any(|prefix| lower.starts_with(prefix))
}

pub(crate) fn to_subagent_event(
    update: SubagentUpdate,
) -> Option<(Box<str>, Option<Box<str>>, SubagentState)> {
    let state = match update.state {
        MaybeUndefined::Value(StateUpdate::Running(_)) => SubagentState::Running,
        MaybeUndefined::Value(StateUpdate::Idle(_)) => SubagentState::Idle,
        MaybeUndefined::Value(StateUpdate::RequiresAction(_)) => SubagentState::NeedsInput,
        MaybeUndefined::Undefined | MaybeUndefined::Null | MaybeUndefined::Value(_) => return None,
    };
    let title = match update.title {
        MaybeUndefined::Value(text) => Some(text.into()),
        MaybeUndefined::Undefined | MaybeUndefined::Null => None,
    };
    Some((update.session_id.0.as_ref().into(), title, state))
}

pub(crate) fn to_usage(update: &UsageUpdate) -> Usage {
    Usage {
        input_tokens: update.used,
        output_tokens: 0,
        cost_micros: None,
        context_size: (update.size > 0).then_some(update.size),
    }
}

pub(crate) fn content_text(block: ContentBlock) -> Option<Box<str>> {
    match block {
        ContentBlock::Text(text) => Some(text.text.into()),
        _ => None,
    }
}

pub(crate) fn value_to_text(value: Option<Value>) -> Box<str> {
    match value {
        None | Some(Value::Null) => "".into(),
        Some(Value::String(text)) => text.into(),
        Some(other) => other.to_string().into(),
    }
}

pub(crate) fn tool_output_text(
    raw_output: Option<Value>,
    content: Option<Vec<ToolCallContent>>,
) -> Box<str> {
    if let Some(raw) = raw_output {
        return value_to_text(Some(raw));
    }
    let Some(items) = content else {
        return "".into();
    };
    let mut text = String::new();
    for item in items {
        if let ToolCallContent::Content(content) = item
            && let Some(piece) = content_text(content.content)
        {
            text.push_str(&piece);
        }
    }
    text.into()
}

fn option_kind(kind: PermissionOptionKind) -> OptionKind {
    match kind {
        PermissionOptionKind::AllowOnce => OptionKind::AllowOnce,
        PermissionOptionKind::AllowAlways => OptionKind::AllowAlways,
        PermissionOptionKind::RejectOnce => OptionKind::RejectOnce,
        PermissionOptionKind::RejectAlways => OptionKind::RejectAlways,
        _ => OptionKind::Other,
    }
}

fn write_request<T: Serialize>(id: u64, method: &str, params: &T, outgoing: &mut Vec<u8>) {
    let message = json!({
        "jsonrpc": "2.0",
        "id": id,
        "method": method,
        "params": params,
    });
    write_line(&message, outgoing);
}

fn write_line<T: Serialize>(value: &T, outgoing: &mut Vec<u8>) {
    serde_json::to_writer(&mut *outgoing, value).expect("JSON-RPC payload is always serializable");
    outgoing.push(b'\n');
}
