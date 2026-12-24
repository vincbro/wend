# 🗻 wend

A modal terminal editor with a workspace for planning and working with your coding agent.

> **Status:** early development. The editor works today. The planning and review flow is partly built, and remote machines are not built yet. This page describes what wend is being built to be, and [what works today](docs/usage.md#what-works-today) lists what you can use now.

## How to think about wend

wend keeps one **project** for each repository. It holds what you're building, what has been decided, and how far along everything is. It belongs to the repository, not to a branch or a worktree.

You work with it in two places:

- **The workspace**, where you plan, ask questions and follow the work.
- **The editor**, where you read and write code.

`wend` opens the workspace, `wend file` opens the editor, and `<leader>h` takes you back to the workspace.

| Word     | Meaning                                               |
| -------- | ----------------------------------------------------- |
| Task     | A piece of work with a spec. It can link to a ticket. |
| Decision | What was chosen, why, and what was turned down.       |
| Inbox    | Questions and reviews waiting for you.                |

## From ticket to merge

1. **Set up the project once.** `/setup` reads how the repository works: its rules, checks, branch names, merge process and tools. You edit and approve what it found.
2. **Plan.** Describe the ticket. wend asks about the gaps and contradictions until the plan holds up, then splits it into tasks.
3. **Accept.** No work starts until you say so.
4. **Build.** wend takes care of the worktrees. Each task gets a branch and an agent, and independent tasks run side by side.
5. **Answer.** If an agent can't settle something from what's already been decided, the question goes to your inbox. The answer is saved.
6. **Review.** Your checks run, then a second agent reviews. You get the important files first.
7. **Approve.** The work is merged the way your project does it.

A task can also be hand-written: wend writes the spec and you write the code. `/review` works on your own changes too.

## Switching work

Say you've planned a large feature and an urgent ticket comes in. Plan the ticket and accept it. It gets its own worktree, and the feature stays where you left it: plan, decisions and progress. There are no files to copy between worktrees.

## Your project, your tools

- **Your agent.** wend works with agents that speak [ACP](https://agentclientprotocol.com), and you can pick a different one for planning, building and reviewing.
- **Your rules.** The repository's guidelines, skills and MCP servers are used as they are.
- **Your repository.** wend keeps its own files outside it, so nothing changes for your teammates.

## On another machine

The code and the agents can run on another computer while you work from your laptop. wend puts its server there over SSH, or you install it with a package manager. The project is synced to your laptop, so you can build and run it locally. You can also install wend on that machine and SSH in.

## The editor

Modal, where a motion selects before you act. Select any text and send it to the workspace with a note. It has language server support, tree-sitter highlighting, waypoints for jumping between files, and one config file. [docs/usage.md](docs/usage.md) has the keys, the settings and the themes, and [docs/design.md](docs/design.md) the design.

## Try it

You need [rustup](https://rustup.rs) and [just](https://github.com/casey/just). [ripgrep](https://github.com/BurntSushi/ripgrep) (`rg`) is needed for the file and text search.

```sh
git clone --recurse-submodules https://github.com/vincbro/wend
cd wend
just run crates/wend-cli/src/main.rs   # runs wend from source on a file
just install                           # builds and installs the `wend` binary
```

wend works with no config file. To change something, put it in `~/.config/wend/config.toml`:

```toml
theme = "nord"

[keys.scratch.normal]
s = "save"
q = "quit"
```

## How it works

The core never blocks. It takes in events (keys, file changes, sync updates, language server messages), updates its state and emits a snapshot of what the screen should look like. The frontend feeds it input and draws the latest snapshot. Anything slow (disk, network, language servers) runs elsewhere and reports back as just another event, so the search is a command the frontend runs and the files it reads are events too.

The code is split into crates, each with a README that shows how it is used:

| Crate | What it is |
| --- | --- |
| [`wend-core`](crates/wend-core/README.md) | the editor, with no terminal attached |
| [`wend-text`](crates/wend-text/README.md) | the text of a text box: rope, selection, motions, edits and drawing, with no keys or language |
| [`wend-syntax`](crates/wend-syntax/README.md) | tree-sitter grammars and an incremental parse, handed out as colours to paint on a text |
| [`wend-cli`](crates/wend-cli/README.md) | the terminal frontend, the `wend` binary |
| [`wend-term`](crates/wend-term/README.md) | a frame of cells, the theme and canvas that draw into it, and writing the cells that changed |
| [`wend-ui`](crates/wend-ui/README.md) | layout, layers and animation, with no idea of a terminal |
| [`wend-harness`](crates/wend-harness/README.md) | sans-IO agent harness: ACP driver (`agy`, `opencode`), orchestra, runs, and task state |

[CONTRIBUTING.md](CONTRIBUTING.md) has the module layout.

## Alternatives

wend borrows a lot from [Helix](https://helix-editor.com), [Neovim](https://neovim.io) and [Zed](https://zed.dev). If wend isn't for you, one of those probably is.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.
