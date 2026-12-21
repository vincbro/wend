//! Synchronous newline-delimited JSON-RPC 2.0 MCP server over stdin/stdout backed by
//! [`DiskStore`].

use std::{
    env,
    io::{self, BufRead, Write},
    path::Path,
};

use anyhow::{Context, Result, bail};
use serde::Serialize;
use serde_json::{Value, json};
use wend_harness::{InboxItem, InboxOwner, InboxStatus, TaskRecord, TaskStatus};

use crate::{
    config, git,
    store::{self, DiskStore},
};

const PROTOCOL_VERSION: &str = "2024-11-05";

/// Runs the MCP server over stdio until stdin reaches EOF.
pub(crate) fn run(root: Option<&Path>) -> Result<()> {
    let store = open_store(root)?;
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = stdin.lock();
    let mut writer = stdout.lock();
    let mut line = String::new();

    loop {
        line.clear();
        let read = reader
            .read_line(&mut line)
            .context("failed to read MCP request from stdin")?;
        if read == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(response) = handle_line(&store, trimmed) {
            writer
                .write_all(response.as_bytes())
                .context("failed to write MCP response to stdout")?;
            writer
                .write_all(b"\n")
                .context("failed to write MCP newline to stdout")?;
            writer.flush().context("failed to flush MCP response")?;
        }
    }
    Ok(())
}

fn open_store(root: Option<&Path>) -> Result<DiskStore> {
    let root = match root {
        Some(path) => path.to_path_buf(),
        None => env::current_dir().context("failed to read the current folder")?,
    };
    let loaded = config::load().config;
    let repo = git::inspect(&root)?;
    let data_dir = store::resolve_data_dir()?;
    let worktree_root =
        store::resolve_worktree_root(loaded.harness.worktree_dir.as_deref(), &repo.root);
    DiskStore::open(&data_dir, &worktree_root, &repo)
}

/// Processes one JSON-RPC line and returns the serialized JSON-RPC response, or `None` for
/// notifications.
fn handle_line(store: &DiskStore, line: &str) -> Option<String> {
    let response = match serde_json::from_str::<Value>(line) {
        Ok(request) => handle_request(store, &request)?,
        Err(err) => rpc_error(&Value::Null, -32700, &format!("parse error: {err}")),
    };
    Some(serde_json::to_string(&response).expect("JSON-RPC response is always serializable"))
}

fn handle_request(store: &DiskStore, request: &Value) -> Option<Value> {
    let id = request.get("id");
    let Some(method) = request.get("method").and_then(Value::as_str) else {
        return id.map(|rpc_id| rpc_error(rpc_id, -32600, "invalid request: missing method"));
    };
    if method == "notifications/initialized" {
        return None;
    }
    let rpc_id = id?;
    let params = request.get("params");
    match method {
        "initialize" => Some(rpc_ok(rpc_id, &initialize_result())),
        "ping" => Some(rpc_ok(rpc_id, &json!({}))),
        "tools/list" => Some(rpc_ok(rpc_id, &tools_list_result())),
        "tools/call" => Some(handle_tool_call(store, rpc_id, params)),
        _ => Some(rpc_error(
            rpc_id,
            -32601,
            &format!("method not found: {method}"),
        )),
    }
}

fn initialize_result() -> Value {
    json!({
        "protocolVersion": PROTOCOL_VERSION,
        "capabilities": {
            "tools": {}
        },
        "serverInfo": {
            "name": "wend",
            "version": env!("CARGO_PKG_VERSION")
        }
    })
}

fn tools_list_result() -> Value {
    let mut tools = vec![
        json!({
            "name": "wend_list_tasks",
            "description": "List all tasks in the project store (id, title, status, depends_on, owned_modules).",
            "inputSchema": {
                "type": "object",
                "properties": {},
                "additionalProperties": false
            }
        }),
        json!({
            "name": "wend_create_task",
            "description": "Create a task in Ready status (user sign-off is required before dispatch) and write its spec.md.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "id": { "type": "string", "description": "Unique task slug (path-safe)." },
                    "title": { "type": "string", "description": "Short task title." },
                    "spec": { "type": "string", "description": "Markdown specification written to spec.md." },
                    "depends_on": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of task IDs this task depends on."
                    },
                    "owned_modules": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of modules owned by this task."
                    }
                },
                "required": ["id", "title", "spec"]
            }
        }),
    ];
    tools.extend(inbox_tool_schemas());
    tools.push(json!({
        "name": "wend_propose_wisdom",
        "description": "Save a proposed wisdom note or decision to the project's wisdom/inbox/ directory.",
        "inputSchema": {
            "type": "object",
            "properties": {
                "id": { "type": "string", "description": "Unique wisdom note slug (path-safe)." },
                "title": { "type": "string", "description": "Title of the wisdom note." },
                "decision": { "type": "string", "description": "The proposed decision or rule." },
                "why": { "type": "string", "description": "Rationale behind the decision." }
            },
            "required": ["id", "title", "decision", "why"]
        }
    }));
    json!({ "tools": tools })
}

