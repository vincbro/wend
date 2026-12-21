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
  - `wend-acp` drives the core agents (`agy` and `opencode`) over ACP. `wend-claude` was dropped once ACP became the contract. Each driver crate depends on `wend-harness` and on nothing else. The frontend picks which adapters to wire in.
- **All the IO is in the CLI.** The three crates are state machines and parsers and never spawn, read or write. `wend-orchestra` takes events in and gives effects out (start this command in this worktree, write this file, run this gate, ask the user). `wend-claude` builds the command line for a task and turns the CLI's output bytes into harness events. `wend-cli` has one generic loop that runs the effects and reports the results back as events, as it does for language servers. It decides nothing: a decision in that loop belongs in `wend-orchestra`. Why: the whole pipeline is tested from recorded CLI output with no processes, deterministically, which matters where parallel agents can race.
- **Claude Code first.** Capture a real headless output stream early and keep it as a test fixture.
- **A project is the git origin, not the folder.** Without a git origin (or outside git) it is the folder, as today. An overlay shows the status of the project's worktrees and jumps between them. Several worktrees of one project can be open. Useful on its own, so it does not wait for the agents.
- **`wend-harness` is not shaped by one vendor (decided 2026-12-19).** A `Task` asks for what the agent CLIs have in common: a prompt, a folder, a model, how much it may do (`Access`: `ReadOnly`, `Edit`, `Full`), a session to resume (`Session`), extra instructions, an effort (`Effort`, five steps), a JSON schema for the reply and extra folders to read. A `Driver` says which of those its CLI can't do (`supports(Feature)`), and `Driver::command` refuses a task that asks for one, with `Error::Unsupported`, and never drops it silently. A `Command` can carry environment variables and text for the CLI's input, for CLIs that take the prompt there. The events are the ones all of them have: `Started` (the session), `Text`, `Thinking`, `Tool` and `ToolResult` (joined by an id), `Usage`, `Finished`, `Failed`. What is one CLI's alone (its flags, its message kinds) stays in its crate. Checked against Claude Code (built and run) and, from their docs and `--help` only, Codex (`exec --json`, `--sandbox`, `--output-schema`, `exec resume`), opencode (`run --format json`, sessions, agents) and agy (`--print`, `--effort`, `--conversation`, `--json-schema`, `--mode`, `--add-dir`). Codex and opencode were not installed here, so their drivers will show what is still wrong. Because resuming is a feature, `wend-claude` no longer passes `--no-session-persistence`: it leaves sessions on disk for the CLI to resume.
- **Shared types stay in `wend-harness`.** The event set is `Started`, `Text`, `Thinking`, `Tool`, `ToolResult`, `Usage`, `Finished`, `Failed`, plus `NeedsInput` for mid-run permission requests and questions once ACP is wired in. Whatever is specific to a CLI or wire protocol stays in its adapter. The result file's format is harness-level; where it is kept and how it is reviewed is orchestra-level.

## Decided (2026-12-20)

- **ACP (`wend-acp`) is the primary transport, with `agy` and `opencode` as the core agents in the loop.** Both speak ACP natively (`agy acp --stdio`, `opencode acp`). Claude Code and Codex don't speak ACP natively, and that is fine—we focus on `agy` and `opencode` here, dropped `wend-claude`, and replaced `Parser` with a bidirectional `Protocol` trait in `wend-harness` (bytes in, `Event`s and outgoing JSON-RPC bytes out; `wend-cli` owns the process and pipes).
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

## Decided (2026-12-21)

- **Mechanism vs. policy: customizable skills and built-in code standards outside version control.** Wend provides the durable infrastructure across projects—on-demand worktree pool, ACP sessions, append-only event logs, task dependency tree, mechanical gates, and shared state outside git. The workflow itself (how the orchestrator grills scattered ideas against the plan/goals, how workers run, how reviewers review) and the user's code standards live as editable skill/standard files in wend's global store (with per-project overrides), injected automatically into runs.
  - *Why:* code standards and skills become a natural part of wend without importing submodules or `.claude/` files into every repo, and users have free range to customize or replace the default leader → worker → reviewer workflow.
  - *Turned down:* hardcoding one fixed workflow into `wend-orchestra` or requiring per-repo skill/standards imports.
- **Explicit user sign-off on every work dispatch.** The orchestrator checks scattered ideas against current plans and goals, grills them until solid, and places them into the task dependency tree. Even when nothing blocks a task, work is never allocated or started without the user's explicit sign-off.
  - *Why:* keeps the user in full control of what runs, what costs tokens, and what touches worktrees.
