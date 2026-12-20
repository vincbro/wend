# Harness (agents driven by wend)

The plan for item 15 of `TODO.md`. Early design, started 2026-12-19 from the working notes (the first section) and a talk that settled the crates, the names and where the IO goes, updated 2026-12-20 to adopt ACP (`agy` and `opencode` first), an append-only event log, an on-demand worktree pool, and a flat orchestra → task model. Where a point says **decided** it was agreed. The rest is the working notes as they stand, and **Open** lists what nobody has answered yet. Rules for this file: `code-standards/PLANNING.md`.

## The idea

Most agent tools are a chatbot: you write, then you wait. wend already plans to work well with agents in parallel, so it can drive them itself. The editor is where you are already looking at the code, so a question costs nothing there.

- **The orchestrator is a text box**, like every other overlay. You write what you have in mind and the answer streams back the way the shell wrapper's already does, so that is reused.
- **A project overview** lists every task. Open one to read more.
- **Mark text and ask**, in a file or in any document the system shows (a task, a result, a wisdom node).
- **See the agents work.** Open one to read what it is doing and leave notes on it.
- Wend drives existing coding agents—primarily **`agy`** and **`opencode`** over ACP—rather than writing its own agent.

The reasons it exists (from the notes): `TODO.md` records what is wanted, not what was learned, why it is done this way or what was turned down; and reviewing must be simple, because nobody reads everything, so the important parts come first.

## Decided (2026-12-19)

- **Crates, in `crates/` of this repo, none depending on `wend-core` or `wend-cli`:**
  - `wend-harness`: the contract. The trait every headless CLI adapter implements, and the types that cross it (a task going in, events coming out, a result at the end). Name kept.
  - `wend-orchestra`: the system. The store, plans, task stacks, mechanical gates, review packets and the orchestra logic. It talks to runners only through `wend-harness`. (It was `wend-agent`. "Agent" is the thing being run, not the thing that runs it. Turned down: `wend-crew`, `wend-work`.)
  - `wend-claude` was built first to shape the contract; going forward, `wend-acp` drives the core agents (`agy` and `opencode`) over ACP instead of writing separate headless CLI crates (`wend-opencode`, `wend-codex`). Each driver crate depends on `wend-harness` and on nothing else. The frontend picks which adapters to wire in.
- **All the IO is in the CLI.** The three crates are state machines and parsers and never spawn, read or write. `wend-orchestra` takes events in and gives effects out (start this command in this worktree, write this file, run this gate, ask the user). `wend-claude` builds the command line for a task and turns the CLI's output bytes into harness events. `wend-cli` has one generic loop that runs the effects and reports the results back as events, as it does for language servers. It decides nothing: a decision in that loop belongs in `wend-orchestra`. Why: the whole pipeline is tested from recorded CLI output with no processes, deterministically, which matters where parallel agents can race.
- **Claude Code first.** Capture a real headless output stream early and keep it as a test fixture.
- **A project is the git origin, not the folder.** Without a git origin (or outside git) it is the folder, as today. An overlay shows the status of the project's worktrees and jumps between them. Several worktrees of one project can be open. Useful on its own, so it does not wait for the agents.
- **`wend-harness` is not shaped by one vendor (decided 2026-12-19).** A `Task` asks for what the agent CLIs have in common: a prompt, a folder, a model, how much it may do (`Access`: `ReadOnly`, `Edit`, `Full`), a session to resume (`Session`), extra instructions, an effort (`Effort`, five steps), a JSON schema for the reply and extra folders to read. A `Driver` says which of those its CLI can't do (`supports(Feature)`), and `Driver::command` refuses a task that asks for one, with `Error::Unsupported`, and never drops it silently. A `Command` can carry environment variables and text for the CLI's input, for CLIs that take the prompt there. The events are the ones all of them have: `Started` (the session), `Text`, `Thinking`, `Tool` and `ToolResult` (joined by an id), `Usage`, `Finished`, `Failed`. What is one CLI's alone (its flags, its message kinds) stays in its crate. Checked against Claude Code (built and run) and, from their docs and `--help` only, Codex (`exec --json`, `--sandbox`, `--output-schema`, `exec resume`), opencode (`run --format json`, sessions, agents) and agy (`--print`, `--effort`, `--conversation`, `--json-schema`, `--mode`, `--add-dir`). Codex and opencode were not installed here, so their drivers will show what is still wrong. Because resuming is a feature, `wend-claude` no longer passes `--no-session-persistence`: it leaves sessions on disk for the CLI to resume.
- **Shared types stay in `wend-harness`.** The event set is `Started`, `Text`, `Thinking`, `Tool`, `ToolResult`, `Usage`, `Finished`, `Failed`, plus `NeedsInput` for mid-run permission requests and questions once ACP is wired in. Whatever is specific to a CLI or wire protocol stays in its adapter. The result file's format is harness-level; where it is kept and how it is reviewed is orchestra-level.