fn inbox_tool_schemas() -> [Value; 3] {
    [
        json!({
            "name": "wend_ask_inbox",
            "description": "Post a question (with optional choices and/or free text) to a task, orchestra, or user inbox and return the item ID.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "owner": {
                        "type": "string",
                        "description": "Target inbox: \"task:<id>\", \"orchestra\", or \"user\"."
                    },
                    "from": { "type": "string", "description": "Sender identifier." },
                    "question": { "type": "string", "description": "Short question text." },
                    "options": {
                        "type": "array",
                        "items": { "type": "string" },
                        "description": "Optional list of choices to pick from."
                    },
                    "multi": {
                        "type": "boolean",
                        "description": "Allow selecting multiple options (default false)."
                    },
                    "free_text": {
                        "type": "boolean",
                        "description": "Allow a free-text reply in addition to options (default true)."
                    }
                },
                "required": ["owner", "from", "question"]
            }
        }),
        json!({
            "name": "wend_answer_inbox",
            "description": "Answer an open question in a task, orchestra, or user inbox by selecting options and/or providing free text.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "owner": {
                        "type": "string",
                        "description": "Target inbox: \"task:<id>\", \"orchestra\", or \"user\"."
                    },
                    "id": { "type": "string", "description": "Inbox item ID (for example \"q-001\")." },
                    "selected": {
                        "type": "array",
                        "items": { "type": "integer", "minimum": 0 },
                        "description": "Optional 0-based indices of selected options."
                    },
                    "answer": {
                        "type": "string",
                        "description": "Optional free-text answer."
                    }
                },
                "required": ["owner", "id"]
            }
        }),
        json!({
            "name": "wend_list_inbox",
            "description": "List open and answered items in a task, orchestra, or user inbox.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "owner": {
                        "type": "string",
                        "description": "Target inbox: \"task:<id>\", \"orchestra\", or \"user\"."
                    }
                },
                "required": ["owner"]
            }
        }),
    ]
}

fn handle_tool_call(store: &DiskStore, rpc_id: &Value, params: Option<&Value>) -> Value {
    let Some(name) = params
        .and_then(|value| value.get("name"))
        .and_then(Value::as_str)
    else {
        return rpc_error(rpc_id, -32602, "invalid params: missing tool name");
    };
    let empty = json!({});
    let args = params
        .and_then(|value| value.get("arguments"))
        .unwrap_or(&empty);
    let (text, is_error) = match dispatch_tool(store, name, args) {
        Ok(output) => (output, false),
        Err(err) => (format!("{err:#}"), true),
    };
    rpc_ok(
        rpc_id,
        &json!({
            "content": [{ "type": "text", "text": text }],
            "isError": is_error
        }),
    )
}

fn dispatch_tool(store: &DiskStore, name: &str, args: &Value) -> Result<String> {
    match name {
        "wend_list_tasks" => tool_list_tasks(store),
        "wend_create_task" => tool_create_task(store, args),
        "wend_ask_inbox" => tool_ask_inbox(store, args),
        "wend_answer_inbox" => tool_answer_inbox(store, args),
        "wend_list_inbox" => tool_list_inbox(store, args),
        "wend_propose_wisdom" => tool_propose_wisdom(store, args),
        _ => bail!("unknown tool: {name}"),
    }
}

#[derive(Serialize)]
struct TaskSummary {
    id: Box<str>,
    title: Box<str>,
    status: TaskStatus,
    depends_on: Box<[Box<str>]>,
    owned_modules: Box<[Box<str>]>,
}

fn tool_list_tasks(store: &DiskStore) -> Result<String> {
    let tasks: Vec<TaskSummary> = store
        .load_tasks()?
        .into_iter()
        .map(|task| TaskSummary {
            id: task.id,
            title: task.title,
            status: task.status,
            depends_on: task.depends_on,
            owned_modules: task.owned_modules,
        })
        .collect();
    serde_json::to_string_pretty(&tasks).context("failed to serialize task list")
}

