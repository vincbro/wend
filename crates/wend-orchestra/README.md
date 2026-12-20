# wend-orchestra

The system that runs [wend](../../README.md)'s agents: which runs there are, what each of them did, and what to start next. It runs nothing and reads nothing. A frontend gives it what happened and does what it asks, so all of it can be tested with no process.

This is the first of it: a run starts, streams and ends. What decides which runs to start (epics, tasks, review) comes on top, and asks for them the same way.

## Example

```rust
use std::path::Path;

use wend_harness::{Event, Task};
use wend_orchestra::{Effect, Orchestra, Status};

let mut orchestra = Orchestra::new();
let mut effects = Vec::new();

// A task is submitted, and what the frontend is to do comes back
let task = Task::new("what does main do?", Path::new("/work"));
let run = orchestra.submit("claude", task, &mut effects);
let Effect::Start { runner, .. } = &effects[0] else { unreachable!() };
assert_eq!(&**runner, "claude");

// The frontend started it, and says what the driver's parser made of its output
orchestra.event(run, Event::Text("It starts".into()));
assert_eq!(orchestra.run(run).unwrap().reply(), "It starts");
assert!(!orchestra.is_idle());

orchestra.event(run, Event::Finished { reply: "It starts the editor.".into() });
assert_eq!(orchestra.run(run).unwrap().status(), &Status::Finished);
assert!(orchestra.is_idle());
```