## Decided (2026-12-20)

- **ACP (`wend-acp`) is the primary transport, with `agy` and `opencode` as the core agents in the loop.** Both speak ACP natively (`agy acp`, `opencode acp`). Claude Code and Codex don't speak ACP natively, and that is fine—we focus on `agy` and `opencode` here rather than building bespoke headless CLI drivers (`wend-codex`, `wend-opencode`) or per-CLI stdin protocols. `wend-claude` stays as-is for reference/fallback, and `wend-harness` remains our own small sans-IO boundary (bytes in, `Event`s and outgoing JSON-RPC bytes out; `wend-cli` owns the process and pipes).
  - *Why:* ACP (JSON-RPC 2.0 over stdio) gives one bidirectional protocol for streaming text/thinking/tools, cancellation, session resume, and mid-run `session/request_permission` + `elicitation/create`, solving "answering an agent that asks" once for all agents.
  - *Tradeoffs noted:* no native `--json-schema` on final replies (workers write `result.md` and files anyway), and permissions are cooperative (`session/request_permission`), so read-only roles (e.g. reviewer) rely on `wend-orchestra` auto-denying mutating requests or agent modes.
- **Append-only event log as the single source of truth; `state.md` is a view.** Each run appends its harness/orchestra events to `events.jsonl`, and `state.md` is derived from that log when hydrating a session.
  - *Why:* writing `state.md` only at the end of a turn loses mid-turn work on a crash or killed session. An append-only log fits sans-IO directly, gives reliable crash recovery, and enables deterministic replay in tests.
  - *Turned down:* keeping `state.md` written at the end of every turn as the source of truth.
- **On-demand pooled worktrees.** Start with 1 worktree; allocate additional worktrees only when parallel tasks actually need them, and reuse them across tasks. When a task finishes, reset the worktree (`git reset --hard` + `git clean -fd`, without `-x`, which removes untracked files while preserving gitignored files such as `target/` and `.env`) and return it to the free pool.
  - *Why:* avoids cold Rust `target/` rebuilds on every task without the lock contention of a shared `CARGO_TARGET_DIR` across parallel builds, and avoids pre-allocating unused worktrees upfront.
  - *Turned down:* creating/destroying a fresh worktree per task, pre-allocating a fixed pool, and sharing one `CARGO_TARGET_DIR`.
- **No Epic layer: flat `user → orchestra → task`.** Orchestra decomposes goals directly into tasks (carrying optional group/goal labels, `depends_on` for stacked PRs, declared module ownership, and a `hand-written` flag for spec-only tasks where the user writes the code). If a worker discovers a task is larger than anticipated, it reports that back instead of ballooning the diff, and Orchestra splits it into smaller tasks.
  - *Why:* avoids a fourth role layer, extra state files (`epics/`), and nested agent-to-agent coordination before real tasks show any need for it.
  - *Turned down:* an active Epic role that plans while workers run and spawns sub-agents.

## Principles (from the notes)

1. **Files are the truth.** Nothing important lives in a process or a chat.
2. **Sessions are disposable.** A chat can be killed after about 10 minutes idle (only when it waits on the user, never a worker mid-task) and respawned cheaply with "here is where we are".
3. **Every agent writes what it did.** A task ends with a structured `result.md`.
4. **Don't trust self-reports.** The system checks the diff, tests and lints before anything is called done. A task is `claimed done` or `verified`.
5. **Zero footprint on the team.** Plugging into a repo changes nothing for coworkers. All state lives outside the repo.
6. **Repo rules win.** At work, the repo's own guidelines and skills take precedence over personal standards. A conflict is flagged, never resolved silently.
7. **Review is the product.** Two layers, and the human one looks at the important parts first.

## Roles