- **The standalone reviewer flags the important files and hunks.** The reviewer already holds the spec, standards, and full diff in context, so it outputs the ranked important files/hunks with reasons as part of the same review pass instead of a separate pass. Deterministic flags from `git diff` (files outside scope, dependency changes, `unsafe`, deleted tests) merge into the same review packet at zero token cost.
  - *Why:* saves tokens and latency while using the full context the reviewer already built.
- **One sans-IO crate (`wend-harness`) using `agent-client-protocol-schema`, plus `wend-cli/src/git.rs` (`gix` + `git` CLI).** Merge `wend-acp` and `wend-orchestra` into `wend-harness` now that ACP is the only protocol, use the official `agent-client-protocol-schema` crate (without `schemars`/Tokio) for wire types, and put fast read-only git ops (`gix`) + worktree mutations (`git` CLI) behind one `wend-cli/src/git.rs` module.
- **Custom tools via ACP `mcpServers` (`wend mcp`), not `rig`.** Wend exposes its own tools (task tree, inbox escalation, wisdom proposals, worktree binding) to `agy` and `opencode` via ACP's `mcpServers` parameter rather than pulling in `rig-core`/Tokio or rebuilding an agent loop.
- **Configurable `worktree_dir` in `config.toml`, tracked in `project.toml`.** Wend's `config.toml` specifies where worktrees live (e.g. on an external SSD, never forced into `~/.local/share`). Every created worktree is recorded in `project.toml` (its path, pool slot, and bound task if any), so wend always has an authoritative list of the worktrees it owns. Each task lives in its own rich folder (`tasks/<task-id>/`) and binds to a worktree while running.
- **Native subagent swarming inside worker sessions.** A worker session can run a strong model that delegates to `agy`/`opencode`'s own subagents to swarm inside its bound worktree. `wend-harness` tracks active subagent count per run so the TUI can display live subagent activity.
- **Per-layer inboxes (task → orchestra → user) with on-demand inbox readers.** Each layer owns its own inbox: `tasks/<task-id>/inbox/` (for a task/worker), `orchestra/inbox/` (escalated worker questions + wisdom proposals), and `inbox/` (the user's inbox: questions the orchestra couldn't answer + work-dispatch approvals). Each layer resolves what it has context for and escalates the rest, keeping user noise low. When an item arrives in a task or orchestra inbox: if that owner already has a running session, leave it queued so it drains once the current turn finishes; if it has no running session, spawn a short, stateless inbox-reader run to process it. The user's inbox never spawns an agent and simply surfaces in the TUI.
- **No long-running chats: three focused, disposable Orchestra flows.** Because all state lives in files (`vision.md`, `wisdom/`, `tasks/`, `events.jsonl`), the orchestra doesn't need long-running chats. Every orchestra session is a focused run in `orchestra/runs/<run-id>/` covering one of three flows: **(A) Ask** (questions about anything until answered), **(B) Start work** (review ready tasks and explicitly sign off to bind/dispatch), and **(C) Ideas / brain-dump** (pump in scattered ideas or code feedback, iron out kinks back-and-forth, update vision/wisdom/tasks). A **circle back** action synthesizes all project learnings so the user can read and edit memory directly.
- **Harness as the core surface (`Surface::Harness` + `Surface::Scratch`).** Bare `wend` (with no file argument) opens straight into `Surface::Harness` instead of an empty unnamed scratch buffer. Opening a file (`wend file.rs`, `<leader>f`, `<leader>/`, `:open`) switches to `Surface::Scratch`; `<leader>h` flips back to `Surface::Harness` while keeping open documents in `Workspace`. All harness inputs, live output, specs, results, and vision use `wend-core`'s real `TextBox`, `Theme`, and `[keys.*]` config. Later, side panels in `Surface::Scratch` can also display live Harness info (active tasks, running agents/subagents, inbox, file notes) alongside code.
- **Back-and-forth Orchestra sessions via ACP resume.** While an Orchestra flow (Ask, Ideas, Circle Back) is active, its ACP `session_id` stays attached so replying in the Harness `TextBox` continues the conversation via `Session::Resume(session_id)` (`session/load`) until the user finishes or starts a new flow.
- **Named runner profiles with 3 model tiers (`[runners.<name>]`), pickable per project.** Runners are configured in `config.toml` the same way as `[languages]` and `[servers]` (supporting `inherits = "..."`), each specifying `command` and three model tiers: `orchestra_model`, `task_model`, and `worker_model`. This allows multiple profiles for the same CLI (e.g. `opencode` for personal models and `opencode-work` inheriting from `opencode` with Bedrock models). Each project records its active runner profile in `project.toml`, switchable from a runner picker overlay in the editor. Models are set programmatically over ACP (`session/set_config_option` for `orchestra_model` and `task_model`, and passed into task context for `worker_model` subagents).
- **Standalone TUI replaced by `wend-core` integration.** Instead of maintaining a separate throwaway TUI (`wend harness`), build the harness UI directly into `wend-core` + `wend-cli`'s router so it uses real `TextBox`es and overlays from day one. (Later, the same sans-IO boundary still enables a remote VM host over SSH.)
- **Centered Harness layout with docked `Progress` (left) and `Inbox` (right) sidebars.** `Surface::Harness` centers its chat + prompt column at 100 columns (matching `Surface::Scratch`), docking the shared `Progress` panel in the left margin and a live `Inbox` panel in the right margin on wide terminals (`>= 24` cols per margin).
- **Minimal single-file TOML questions and one shared Question UI.** Each inbox item is one `<id>.toml` file with minimal fields (`from`, `status`, `question`, optional `options`, `multi`, `free_text`, plus `selected` / `answer` once answered) so both humans and other agents can read and answer it cleanly. One reusable floating Question overlay serves both live Harness questions and Inbox items; every question lands in the Inbox, auto-popping the overlay only in `Surface::Harness` while staying non-intrusive in `Surface::Scratch`.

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
~/.local/share/<tool>/
  skills/                 global default skills (orchestrator, worker, reviewer, circle-back)
  standards/              global code standards (built into wend, no per-repo import needed)
  projects/<project-id>/
    project.toml          repo identity, list of owned worktrees (path, slot, bound task), allowed runners/models
    skills/               optional per-project skill overrides
    standards/            optional per-project standards overrides
    vision.md             living project vision & goals (updated from grilling and circle-back)
    wisdom/index.md       compact index, cheap to load
    wisdom/<node>.md      decision, why, rejected alternatives, learned, links
    inbox/                the user's inbox (escalated questions, work-dispatch approvals)
    orchestra/
      inbox/              questions escalated from workers + wisdom proposals
      runs/<run-id>/      events.jsonl, state.md (disposable A/B/C sessions, no long-running chats)
    tasks/<task-id>/
      task.toml           metadata (status, depends_on, owned_modules, hand_written, bound worktree)
      spec.md             objective, output format, boundaries, tools
      result.md           worker's report (or "too big, needs split")
      notes.jsonl         review notes (SHA, file, range, hash, author, status)
      inbox/              questions/notes directed to this task
      runs/<run-id>/      events.jsonl, state.md (worker attempts & standalone reviewer runs)