fn tool_create_task(store: &DiskStore, args: &Value) -> Result<String> {
    let id = required_str(args, "id")?;
    validate_slug(id, "id")?;
    let title = required_str(args, "title")?;
    let spec = required_str(args, "spec")?;
    let depends_on = optional_str_list(args, "depends_on")?;
    let owned_modules = optional_str_list(args, "owned_modules")?;

    let task = TaskRecord {
        id: id.into(),
        title: title.into(),
        // Agents may only create Ready tasks; user sign-off is required to move to Approved.
        status: TaskStatus::Ready,
        depends_on,
        owned_modules,
        hand_written: false,
        branch: None,
        runner: None,
        model: None,
        bound_worktree: None,
    };
    store.save_task(&task)?;
    store.write_task_spec(id, spec)?;
    Ok(json!({ "id": id, "status": "ready" }).to_string())
}

fn tool_ask_inbox(store: &DiskStore, args: &Value) -> Result<String> {
    let owner_raw = required_str(args, "owner")?;
    let owner = parse_owner(owner_raw)?;
    let from = required_str(args, "from")?;
    let question = required_str(args, "question")?;
    let options = optional_str_list(args, "options")?;
    let multi = optional_bool(args, "multi", false)?;
    let free_text = optional_bool(args, "free_text", true)?;
    if options.is_empty() && !free_text {
        bail!("a question with no options must allow free_text");
    }

    let item_id = next_inbox_id(store, &owner)?;
    let item = InboxItem {
        id: item_id.clone(),
        from: from.into(),
        status: InboxStatus::Open,
        question: question.into(),
        options,
        multi,
        free_text,
        selected: Box::default(),
        answer: None,
    };
    store.save_inbox_item(&owner, &item)?;
    Ok(json!({ "id": item_id, "owner": owner_raw }).to_string())
}

fn tool_answer_inbox(store: &DiskStore, args: &Value) -> Result<String> {
    let owner_raw = required_str(args, "owner")?;
    let owner = parse_owner(owner_raw)?;
    let id = required_str(args, "id")?;
    validate_slug(id, "id")?;
    let selected = optional_usize_list(args, "selected")?;
    let answer = args
        .get("answer")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(Box::<str>::from);
    if selected.is_empty() && answer.is_none() {
        bail!("provide at least one of `selected` or `answer`");
    }

    let mut items = store.load_inbox(&owner)?;
    let Some(item) = items.iter_mut().find(|entry| &*entry.id == id) else {
        bail!("inbox item `{id}` not found in `{owner_raw}`");
    };
    for &index in &selected {
        if index >= item.options.len() {
            bail!("selected index {index} out of bounds for `{id}`");
        }
    }
    item.selected = selected;
    item.answer = answer;
    item.status = InboxStatus::Answered;
    store.save_inbox_item(&owner, item)?;
    Ok(json!({ "id": id, "owner": owner_raw, "status": "answered" }).to_string())
}

#[derive(Serialize)]
struct InboxSummary {
    id: Box<str>,
    from: Box<str>,
    status: InboxStatus,
    question: Box<str>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    options: Vec<Box<str>>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    multi: bool,
    free_text: bool,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    selected: Vec<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    answer: Option<Box<str>>,
}

fn tool_list_inbox(store: &DiskStore, args: &Value) -> Result<String> {
    let owner = parse_owner(required_str(args, "owner")?)?;
    let items: Vec<InboxSummary> = store
        .load_inbox(&owner)?
        .into_iter()
        .map(|item| InboxSummary {
            id: item.id,
            from: item.from,
            status: item.status,
            question: item.question,
            options: item.options.into_vec(),
            multi: item.multi,
            free_text: item.free_text,
            selected: item.selected.into_vec(),
            answer: item.answer,
        })
        .collect();
    serde_json::to_string_pretty(&items).context("failed to serialize inbox items")
}

fn tool_propose_wisdom(store: &DiskStore, args: &Value) -> Result<String> {
    let id = required_str(args, "id")?;
    validate_slug(id, "id")?;
    let title = required_str(args, "title")?;
    let decision = required_str(args, "decision")?;
    let why = required_str(args, "why")?;

    let content = format!("# {title}\n\n## Decision\n\n{decision}\n\n## Why\n\n{why}\n");
    let path = store.save_wisdom_proposal(id, &content)?;
    Ok(json!({ "id": id, "path": path.display().to_string() }).to_string())
}

fn required_str<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    let value = args
        .get(key)
        .and_then(Value::as_str)
        .with_context(|| format!("missing required string argument `{key}`"))?;
    if value.trim().is_empty() {
        bail!("argument `{key}` must not be empty");
    }
    Ok(value)
}

