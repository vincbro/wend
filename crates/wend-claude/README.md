# wend-claude

Claude Code as a [`wend-harness`](../wend-harness/README.md) driver: the command that runs a task in its headless mode, and the parser of the stream it prints. It runs nothing itself, since the frontend does the IO.

## Example

```rust
use std::path::Path;

use wend_claude::Claude;
use wend_harness::{Driver, Effort, Event, Exit, Task};

let mut task = Task::new("What does main do?", Path::new("/work"));
task.effort = Some(Effort::High);
let command = Claude::default().command(&task).unwrap();
assert_eq!(&*command.program, "claude");

// What the command prints, a message to a line
let output = br#"{"type":"system","subtype":"init","session_id":"abc"}
{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"It starts"}}}
{"type":"result","subtype":"success","is_error":false,"result":"It starts the editor."}
"#;
let mut parser = Claude::default().parser();
let mut events = Vec::new();
parser.feed(output, &mut events);
assert_eq!(
    events,
    [
        Event::Started { session: "abc".into() },
        Event::Text("It starts".into()),
        Event::Finished { reply: "It starts the editor.".into() },
    ]
);
parser.finish(Exit::Code(0), b"", &mut events);
assert!(events.is_empty(), "it finished already");
```