| Layer | Role |
|---|---|
| The user | Vision, final review, arguments. |
| Orchestra | A strong model that never writes code. Interrogates the user, finds contradictions and holes, splits goals into tasks (with dependencies, owned modules, and optional `hand-written` flags), re-splits tasks when a worker reports scope creep, and keeps the wisdom tree. Event-driven, not always on. |
| Task | One PR. Gets a `spec.md` (objective, output format, boundaries, tools), the relevant standards and the repo's guidelines, and ends by writing `result.md`—or reporting back early if the task is larger than anticipated and needs splitting. A task can be flagged **hand-written**: spec only, and the user writes the code (wend's own code is mostly hand-written, with LLMs for tests, bug hunting and refactors). |

Agents never write to the wisdom tree. They send **proposals** to an inbox and the orchestra decides what merges.

## Data (files, outside the repo)

```
~/.local/share/<tool>/<project-id>/
  project.toml          repo identity, allowed runners and models, PR / branch / commit conventions
  standards/            the user's code standards, and per-project overrides
  wisdom/index.md       compact index, cheap to load
  wisdom/<node>.md      decision, why, rejected alternatives, learned, links
  inbox/                proposals waiting for the orchestra
  tasks/<task-id>/      spec.md, events.jsonl, state.md (view), result.md, notes.jsonl
  worktrees/pool-<n>/   on-demand pooled worktrees, reused across tasks
  chats/                transient session state
```

- The project id comes from the **git remote URL**, so a second clone is the same project.
- The store is a local git repo, so the why has a history. Pushing it anywhere is deliberate, work repos especially.
- `events.jsonl` is the **append-only source of truth** for each run; `state.md` is a derived view rendered from it. Hydrating a chat reads the wisdom index, its own `state.md` view and only what it needs, because a prompt cache expires in minutes and each respawn pays for what it loads.
- A wisdom node: `id`, `title`, `status` (active or superseded), `decision`, `why`, `rejected` (each with its reason), `learned`, `links`.
- `result.md`: what changed, decisions made, surprises, open questions, commit SHAs, what was actually run.

## Review

**Layer 1, before the user looks:** mechanical gates first (fmt, clippy, tests, deny); failures go straight back to the worker. Then a reviewer, ideally another model or prompt than the worker, which gets the spec, the repo guidelines and the standards but not the worker's reasoning, and is told to try to reject. Its claims are checked against the git diff and a re-run of the tests.

**Layer 2, the user.** Always flagged: public API changes; `unsafe`, concurrency and core state; files outside the task's scope; deleted or weakened tests; dependency changes; deviations from the plan; anything the worker marked uncertain; performance-sensitive paths. The **review packet** fits one screen: the intent in a line or two linked to its wisdom node, the reviewer's verdict, the flagged hunks each with the reason, what was not verified, then the full diff behind it. It shows coverage ("6 of 14 changed files seen") and keeps a state for each hunk (unseen, seen, flagged).

**Feedback loop.** The user's notes on a task become the worker's instructions. Notes that keep coming back are promoted by the orchestra into proposed standards or wisdom. Task N can be reviewed while N+1 is built. If N is rejected, N+1 is speculative and the orchestra pauses it or rebases it.

**Notes** are anchored to a commit SHA, a file, a range and a hash of the text around it, and are moved through the diff when the text changes. They have an author (agent, reviewer, user) and a status (open, addressed, dismissed), and live in the store, never in the repo. Waypoints already map byte offsets through edits, so look there first.

## Parallelism

Between independent tasks, each checked out in a worktree from the on-demand pool (starts at 1, grows when tasks run in parallel, resets with `git reset --hard` + `git clean -fd` on return so `target/` and `.env` stay warm). Dependent tasks (stacked PRs) run in order via `depends_on`. Stacked PRs with parallel agents mean rebases, and wend's core event and state loop is touched by many things, so the orchestra declares which modules each task owns and flags overlaps before work starts. A runner allowlist per project says which runners and models may touch a repo.

## What wend needs for it

- Live files: an agent's edits show up with no reload prompt.
- Waypoints: a review packet's flagged hunks as a list to step through.
- Agent progress as one more event source next to keys, files, sync and LSP.
- Select lines and leave notes, with LSP and highlighting during review.
- An **inline diff** in a single buffer (removed lines dimmed in place, jump between hunks). It is a core decision, since a buffer holds only text that exists. Decide it before the review mode, not now.
- A project that spans worktrees (above).

## Build steps (agreed 2026-12-19)