fn optional_str_list(args: &Value, key: &str) -> Result<Box<[Box<str>]>> {
    let Some(raw) = args.get(key) else {
        return Ok(Box::default());
    };
    if raw.is_null() {
        return Ok(Box::default());
    }
    let items = raw
        .as_array()
        .with_context(|| format!("argument `{key}` must be an array of strings"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let text = item
            .as_str()
            .with_context(|| format!("entries in `{key}` must be strings"))?;
        out.push(text.into());
    }
    Ok(out.into_boxed_slice())
}

fn parse_owner(raw: &str) -> Result<InboxOwner> {
    if raw == "orchestra" {
        return Ok(InboxOwner::Orchestra);
    }
    if raw == "user" {
        return Ok(InboxOwner::User);
    }
    if let Some(task_id) = raw.strip_prefix("task:") {
        validate_slug(task_id, "owner")?;
        return Ok(InboxOwner::Task(task_id.into()));
    }
    bail!("owner must be \"task:<id>\", \"orchestra\", or \"user\"")
}

fn validate_slug(value: &str, field: &str) -> Result<()> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value.contains('/')
        || value.contains('\\')
    {
        bail!("invalid `{field}` slug: {value}");
    }
    Ok(())
}

fn next_inbox_id(store: &DiskStore, owner: &InboxOwner) -> Result<Box<str>> {
    let existing = store.load_inbox(owner)?;
    let mut number = existing.len() + 1;
    loop {
        let candidate = format!("q-{number:03}");
        if !store.paths().inbox_item_path(owner, &candidate).exists() {
            return Ok(candidate.into());
        }
        number += 1;
    }
}

fn optional_bool(args: &Value, key: &str, default: bool) -> Result<bool> {
    let Some(raw) = args.get(key) else {
        return Ok(default);
    };
    if raw.is_null() {
        return Ok(default);
    }
    raw.as_bool()
        .with_context(|| format!("argument `{key}` must be a boolean"))
}

fn optional_usize_list(args: &Value, key: &str) -> Result<Box<[usize]>> {
    let Some(raw) = args.get(key) else {
        return Ok(Box::default());
    };
    if raw.is_null() {
        return Ok(Box::default());
    }
    let items = raw
        .as_array()
        .with_context(|| format!("argument `{key}` must be an array of integers"))?;
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let value = item
            .as_u64()
            .with_context(|| format!("entries in `{key}` must be non-negative integers"))?;
        let index = usize::try_from(value)
            .with_context(|| format!("index {value} in `{key}` is too large"))?;
        out.push(index);
    }
    Ok(out.into_boxed_slice())
}

fn rpc_ok(id: &Value, result: &Value) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "result": result,
    })
}

fn rpc_error(id: &Value, code: i64, message: &str) -> Value {
    json!({
        "jsonrpc": "2.0",
        "id": id,
        "error": {
            "code": code,
            "message": message,
        }
    })
}

#[cfg(test)]
mod tests {
    use std::{fs, path::PathBuf, process};

    use super::*;

    fn temp_store(name: &str) -> (PathBuf, DiskStore) {
        let root = env::temp_dir().join(format!("wend-mcp-{name}-{}", process::id()));
        drop(fs::remove_dir_all(&root));
        let repo_dir = root.join("repo");
        fs::create_dir_all(&repo_dir).unwrap();
        for args in [
            &["init", "-b", "main"][..],
            &["config", "user.name", "wend-test"],
            &["config", "user.email", "wend@example.com"],
        ] {
            let status = process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(status.success());
        }
        fs::write(repo_dir.join("README.md"), "hi\n").unwrap();
        for args in [&["add", "."][..], &["commit", "-m", "init"]] {
            let status = process::Command::new("git")
                .args(args)
                .current_dir(&repo_dir)
                .status()
                .unwrap();
            assert!(status.success());
        }
        let repo = git::inspect(&repo_dir).unwrap();
        let store = DiskStore::open(&root.join("data"), &root.join("worktrees"), &repo).unwrap();
        (root, store)
    }

    fn call(store: &DiskStore, request: &Value) -> Value {
        handle_request(store, request).expect("request produces a response")
    }