<config.worktree_dir>/<project-id>/
  pool-0/                 wend-owned worktrees (recorded in project.toml), bound to tasks while running
  pool-1/
```

- The project id comes from the **git remote URL**, so a second clone is the same project.
- The store is a local git repo, so the why has a history. Pushing it anywhere is deliberate, work repos especially.
- `events.jsonl` is the **append-only source of truth** for each run; `state.md` is a derived view rendered from it. Hydrating a chat reads the wisdom index, its own `state.md` view and only what it needs, because a prompt cache expires in minutes and each respawn pays for what it loads.
- A wisdom node: `id`, `title`, `status` (active or superseded), `decision`, `why`, `rejected` (each with its reason), `learned`, `links`.
- `result.md`: what changed, decisions made, surprises, open questions, commit SHAs, what was actually run.

## Review

**Layer 1, before the user looks:** mechanical gates first (fmt, clippy, tests, deny); failures go straight back to the worker. Then a standalone reviewer, ideally another model or prompt than the worker, which gets the spec, the repo guidelines and the standards but not the worker's reasoning, and is told to try to reject. Because it already has the spec, standards, and diff in context, it also flags and ranks the most important files and hunks (with reasons) in the same pass. Its claims are checked against the git diff and a re-run of the tests.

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
- [x] **2. A `just` recipe that runs the orchestra through the CLI.** `just agent [--runner agy|opencode] [--model M] [--access read|edit|full] PROMPT` is `wend agent`, which submits the task to `wend-orchestra` and runs it (`wend-cli/src/agent.rs`).
- [x] **2b. Bidirectional `Protocol` and ACP in `wend-harness` (2026-12-20).** Replaced `Parser` with `Protocol` in `wend-harness`, added `Event::NeedsInput` / `Reply` / `Subagent`, merged ACP (backed by `agent-client-protocol-schema`) and `Orchestra` into `wend-harness`, and dropped `wend-claude`, `wend-acp`, and `wend-orchestra`.
- [x] **3. External store, event log, worktree pool, and `Surface::Harness` in `wend-core` (2026-12-21).** Added `DiskStore` (`project.toml`, rich `tasks/<id>/`, per-layer inboxes, `events.jsonl` + `state.md`), `gix` repo inspection + on-demand pooled worktrees, `Surface::Harness` as the default core surface (with `<leader>h` to return from `Surface::Scratch`), and `RunnersOverlay` (`<leader>r`) with named `[runners.<name>]` profiles (`inherits`), 3-tier per-project model overrides (`orchestra`, `task`, `worker`), and per-runner token/run usage tracking.
- [x] **3b. Harness UX, Markdown output, and overlay-first polish (2026-12-21).**
  - **Shared Markdown renderer:** dressed `HarnessSurface`'s `output` `TextBox` via `Workspace::dress` (`markdown` + `markdown_inline` + fenced code injections), the exact same solver LSP hover uses.
  - **Sticky auto-scroll:** follows the bottom of `output` as chunks stream in; pauses when scrolling up and resumes at the bottom.
  - **Overlay-first & `TextBox` everywhere:** replaced the raw `1`/`2` permission prompt with `PermissionOverlay`; moved Tasks (`<leader>t`), Inbox (`<leader>i`), and Flow/Session (`<leader>m`) into floating `TextBox`-backed overlays accessible from any surface, with zero `Ctrl+*` combos (`Enter` in normal mode to send, `Tab` between Output and Prompt, `<leader>x` to cancel).
  - **Warm Orchestra session:** keeps the Orchestra ACP child alive across turns via `Protocol::send_prompt`, suppresses replayed chunks during `session/load`, and wires `session/cancel`.
- [x] **4. `wend mcp` tool server over ACP `mcpServers` (2026-12-21).** Added `wend mcp [--root <path>]` (JSON-RPC 2.0 over stdio backed by `DiskStore` with `wend_list_tasks`, `wend_create_task`, `wend_ask_inbox`, `wend_list_inbox`, `wend_propose_wisdom`) and wired `Task.mcp_servers` into ACP `session/new` / `session/load` for both Orchestra and Task runs.
- [x] **4a. Harness stability, permissions, task previews, quick notes, command completion & keymap hints (2026-12-21).**
  - **Reliability & permissions:** Fixed warm-session turn-2+ hangs via `Orchestra::reopen`, isolated background task events from the Orchestra transcript by `is_orchestra`, reloaded `DiskStore` on tool results/turns/`<leader>t`/`<leader>i`, queued concurrent permission requests in `PermissionOverlay`, stopped hardcoding `--sandbox` in `Acp::build` (deferring to `agy`'s own defaults + `[runners.<name>].args`), and auto-allowed `wend_*` MCP tools + session-remembered `AllowAlways` replies.
  - **Spinner & UX:** Added animated braille spinner (`wend_ui::Animator`) to `HarnessSurface` wired into `Editor::tick`/`next_wake`; upgraded `<leader>t` (`TasksOverlay`) to list all tasks with a split Markdown preview pane (`Tab` to focus); added `<leader>q` (`QuickNoteOverlay`) working from any surface to send selected text + location + note to the Orchestra; added live `:` command-line autocompletion (`Tab`/`Shift-Tab`); and added bottom-right pending-combo keymap hints (`key_hints`) for `<leader>` / `g` prefixes.
- [x] **4b. Unified overlay UI system, colored widgets, File/Task/Progress trees, refreshed chat & rendered Markdown (2026-12-21).**
  - **Slice 1 — Overlay chrome, theme colors & reusable `TextBox` widgets:**
    - Enforce mandatory `Overlay::title(&self) -> &str` (plus optional `subtitle()` / `footer_hint()`) in `render_window` so every overlay draws a consistent themed border, colored top-border title pill, and dimmed footer hint.
    - Add lightweight styled spans / line tints to `TextBox` and build three reusable `TextBox`-backed widgets: `ListPicker<T>` (searchable, optional filter `InputBox`, per-row theme colors), `TreeView<T>` (collapsible tree with `├─`/`└─` guides, icons, badges, `l`/`Enter`/`h`/`/`), and `SplitPreview<L>` (left browser + right syntax/Markdown preview, `Tab` focus, `<leader>q` support, narrow-screen fallback).
    - Migrate existing overlays (`CommandLine`, `Runners`, `Flow`, `Permission`, `Inbox`, `Diagnostics`, `Servers`, `Actions`) onto the new chrome and semantic `Theme` colors.
  - **Slice 2 — `<leader>e` File Explorer:**
    - Rebind `<leader>e` (replacing `open_test_overlay`) to a sans-IO repo File Explorer (`SplitPreview<TreeView<FsNode>>` backed by lazy `Output::ListDir`/`Input::DirEntries` and existing `Output::Preview`); `Enter` opens files in `Scratch`. (The separate `<leader>t` task-store explorer was dropped in favor of `<leader>p` Progress overview.)
  - **Slice 3 — `<leader>p` Progress Overview, StatusBar & `Scratch` sidebar:**
    - Dedicated Progress overlay (`SplitPreview<TreeView<ProgressNode>>`) with a live summary header (active runs, active subagents, worktree pool usage, active runner), dependency tree of all tasks, live running tasks with spinners/current tool/nested child subagents, `Enter` to approve/dispatch, and a right-hand preview of live run state or spec.
    - Live harness activity indicator in `StatusBar` + notifications on task/run events, plus a compact harness progress sidebar docked in the spare columns of `Scratch` on wide terminals.
    - `<leader>q` works inside `SplitPreview` previews, `InboxOverlay` refreshes live on `RefreshState`, and `i` in Harness Output jumps straight into Prompt insert mode.
  - **Slice 4 — Refreshed Harness chat & rendered Markdown:**
    - Replace raw `### You` / `### Orchestra` string concatenation with a structured `Vec<ChatEntry>` (`User`, `Assistant`, `Tool`, `Notice`): user turns rendered with a colored left accent bar (`┃`) + subtle background tint; assistant turns clean on plain background; consecutive tool calls rendered in muted gray (`⠋`/`✓`/`✗`) capped to the last 5 in a row (with a subtle `+N earlier` summary line when more run consecutively).
    - Build a read-only Markdown renderer (`wend-core/src/markdown.rs`) for Harness chat, LSP hover docs, and task previews that strips raw Markdown punctuation and renders real styled headings, bold/italic/strikethrough, inline code pills, framed syntax-highlighted fenced code blocks, clean `•` bullets, `│` blockquotes, `────` rules, and aligned tables — still inside a real `TextBox` so motions, search, selection, and `<leader>q` work everywhere.
