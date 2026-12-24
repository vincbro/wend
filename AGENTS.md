# Agent notes for wend

wend is a hyper-opinionated modal terminal editor. `crates/wend-core` is the editor, with no terminal attached, and `crates/wend-cli` is the terminal frontend.

## Code standards

Rules live in `code-standards/` (a submodule). Read `code-standards/AGENTS.md` before starting any task: it says how to work here and which rules to read. Read `code-standards/<language>/` before writing or reviewing code in that language, and `STANDARDS.local.md` for what is specific to this project.
Use the `review` skill to review a change and the `commit` skill to commit. Run `review` on your own changes before you call any code change done.

`code-standards/` is a submodule shared with other projects. Don't edit it as part of a change to wend.

## Commands

- `just check`: the gate. It must pass before a change is done.
- `just fix`: clippy's fixes, then formatting.
- `just check-full`: the gate with the long property tests. It is slow, so never run it without an OK from the user. `just check` is enough to call a change done.
- `just bench`: run it to measure a change to a hot path.
- `just prove`: check the Kani proofs. Run it after you add or change a harness or the function it covers. It is not part of `just check`.

## Tests

A unit test is for an edge case. Everything else is covered by a proof or a property test, so there are few tests.

- **Edge case:** a unit test, one line per case.
- **A pure function over integers and bounded slices** (offset math, ranges, conversions): a Kani harness (`#[cfg(kani)]`, `#[kani::proof]`). It holds for every input up to its bounds, so say the bounds in a comment. Kani can't handle threads, C code or unbounded text, so it doesn't fit stateful types or the whole editor.
- **A stateful type or a whole flow:** a proptest fuzz test that drives random inputs or actions against a model and checks that nothing crashes or breaks an invariant. It only samples, so it proves nothing. It is a blast-radius check that finds what is obviously broken.
- Don't write a unit test for what a proof or a property test already covers.

## What to read

- Changing code: [README.md](README.md#how-it-works) for the architecture, [CONTRIBUTING.md](CONTRIBUTING.md) for the module layout and lints. The current code may not show the architecture yet, so design against the README, not the code.
- Planned work: [TODO.md](TODO.md). It is long, so find the item you are working on and read that, not the whole file.

## Architecture

- The core never blocks. Disk, network and language servers run elsewhere and report back as events.
- The core knows nothing about terminals. It emits a frame of cells and the frontend draws it.
- The frontend talks to the language servers. The core only says what it wants and takes the results.
- The goal is full LSP support, so no protocol shape that only fits diagnostics. Project-wide diagnostics, unopened files included, are kept, and they update while the user does nothing. It must be very fast.
- Helix (checked out at `/Volumes/X9/Projects/helix`) is inspiration to improve on, not to copy.

## Deliberate choices

These differ from other editors on purpose. Don't "fix" them or propose the alternative.

- No splits or tabs. Waypoints jump between files, and a waypoint says where the cursor lands. Stored positions are byte offsets, so edits have to map them.
- No undo history or tree. Undo reverts to the text at the last load or save.
- A word is alphanumeric only. `_` separates words, so each part of a snake_case name is its own word.
- Page down puts the cursor on the last visible row and page up on the first, so it can move less than a full page.
- Benchmarks are plain criterion. No custom result storage or compare tooling.
- Number conversions use `az`. Where `exact` is needed it panics in debug builds and saturates in release. No `dhat-rs` for allocation tests.

## Working against the grain

`wend-ui` and `wend-term` are ours, and their APIs are still being found by using them. If using one is ugly or messy (a workaround, state taken out and put back, the same glue written twice, logic in the editor that looks like the library's job), don't work around it quietly. Flag it to the user with the code that shows it, and we think about how to improve the API.

## READMEs

The root and every crate have a README with code examples. A change to what one describes or shows updates it in the same change. The Rust examples of the library crates run as doctests, so `just check` fails on a stale one.

## Working with the user

- wend is a learning project. Explain the reasoning and the tradeoffs, and leave the decisions to the user.
- Keep to what is being built next. Don't raise design questions about work that is far off, and ask at most one question at a time.

## New rules

When you would save something about wend to your memory, such as a new rule, a correction, a preference or a design decision, ask the user whether it should be written in this file instead. This file is what every agent and every clone sees. If the answer is yes, add it here in the section it belongs to, replacing anything it changes. How something is to be built goes in TODO.md without asking, as below.