    #[test]
    fn initialize_and_tools_list_advertise_wend_tools() {
        let (root, store) = temp_store("init");

        let init = call(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {} }),
        );
        assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
        assert_eq!(init["result"]["serverInfo"]["name"], "wend");
        assert!(init["result"]["capabilities"]["tools"].is_object());

        assert!(
            handle_request(
                &store,
                &json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            )
            .is_none(),
            "notifications produce no response"
        );

        let list = call(
            &store,
            &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
        );
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            [
                "wend_list_tasks",
                "wend_create_task",
                "wend_ask_inbox",
                "wend_answer_inbox",
                "wend_list_inbox",
                "wend_propose_wisdom",
            ]
        );

        drop(fs::remove_dir_all(&root));
    }

    #[test]
    fn create_and_list_tasks_keep_new_tasks_in_ready_status() {
        let (root, store) = temp_store("tasks");

        let created = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "wend_create_task",
                    "arguments": {
                        "id": "t1",
                        "title": "Add MCP server",
                        "spec": "# Spec\nImplement MCP over stdio.\n",
                        "depends_on": ["t0"],
                        "owned_modules": ["mcp"]
                    }
                }
            }),
        );
        assert_eq!(created["result"]["isError"], false);

        let listed = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": { "name": "wend_list_tasks", "arguments": {} }
            }),
        );
        assert_eq!(listed["result"]["isError"], false);
        let text = listed["result"]["content"][0]["text"].as_str().unwrap();
        let parsed: Value = serde_json::from_str(text).unwrap();
        assert_eq!(parsed.as_array().unwrap().len(), 1);
        assert_eq!(parsed[0]["id"], "t1");
        assert_eq!(parsed[0]["title"], "Add MCP server");
        assert_eq!(parsed[0]["status"], "ready");
        assert_eq!(parsed[0]["depends_on"], json!(["t0"]));
        assert_eq!(parsed[0]["owned_modules"], json!(["mcp"]));

        let spec = fs::read_to_string(store.paths().task_spec("t1")).unwrap();
        assert!(spec.contains("Implement MCP over stdio."));

        drop(fs::remove_dir_all(&root));
    }

    #[test]
    fn ask_and_list_inbox_persist_items_by_owner() {
        let (root, store) = temp_store("inbox");

        let asked = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "wend_ask_inbox",
                    "arguments": {
                        "owner": "task:t1",
                        "from": "orchestra",
                        "question": "Should we expose cancel?",
                        "options": ["Yes, on Protocol", "No, kill child"]
                    }
                }
            }),
        );
        assert_eq!(asked["result"]["isError"], false);
        let ask_payload: Value =
            serde_json::from_str(asked["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(ask_payload["id"], "q-001");

        let answered = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 2,
                "method": "tools/call",
                "params": {
                    "name": "wend_answer_inbox",
                    "arguments": {
                        "owner": "task:t1",
                        "id": "q-001",
                        "selected": [0],
                        "answer": "Expose cancel on Protocol"
                    }
                }
            }),
        );
        assert_eq!(answered["result"]["isError"], false);

        let listed = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": {
                    "name": "wend_list_inbox",
                    "arguments": { "owner": "task:t1" }
                }
            }),
        );
        assert_eq!(listed["result"]["isError"], false);
        let items: Value =
            serde_json::from_str(listed["result"]["content"][0]["text"].as_str().unwrap()).unwrap();
        assert_eq!(items.as_array().unwrap().len(), 1);
        assert_eq!(items[0]["id"], "q-001");
        assert_eq!(items[0]["from"], "orchestra");
        assert_eq!(items[0]["question"], "Should we expose cancel?");
        assert_eq!(
            items[0]["options"],
            json!(["Yes, on Protocol", "No, kill child"])
        );
        assert_eq!(items[0]["selected"], json!([0]));
        assert_eq!(items[0]["answer"], "Expose cancel on Protocol");
        assert_eq!(items[0]["status"], "answered");

        drop(fs::remove_dir_all(&root));
    }

    #[test]
    fn propose_wisdom_writes_markdown_into_wisdom_inbox() {
        let (root, store) = temp_store("wisdom");

        let response = call(
            &store,
            &json!({
                "jsonrpc": "2.0",
                "id": 1,
                "method": "tools/call",
                "params": {
                    "name": "wend_propose_wisdom",
                    "arguments": {
                        "id": "warm-sessions",
                        "title": "Keep ACP sessions warm",
                        "decision": "Retain session_id in Ready after end_turn.",
                        "why": "Avoids re-initializing the agent on every follow-up prompt."
                    }
                }
            }),
        );
        assert_eq!(response["result"]["isError"], false);

        let note_path = store
            .paths()
            .wisdom_dir()
            .join("inbox")
            .join("warm-sessions.md");
        let text = fs::read_to_string(&note_path).unwrap();
        assert!(text.contains("# Keep ACP sessions warm"));
        assert!(text.contains("Retain session_id in Ready after end_turn."));
        assert!(text.contains("Avoids re-initializing the agent"));

        drop(fs::remove_dir_all(&root));
    }
}
