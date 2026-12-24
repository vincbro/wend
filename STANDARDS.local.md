# Project standards

What is specific to wend. The shared rules are in `code-standards/`. Where this file disagrees with them, this file wins.

## Commands

- **Gate** (must pass before any change is done): `just check`, which runs standards, fmt, clippy, docs, tests and dependencies.
- **Full gate**: `just check-full`, the same with every property test run for 40000 cases instead of 1000. CI does not run it. It is slow, so agents never run it without an OK from the user. The editor's and the syntax's fuzz tests run a quarter of the cases.
- **Proofs**: `just prove` runs every [Kani](https://github.com/model-checking/kani) harness (`#[cfg(kani)]`, `#[kani::proof]`) for every input up to its bounds. It installs the `kani_version` pinned in the `justfile` first, and it isn't part of `just check`.
- **Pre-push**: `just pre-push`, which is `just check`, the commit messages and the `rust-version` build. This replaces the code-standards pre-push template, which runs only `just check`.
- **Commit-message check**: `just commit-msg <file>`. The commit-msg hook (`just hooks`) and the `commits` CI job run it.
- **Benchmarks** (for P-MEASURE): `just bench` times an editing session over growing files, `just bench-latency` a key press to the written frame, `just bench-syntax` the syntax layers on their own, `just bench-diagnostics` a key press behind a burst of diagnostics, and `just bench-e2e` key presses on the release binary. To compare with a saved baseline reliably, run the bench binary cargo built (`cargo bench --no-run` prints its path) with `CRITERION_HOME=$PWD/target/criterion <binary> --bench --baseline <name> '<regex>'`, look at `uptime` first and repeat what is surprising, as CONTRIBUTING.md says.

## Tests

This overrides the table "When to add a test" in `code-standards/TESTING.md`: a unit test is for an edge case, and the rest is proven (Kani, for a pure function over integers and bounded slices) or sampled (proptest, for stateful types and whole flows). AGENTS.md says which to use.

| Change | Test |
|---|---|
| A rule with edge cases (parsing, ranges, arithmetic) | A unit test per edge, and a Kani harness for the rule itself when it is a pure function |
| New behavior a user or caller can see | A property test or a proof of what must always hold. A unit test only for an edge |
| A new stateful type | A fuzz test, as `S-INVARIANTS` says |
| A bug fix | Unchanged: a test first, seen failing. It is the edge the proof or the fuzz test missed |

The other rows stay as they are.

**No `#[cfg(test)]` in a production item (decided 2026-12-22, the user).** A struct, a field, a method or a function that production code defines doesn't have a part that exists only in a test build, such as a counter that only a test reads or an accessor that only a test calls: it makes the type differ between the build that is tested and the build that ships, and it puts the test's needs in the design. A test reaches what it checks through what the type already shows, through a seam the design wants anyway (a method with a use outside the test), or from the module it tests (a child `tests` module sees the private fields of its parent, so it needs no accessor). `#[cfg(test)]` stays for the `tests` module, a test helper module, and the fuzz and Kani harnesses. A helper the tests of another crate share is a module behind a `testing` feature (`wend_term::testing`, which has the probe theme and the strategies for a size and a text, `wend_text::text::testing`, which has the builders, strategies and models of a text, and `wend_syntax::testing`, which has the grammars of the tests, loaders that have them, the documents of the benches and what a test reads of a highlighter), turned on by the dependents' dev-dependencies, so a build of wend leaves it out. The code written before this rule that had such items (`Words::made_count`, `Text::words_made`, `Text::paints`, `Text::glyph_cells`, `Overlay::finish_sliding`, `Document::parts_mut`, `Syntax::edit` and others) lost them on 2026-12-22, and a new one isn't added. The few `#[cfg(test)]` that are left outside a `tests`, `fuzz` or `kani` module are a test helper module (`workspace::testing`, `editor::testing`, `scratch::testing`, `lsp::fake`, `probe`, `files::testing`, `layout::testing`) and `#[cfg(test)] extern crate self as wend_core;`, which names the crate for the macros of the tests.

## Hot paths

The code that runs per key press and per frame: `Editor::apply`, `Keymap::press`, `Wrap::rebuild`, `Scratch::render`, `TextBox::render` (which draws `Text::render`) and the frontend's draw (`Screen::present`). `Text::move_selection` and `Text::delete` run per key press too.

## Known performance opportunities

Measured on 2026-11-11 unless a row says otherwise, and not yet changed but for what a row says it changed. Each one is a candidate for a change that follows P-MEASURE.

| Where | What | Numbers |
|---|---|---|
| `wend-syntax/src/lib.rs`, `Syntax::highlights` | The highlight query over the visible bytes costs more as the file grows, not the screen. A frame with nothing changed no longer runs it (`Highlighter::push` keeps the layer while the buffer version, its syntax epoch and the bytes in view are the same, measured on 2026-12-22: `syntax/redraw` 0.42 ms to 0.10 ms at 100 KB and 2.7 ms to 0.10 ms at 1 MB, `input_delay/down` 29 to 38% faster at 100 KB and 93 to 96% at 1 MB), but a key press that edits still runs it. | After an edit the query could run only over the bytes the edit changed, or the layer be moved along with the edit and kept until the parse is in (1e put the layer with the syntax's owner, so either choice is made in `Highlighter`). |
| `Editor::apply`, `reparse` | Typing in a 1 MB file takes about 14 ms, nearly all of it the incremental parse and the highlight query. | Not yet split further. |
| `wend-text/src/text/wrap.rs`, `Wrap::find_byte` | Scans the rows and slots, and one key press calls it several times (`ensure_cursor_visible`, `cursor_position`, `grapheme_start`, which backspace calls too). | Not measured on its own. Cache the head's slot after a rebuild. |
| `Cargo.toml` | `panic = "abort"` and a profiling profile aren't set. | Undecided. |
