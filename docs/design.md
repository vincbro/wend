# Design

The design wend is being built toward. Some of it is built, most of it is not.

## The rules

- **One buffer.** No splits and no tabs.
- **Centered, sized to your code.** The buffer is as wide as the language's max line width (rustfmt's for Rust, and so on). On a wide monitor your code sits where you're already looking, not glued to the left edge.
- **Waypoints, not tabs.** Mark a spot, bind it to a key: `leader w c` takes you to `Cargo.toml`. Waypoints belong to the project, not the path, so they work wherever the repo is checked out, worktrees included. They follow the code when it moves around them. Cross-project waypoints work too.
- **Remote editing over SSH.** A wend server runs on the other end, installed there or sent over when you connect.
- **Live files.** When something else changes a file (a formatter, git, an agent), you see it change in the buffer. See [Live files](#live-files).
- **Strong defaults, yours to change.** wend works with no config file. Whatever can be a setting is one, in the one config file, so you can tune it to how you work, down to the commands it runs.

## Namespaces

Every action lives in a namespace, and namespaces compose:

| Keys             | Does                 |
| ---------------- | -------------------- |
| `leader w`       | waypoints            |
| `leader b`       | buffers              |
| `leader e`       | edit                 |
| `leader e w`     | edit waypoints       |
| `leader e b`     | edit buffers         |

Learn the pieces once, and the combinations are free. Same layers, same meaning, everywhere.

## Remote editing

wend runs on your machine and keeps a local copy of the remote project, synced both ways in the background.

- You type into the local copy. The network never slows you down.
- Your local tools run against it. rust-analyzer on a VM that's never heard of rust-analyzer? Sure.
- Ignored and large files stay on the remote unless you ask for them (`.env`, for example).

Yes, that's a full copy of the project on your disk. Worth it to build and run tools on your own machine.

## Live files

Your editor isn't the only thing that writes to your files. A formatter rewrites one on save. `git checkout` swaps it out. A code generator regenerates it. The remote sync pulls in a teammate's change. An agent edits it while you work on something else.

wend is built around that. A change on disk is just another event: the buffer follows it, and you watch it happen live, with no "file changed, reload?" prompt and no stale buffer. It doesn't matter who made the change. A formatter and an agent go through the same path.

## LLMs and AI

wend is built with LLMs, within limits. They're used for testing, bug hunting, code quality checks and refactoring. The code itself is mostly written by hand: it's quicker to write the function or struct you want than to explain it, and then let an agent fill in the code around it.

Where agents shine is parallel work. You work on one part while an agent works on another, then you switch. Live files make that workflow pleasant instead of painful: the agent edits, and you see it land in the buffer as it happens.

How wend drives agents is designed in [harness-todo.md](../harness-todo.md).
