# wend-harness

The sans-IO agent harness for [wend](../../README.md): the bidirectional `Driver` / `Protocol` contract, the `Acp` driver for `agy` and `opencode` (backed by `agent-client-protocol-schema`), and the `Orchestra` that tracks runs, subagents, and `Effect`s. Nothing here spawns a process, reads a pipe, or touches a file.

## Example

```rust
use std::path::Path;

use wend_harness::{Acp, Driver, Effect, Event, Exit, Orchestra, Status, Task};

let task = Task::new("What does main do?", Path::new("/work"));
let driver = Acp::agy();
let command = driver.command(&task).unwrap();
assert_eq!(&*command.program, "agy");

let mut orchestra = Orchestra::new();
let mut effects = Vec::new();
let run = orchestra.submit("agy", task.clone(), &mut effects);
assert!(matches!(effects.as_slice(), [Effect::Start { .. }]));

let mut protocol = driver.protocol(&task);
let mut events = Vec::new();
let mut outgoing = Vec::new();

protocol.start(&mut outgoing);
assert!(std::str::from_utf8(&outgoing).unwrap().contains("\"initialize\""));

protocol.feed(
    br#"{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}
"#,
    &mut events,
    &mut outgoing,
);
protocol.feed(
    br#"{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s1"}}
"#,
    &mut events,
    &mut outgoing,
);
for event in events.drain(..) {
    orchestra.event(run, event, &mut effects);
}
assert_eq!(orchestra.run(run).unwrap().session(), Some("s1"));

protocol.feed(
    br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"It starts wend."}}}}
{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}
"#,
    &mut events,
    &mut outgoing,
);
for event in events.drain(..) {
    orchestra.event(run, event, &mut effects);
}
protocol.finish(Exit::Code(0), b"", &mut events);
assert_eq!(orchestra.run(run).unwrap().status(), &Status::Finished);
assert_eq!(orchestra.run(run).unwrap().reply(), "It starts wend.");
```
