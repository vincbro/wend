# wend-harness

What [wend](../../README.md) asks of an agent CLI and what comes back, as plain data and a parser. Nothing here runs a process, reads a pipe or touches a file: the frontend does that, so everything that decides can be tested from recorded output.

A `Task` goes to a `Driver`, which says the `Command` to run. A task asks for what the agent CLIs have in common (a model, an effort, extra instructions, a session to resume, a schema, how much it may do), and a driver says which of those, as `Feature`s, its CLI can't do, so a task is refused and never quietly changed. The frontend runs it, gives what it prints to the driver's `Parser` and gets `Event`s back. Each CLI has a driver in a crate of its own ([`wend-claude`](../wend-claude/README.md)), and `Lines` is what the ones that print a JSON message to a line share.

## Example

A driver for a program that prints its reply, a line at a time:

```rust
use std::path::Path;

use wend_harness::{Command, Driver, Event, Exit, Feature, Lines, Parser, Task};

struct Echo;

impl Driver for Echo {
    fn name(&self) -> &'static str {
        "echo"
    }

    fn supports(&self, _feature: Feature) -> bool {
        false
    }

    fn build(&self, task: &Task) -> Command {
        Command {
            program: "echo".into(),
            arguments: [task.prompt.clone()].into(),
            directory: task.directory.clone(),
            environment: Box::default(),
            input: None,
        }
    }

    fn parser(&self) -> Box<dyn Parser> {
        Box::new(EchoParser { lines: Lines::new(), reply: String::new() })
    }
}

struct EchoParser {
    lines: Lines,
    reply: String,
}

impl Parser for EchoParser {
    fn feed(&mut self, bytes: &[u8], events: &mut Vec<Event>) {
        events.clear();
        self.lines.feed(bytes, |line| {
            let text = String::from_utf8_lossy(line);
            self.reply.push_str(&text);
            events.push(Event::Text(text.into()));
        });
    }

    fn finish(&mut self, exit: Exit, _stderr: &[u8], events: &mut Vec<Event>) {
        events.clear();
        events.push(match exit {
            Exit::Code(0) => Event::Finished { reply: self.reply.as_str().into() },
            Exit::Code(_) | Exit::Killed => Event::Failed("echo failed".into()),
        });
    }
}

let mut task = Task::new("hi", Path::new("."));
let command = Echo.command(&task).unwrap();
assert_eq!(&*command.program, "echo");

// Echo has no sessions, so a task that resumes one is refused
task.session = wend_harness::Session::Resume("abc".into());
assert!(Echo.command(&task).is_err());
task.session = wend_harness::Session::New;

// What the frontend does with the command's output, here in two pieces
let mut parser = Echo.parser();
let mut events = Vec::new();
parser.feed(b"h", &mut events);
assert!(events.is_empty());
parser.feed(b"i\n", &mut events);
assert_eq!(events, [Event::Text("hi".into())]);
parser.finish(Exit::Code(0), b"", &mut events);
assert_eq!(events, [Event::Finished { reply: "hi".into() }]);
```
