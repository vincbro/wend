# Contributing to wend

Thanks for taking an interest. wend has strong opinions (see the [README](README.md)), so for anything bigger than a bug fix, please open an issue first. That way we can check it fits before you put time into it.

## Setup

You need [rustup](https://rustup.rs) and [just](https://github.com/casey/just).

The coding rules are in the `code-standards/` submodule: clone with `--recurse-submodules`, or run `git submodule update --init` in a clone you already have. Building wend doesn't need it, reading and reviewing code does.

```sh
just setup       # initializes submodules, installs the pinned Rust, nightly rustfmt, cargo tools and git hooks
just run FILE    # runs wend from source, opening FILE
just check       # the everyday gate: standards, fmt, clippy, docs, tests (1000 cases per property test), dependencies
just check-full  # the same with 40000 cases, as CI runs it
just pre-push    # check, commit messages and the rust-version build: what the pre-push hook runs
just agent       # runs a task on an agent CLI through the orchestra, in this folder: just agent [--model M] [--access read|edit|full] PROMPT
just dummy       # runs the gallery of what wend draws, to see and try new drawing without the editor: just dummy [scene]
just theme NAME  # a new built-in theme: a copy of themes/default.toml to edit
just grammars    # builds the Rust and Markdown grammars the tests, the benches and highlighting read
```

The tests and the benches highlight with real grammars, which aren't in the repository: `just grammars` runs `wend grammar build rust markdown markdown_inline`, which fetches tree-sitter-rust and tree-sitter-markdown at the commits `config/default.toml` pins and builds them into the cache (`~/.cache/wend/grammars`), and `just test`, `just check` and the bench recipes call it first. It needs `git` and the [tree-sitter CLI](https://tree-sitter.github.io/tree-sitter/) of the version wend links (0.27).

Run `just` on its own to list every recipe.

## Layout

The workspace lives in `crates/`, one flat folder per crate, each named after its crate:

- `wend-core`: the editor itself, with buffers, editing and state, and no terminal attached.
- `wend-term`: the terminal side, which knows nothing of the editor and is the only crate that names crossterm: the `Frame` of cells with its `Style`, the `Area` / `Rect` geometry, the `Screen`, which holds what the terminal shows and writes the fewest bytes that turn it into the next frame, the terminal guard, and the `Key` and `Event` the user's input becomes.
- `wend-ui`: the layout and motion of the interface, in units and with no idea of a terminal and no dependency on the others: fixed-point `Fixed` numbers, `Rect`s of units, `snap`, which puts a rect on a grid of whole steps, the `Layout`, which sizes boxes by `Size::Fixed`, `Fit` or `Grow` and places them, the `Stack` of `Layer`s, which a key goes down until one consumes it, `float`, which puts a box by the box it hangs from, `Changes`, which says which boxes differ from the last frame, the `Animator`, which holds values that move or spin through frames and says when it next wants to be looked at, and `Loading`, the wait for something, which says when to cover it with a spinner. `wend-dummy` shows it, see its `motion`, `spinner`, `notifications`, `open`, `loading`, `layout`, `layers` and `changes` scenes.
- `wend_term::units` turns `wend-ui`'s units into the cells of a frame and back, which is what `wend-term` depends on `wend-ui` for.
- `wend-dummy`: a gallery of what wend draws, made with `wend-term` (and `wend-ui` once it exists) and no editor behind it, for seeing and trying a new feature before it is put in the editor. It isn't published. Each page is a `Scene` in `src/scenes/`.
- `wend-harness`: what wend asks of an agent CLI and what comes back, as plain data and a parser: the `Task`, the `Command` to run it, the `Event`s it gives, and the `Driver` and `Parser` traits that every CLI's adapter implements. It runs nothing, and depends on none of the other crates. `wend-claude` is the Claude Code adapter, with its flags and the shape of its stream. `wend-orchestra` holds which runs there are and what each did, and says what to start (an `Effect`); it also runs nothing. The frontend does the IO, as it does for language servers: `wend-cli/src/agent.rs` runs what the orchestra asks and gives the output to the driver's parser. See `harness-todo.md`.
- `wend-cli`: the terminal frontend. Its package is named plain `wend`, so `cargo install wend` installs the binary. It reads the config and the theme, and talks to the disk and the language servers.

In `wend-core`:

- `editor` holds the state and routes input: the `Workspace` of open documents and grammars, the frame pool, the status bar, server logs and the messages, and what is asked of a language server for the cursor: docs (`docs.rs`), code actions (`actions.rs`) and completions (`completion.rs`). A request has an `Output` variant and an `Input` variant of its own, and its answer is dropped if the text or the cursor has moved on.
- `overlay` has the windows that float over the editor: the command line, search, diagnostics, language servers, shell output, trust prompt and a test overlay. `overlay/slide.rs` makes them unfold from their middle row as they open and fold back into it as they close: each is drawn onto a frame of its own, which is laid over the screen as far as it has unfolded (the rows around its middle), and what a window that closed drew last is kept to leave with. The times are the `[animation]` section of the config.
- `scratch` is the document on screen, and `text_box` is the text it and every prompt is made of, with its `Viewport`, `Limits`, `Annotations`, `HoverBox`, `FindPrompt` and search state. `input_box` is the one-line box inside `text_box`.
- `input` has the keys, modes and actions, and `config` reads the config and builds the key trees.
- `buffer`, `syntax`, `diagnostics`, `actions`, `completion`, `server` and `places` hold the text, its grammars, LSP diagnostics, what a server offers to do or to complete (as bytes of the document, never lines and columns), server states and relative display paths; `frame` (the `wend-term` frame with the editor's cell style), `layout` and `output` are what the frontend gets back.

Every other crate is named after its folder, with the `wend-` prefix. Every crate inherits its version, edition, lints and shared dependencies from the root `Cargo.toml`.

## Style

The coding rules are shared by every project through the `code-standards/` submodule. [code-standards/rust/STYLE.md](code-standards/rust/STYLE.md) is how Rust is written: layout, naming, errors, API shape and tests, each rule with its reason. Most rules are enforced by the checks below. The rest are flagged in review, citing the rule's `S-…` id.

[code-standards/rust/PERFORMANCE.md](code-standards/rust/PERFORMANCE.md) is the same for the code that runs on every key press and every frame: what may allocate, what is borrowed and what is measured, each rule with an id (`P-…`) and a reason.

[STANDARDS.local.md](STANDARDS.local.md) holds what is specific to wend: the gate, the hot paths, the performance problems that are measured and not yet fixed, and the overrides of the shared rules.

To check a change against the rules tools can't enforce, ask your coding agent to run the `review` skill (`.claude/skills/review/SKILL.md`). It runs both the `design` skill (checking `DESIGN.md` and `TESTING.md`) and the `standards` skill (checking `STYLE.md`, `PERFORMANCE.md`, and running `just check`), and lists what it found without changing anything. The `commit` skill does the same before it commits. Any agent that reads [AGENTS.md](AGENTS.md) finds them.

## Before you push

`just pre-push` needs to pass before you push, and the pre-push hook (`just hooks`) runs it: `just check` (formatting, clippy and rustdoc warnings, tests, and dependencies, below), the commit messages (see [Commits](#commits)) and a build on `rust-version`. It checks the working tree, so the hook only lets you push the checked-out commit with nothing uncommitted. CI runs the same on Linux, with 40000 cases per property test instead of 1000 (`just check-full`), so it can find what the hook didn't.

## Benchmarks

`just bench` runs the benchmarks with [criterion](https://github.com/criterion-rs/criterion.rs). They live in `crates/wend-core/benches/session.rs` and time a headless editing session: `Editor` driven the way a terminal client drives it, a key and then a frame. Each phase (open, a redraw on its own, every motion in both directions, typing, deleting, reverting) is timed per action on files of 100 KB, 1 MB and 10 MB, so you can see what one key press costs and how it scales with file size.

`just bench-latency` times what the frontend adds, with no terminal attached: a key press through `Editor::apply`, the frame it sends, `Screen::present` and one write of the escape sequences to `/dev/null`. `input_delay` is the time from a key to its written frame (typing, a line down and a page down, on 100 KB and 1 MB files, with Rust highlighting on). `fps` redraws an unchanged frame, and the throughput criterion prints is frames per second, the ceiling for the rest. It lives in `crates/wend-cli/benches/latency.rs`.

`just bench-diagnostics` times a key press that arrives just behind what a language server says is wrong with 100, 1000 and 4000 files, since the editor applies all of it before it draws. It runs with nothing open and with the window of `:lsp` open. It lives in `crates/wend-cli/benches/diagnostics.rs`.

`just bench-e2e` runs the real release binary on a pseudo terminal with `scripts/e2e_latency.py` (Python 3, no packages): it types keys at wend and times each one until the frame that answers it has been written back, so threads, channels and the real terminal write are included. It leaves out the terminal emulator painting those bytes.

criterion compares each run with the previous one on the same machine. To compare against a fixed point, save a baseline and run against it later:

```sh
just bench --save-baseline before
just bench --baseline before
```

Benchmarks aren't part of `just check`, but clippy lints them like any other code.

## Dependencies

Declare every dependency once, in `[workspace.dependencies]` in the root `Cargo.toml`, and pull it into a crate with `name.workspace = true`. That way two crates can never sit on different versions of the same dependency. `just deps` enforces it:

- `cargo machete` fails on dependencies a crate declares but never uses.
- `cargo deny` (configured in `deny.toml`) fails on crates with known vulnerabilities, licenses that don't fit MIT OR Apache-2.0, dependencies used by more than one crate but not shared through the workspace, and sources other than crates.io. It also reports duplicate versions in the tree, without failing.

`just fix` applies clippy's automatic fixes and formats, which clears most lints on its own. If you're stuck on a lint, push anyway and say so in the PR: a maintainer can fix it up, and a lint should never be the reason a good change doesn't land.

## Lints

The lint policy lives in `[workspace.lints]` in the root `Cargo.toml`. In short:

- clippy's `all`, `pedantic` and `cargo` groups are on, plus a set of `restriction` lints chosen for an editor and to enforce [STYLE.md](code-standards/rust/STYLE.md). Each is listed with its reason, or the `S-…` rule it enforces. Thresholds, such as nesting depth and the banned names, live in `clippy.toml`.
- **No printing.** The terminal is the UI, and a stray `println!` or `eprintln!` corrupts the screen. Log or return errors instead.
- **No `unwrap()`, `panic!` or `std::process::exit` outside tests.** A panic loses the user's unsaved work, and `exit` skips the code that restores the terminal. Use `?`, or `expect("...")` stating the invariant when one really holds.
- **Docs where they add insight, not everywhere.** Document what a type is for, what a function promises, and when it panics (`# Panics` is linted). Don't restate what names and types already say (code-standards/rust/STYLE.md S-DOCS).
- **Fields are all public or all private.** Stateful structs keep every field private (code-standards/rust/STYLE.md S-FIELDS).
- **Stateful types state, check and fuzz their invariants.** A doc comment, a debug-only `check_invariants` called by every mutating method, and a property test (code-standards/rust/STYLE.md S-INVARIANTS).
- **Code stays flat.** Nothing nests deeper than 4 blocks (code-standards/rust/STYLE.md S-FLAT).
- **Unsafe is opt-in per site.** Mark it with `#[allow(unsafe_code, reason = "...")]` and put a `// SAFETY:` comment on every `unsafe` block.
- **Escape hatches are local.** Silence a lint with `#[allow(lint)]` on the smallest item that needs it, never crate-wide.

The toolchain is pinned in `rust-toolchain.toml`, so everyone sees the same lints. A toolchain bump goes in its own change, which fixes or allows (with a reason) any new lints it brings.

## Formatting

`just fmt` formats everything, and `just check` fails on anything it would change:

- Rust: rustfmt with the options in `rustfmt.toml`. The import options (code-standards/rust/STYLE.md S-IMPORTS) are nightly-only, so `just fmt` runs the nightly pinned as `fmt_toolchain` in the `justfile`, and `just toolchain` installs it. A plain `cargo fmt` on stable warns and skips them. Point your editor at the pinned nightly; `.helix/languages.toml` already does for Helix.
- `Cargo.toml` dependency tables: sorted alphabetically by `cargo sort`.
- Every TOML file: formatted by `taplo` (`taplo.toml`). It never reorders keys, so hand-grouped tables such as the lints keep their order.

## Commits

Commit messages follow code-standards/COMMITS.md S-COMMITS: `area: lowercase imperative summary`, at most 72 characters with no trailing period, then a blank line and a body saying why.

```
view: scroll by row instead of by line

Scrolling moved whole lines, so a line that wrapped past the bottom of
the screen could never be scrolled through. Scroll one row at a time.
```

`just hooks`, run by `just toolchain`, installs a commit-msg hook that rejects anything else (and the pre-push hook that runs `just pre-push`), and CI runs the same check (`just commits`) on every commit in a pull request.

## Releases

Every crate shares one version, set in `[workspace.package]` in the root `Cargo.toml`. Change it with `just bump <version>` (`cargo set-version`), never by hand: that also updates the exact `=` requirements between internal crates. Publish `wend-core` before `wend`.

The shipped binary is built with `just dist` (the `dist` profile: fat LTO, one codegen unit, stripped). `cargo build --release` stays quick for day-to-day profiling.

## License

Unless you say otherwise, any contribution you submit for inclusion in wend is dual-licensed as MIT OR Apache-2.0, as described in the README, with no additional terms or conditions.