- [x] **4b-2. `wend --ui` gallery, UI symmetry, growing prompt & ACP grouped model picker (2026-12-21).**
  - Dropped `crates/wend-dummy` and added `wend --ui [scene]` (`just ui [scene]`) in `wend-cli` to browse all 18 real `wend-core` surfaces/overlays (including diff preview, sidebars, runners, and question forms) interactively with fixture data.
  - Extracted reusable `SidePanel`, `ListPicker`, and `PromptChoices` widgets in `wend-core/src/overlay/widgets.rs`; unified `Progress` and `Inbox` sidebars (both with matching bottom-border `<leader>p` / `<leader>i` hints, docked symmetrically in both `Harness` and `Scratch`), trimmed zeroed/duplicate noise from sidebars and the Harness output header, and standardized `Overlay::footer_hint()` across overlays.
  - Made `HarnessSurface`'s prompt box start at 1 content row and grow row-by-row up to 5 rows max (shrinking back to 1 on submit), fixing `Enter`/`Tab` in prompt insert mode so they never leak into `Scratch`.
  - Added sans-IO `AcpModelProbe` + `group_models` in `wend-harness` to pull available models and reasoning levels from ACP `configOptions`, group variants by base model + reasoning level (handling both baked suffixes and separate `ThoughtLevel` options), and pick per-project tier overrides (`orchestra`, `task`, `worker`) in `RunnersOverlay`.
- [ ] **4c. `Feature::Instructions` over ACP & custom global MCP servers.** Inject global/project skills, flow framing prompts (`Ideas` / `Ask` / `Circle Back`), and code standards into every run; and allow configuring custom user MCP servers in `config.toml` (`[mcp.<name>]`, e.g. Wolfram MCP) so wend attaches them to agent sessions across projects without touching any repo.
- [ ] **5. Task runner gates, standalone reviewer, review packet, and Scratch harness side panels.** Mechanical gates + standalone reviewer in worktrees, review packet with flagged hunks/notes, and showing harness info in `Surface::Scratch` side panels.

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

- **Injecting instructions over ACP (`Feature::Instructions`).** Wire `agy`'s `_meta.antigravity.systemPrompt.append` (or prompt prefix fallback for servers without it) in `wend-acp` so global/project skills and code standards flow into every run.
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