Built in `wend-dummy` first, then into the editor.

- [x] **1. Talk to Claude Code through `wend-harness`.** `wend-harness` (`Task`, `Command`, `Event`, `Driver`, `Parser`, `Lines`) and `wend-claude`, tested against two recorded runs (`crates/wend-claude/tests/fixtures`), and a first throwaway runner on the real CLI (now `wend agent`, step 2). Later widened to what the CLIs share (above). Found: a headless run can't ask, so `Task.access` (`ReadOnly` or `Edit`) decides the tools before it starts, and `--strict-mcp-config` keeps the user's MCP servers out of every agent. A `--` ahead of the prompt stops one that starts with a dash from being a flag.
- [x] **2. A `just` recipe that runs the orchestra through the CLI.** `just agent [--model M] [--access read|edit|full] PROMPT` is `wend agent`, which submits the task to `wend-orchestra` and does what it asks (`wend-cli/src/agent.rs`): one thread for each run, which runs the driver's command and sends the parser's events back to the one loop that gives them to the orchestra and shows them. `wend-orchestra` is only runs for now (`Orchestra`, `Run`, `Effect::Start`), with a fuzz test against a model. The agent stays in wend's process group, so Ctrl-C stops both, and an error on our side kills it. `process::Job` is for stopping a run from the editor, step 4. The example in `wend-cli/examples/agent.rs` is replaced by this and removed.
- [ ] **3. Into `wend-dummy`.**
- [ ] **4. Into the editor.**

## Order (the user's, from the notes)

1. Formats: wisdom node, task (`spec.md`, `events.jsonl`, `state.md` view, `result.md`), the project id, loading the standards. Run the orchestra's questioning and planning by hand first.
2. The headless core with a CLI: store, on-demand worktree pool, `wend-acp` (`agy` and `opencode`), spawn, kill and hydrate.
3. The task runner: worktree checkout/reset, tasks, PRs, mechanical gates, reviewer.
4. Review packet, notes and the verification step.
5. Wend's review mode: inline diff, hunks, notes, waypoints.
6. Parallel tasks, inbox, module ownership.
7. The progress view.

Steps 1 and 2 alone should already replace `TODO.md`. The smallest test of the whole idea is one vertical slice: mark text in a file, ask, one agent runs in a worktree with that text as context, and its answer or diff comes back into wend as a result that can be read and annotated.

## Open

- **Where to start.** Suggested, not agreed: project identity and the worktree overlay first (small, useful alone, and the slice needs them), then `wend-harness` with `wend-claude` driven by a throwaway caller, and `wend-orchestra` last, once the events are seen.
- **Shaping the `wend-harness` reply API for ACP.** ACP gives us `session/request_permission` and `elicitation/create`, so `Event::NeedsInput` returns and `wend-harness` needs a sans-IO way to emit outgoing JSON-RPC bytes (both the initial `initialize`/`session/new`/`session/prompt` handshake and replies to agent requests). Design the exact trait/session shape when building `wend-acp`.
- **Pruning idle pooled worktrees.** A parallel burst can leave several worktrees with large `target/` directories; add a manual prune or max pool cap once it matters.
- **Do agents outlive wend?** Because the IO is in the CLI, the answer is wend-cli running without a terminal and wend attaching to it. Whether to build that mode now or later is not decided.
- **What a waypoint belongs to** now that a project spans worktrees: the worktree (simple), or the project, re-mapped when switching (more useful).
- **Language servers per worktree.** Correct diagnostics need one server for each, which is heavy. Probably servers only for the worktree in view, with the others read from cached results.
- **Git origin edge cases:** the same remote written as ssh, https, with or without `.git`; several remotes; submodules (this repo has one).
- What counts as "important" for the hard review flags beyond the list, and how it is set per repo.
- Whether the store syncs between machines (home and work), and where, given confidentiality at work.
- How PR text, branch names and commit trailers are set so agent language doesn't leak into work PRs, and the precedence rules when a repo's guidelines and the standards conflict.
- Which model for which role (the orchestra on the strongest, the reviewer on another than the worker).
- Whether Rex hosts the chats (a proprietary terminal multiplexer with sessions that survive disconnects): useful for going deep on one chat, but files stay the truth and nothing couples to it.
- How the user's `code-standards` repo is consumed: injected per task, or as wisdom nodes.
- The tool's own name, if it ever leaves wend.
