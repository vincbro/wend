# Review fixes

The 22 findings of the deep review of 2026-12-09 (#1–#22), validated on 2026-12-11 alongside 32 additional findings (#23–#54) from a full codebase and tooling audit, in the order they will be done. Each fix starts with a test that is seen failing before the fix (TODO 19.0). Not part of `TODO.md`: this is a working list, to delete when it is done.

Decided with the user:

- `:q` with unsaved files refuses and names them, `:quit!` / `:q!` discards (in `TODO.md`).
- Safe save: temp file in the same folder, synced, renamed over the original. Hard links, another owner, an unwritable folder or an unresolved symlink are written in place after a backup, and the save fails if the backup can't be made (in `TODO.md`, item 19.1).
- Test depth: `just check` 1000 cases, `just check-full` 40000, CI runs `check-full`, pre-push runs `check`. Already done.

## A. Crashes, hangs and safety, small and reproduced

| # | Fix | Where | Size |
|---|---|---|---|
| 1 | A broken grammar for a fenced block is asked for forever (also mark failed/missing grammars unavailable in `load_language`) | `editor/workspace.rs` | small |
| 2 | `max_width: u16::MAX` overflows | `scratch.rs` | tiny |
| 3 | `min_digits = 70000` panics | `scratch/gutter.rs` | tiny |
| 4 | A tab width of 300 panics | `text_box/wrap/` | small |
| 24 | `wide_tails` uses raw `grapheme.width()` instead of `shown.width()`, overflowing `u8` and panicking on wide/`> 31`-byte graphemes (`S-PANICS`) | `text_box/wrap/build.rs` | tiny |
| 23 | Multi-byte UTF-8 at `SHELL_OUTPUT_LIMIT` spins forever at 100% CPU without stopping the command | `wend-cli/src/shell.rs` | tiny |
| 25 | `u16` overflow panics in `HoverBox::render` (`at.row + 1`, bounds) and public `Rect` methods (`intersection`, `split_*`, `inset`); clamp `HoverBox` `col >= bounds.col` (`S-ARITHMETIC`, `S-PANICS`) | `text_box/hover_box.rs`, `frame/area.rs` | small |
| 26 | `InjectedLayers::resolve(..., None)` panics `check_invariants` by leaving `layer.trees` non-empty (`S-INVARIANTS`) | `syntax/injection.rs` | tiny |
| 27 | Empty server name `""` panics `StatusBar::check_invariants` (`S-PANICS`, `S-NO-SENTINEL`) | `config/servers.rs`, `editor/status_bar.rs` | tiny |
| 28 | Unchecked `rope.byte_slice(node.byte_range())` in tree-sitter query callbacks (`S-PANICS`) | `syntax.rs`, `syntax/injection.rs` | small |
| 29 | Opening a FIFO permanently deadlocks the `Files` thread and `/dev/zero` OOMs (check `file_type().is_file()` before reading) | `wend-cli/src/files.rs` | small |
| 30 | Path traversal in grammar `name`/`revision` into `remove_dir_all`, plus permanent failure on partial git checkout | `wend-cli/src/grammar.rs` | small |
| 31 | PID reuse lets `Job::cancel` and `lsp::Process::drop` send `kill -KILL` to unrelated process groups | `process.rs`, `search.rs`, `shell.rs`, `lsp/process.rs` | medium |
| 15 | The editor fuzz test uses only small config values, which is why 2–4 got through (include `cols > 256` with small `rows`, plus `scratch/fuzz.rs` `set_layout` and `wrap/fuzz.rs`) | `editor/fuzz.rs`, `scratch/fuzz.rs`, `wrap/fuzz.rs` | small |

## B. Behaviour

| # | Fix | Where | Size |
|---|---|---|---|
| 6 | `:q` refuses with unsaved files (shown, hidden and unnamed), plus `:q!` | `input/action`, `editor/route.rs`, `editor/error.rs` | medium |
| 8 | Reopening a deleted clean or dirty file empties it or wipes `clean_rope` (new `Input::Missing`) | `files.rs`, core | medium |
| 7 | Safe save, as decided (note: keep non-regular files / FIFOs working for the slow-write tests) | `wend-cli/src/files.rs` | large |
| 9 | A panic in a background thread restores the terminal while the editor keeps drawing | `main.rs` | small |
| 33 | `main.rs` exit race (`editor_thread.is_finished()`, `Drawn` send error) masks editor panics, and stdin `event::read()` error hangs forever | `wend-cli/src/main.rs` | small |
| 32 | Missing `Drop` on `Search`, `Shell` (orphaned process groups) and `Files` (in-flight save killed on exit) | `search.rs`, `shell.rs`, `files.rs` | small |
| 10 | The LSP `didSave` is lost while a server is starting (all 3 drop paths: `Phase::Starting`, `unsaid.remove` during `Starting`, and save while root is untrusted; clear on `Session::close`) | `lsp.rs`, `lsp/session.rs` | medium |
| 39 | `Manager.unsaid` grows unboundedly for saved files with no LSP server and never clears on `close` | `wend-cli/src/lsp.rs` | tiny |
| 38 | LSP framing allocates up to 256 MiB upfront and matches `Content-Length:` case-sensitively; `initialize` fails on `"error": null`; `folder_name("file:///")` returns `"file:"`; stderr `MAX_PARTIAL` splits UTF-8 | `lsp/framing.rs`, `lsp/session.rs`, `lsp/process.rs` | medium |
| 11 | Command output larger than the pipe buffer times out (drain stdout concurrently with a byte cap) | `resolve.rs` | medium |
| 12 | Search has no cap on line length (discard remainder to `\n` and keep UTF-8 boundaries) | `search.rs` | small |
| 40 | Trailing incomplete UTF-8 bytes dropped at EOF in `Printed`, and invalid lead bytes (`0xc0..=0xc1`, `0xf5..=0xf7`) in `incomplete_tail` | `wend-cli/src/shell.rs` | small |
| 34 | `Editor::set_config` mutates `scratch` before validating `overlays`, omits `OverlayKind::Find`/`Target::TextBox`, and leaves an open `FindPrompt` stale | `editor.rs`, `overlay.rs`, `text_box.rs` | medium |
| 35 | `Keys::check_way_out` checks unreachable `Insert` mode on read-only overlays and accepts `CloseOverlay` in `[keys.find.*]`, allowing traps | `config/keys/trees.rs` | small |
| 36 | `Motion::Match(Forward)` gets stuck on multi-codepoint graphemes (`selection.end() + 1` instead of `clamped_grapheme_end`) | `text_box/search.rs` | tiny |
| 37 | `ServersOverlay::append` bypasses `MAX_LINE` truncation and grows forever on empty chunks | `overlay/servers.rs` | small |
| 41 | Smaller edge cases: `Frame::get`/`write` row wrap (`frame.rs`), non-deterministic injection dedup tie-break (`syntax/injection.rs`), `Input::Renamed` leaving stale `DiagnosticsOverlay` (`editor.rs`), relative `XDG_*`/`HOME` & `config::check` `exists()` (`cli/config.rs`), non-UTF-8 output dropped (`resolve.rs`), silent drop of out-of-range `max_width`/`tab_width` (`cli/language.rs`), non-UTF-8 CLI paths (`args.rs`), `Trust::save` fixed temp filename (`trust.rs`), `syntax::Error::InvalidUtf8` message (`syntax/error.rs`), empty path in `open_at :12` (`action/editor.rs`) | several | medium |

## C. Speed

| # | Fix | Where | Size |
|---|---|---|---|
| 5 | `jump_to` is quadratic on one huge line (572 ms at 400 KB) | `viewport.rs` | medium, checked against the wrap fuzz and the benches |
| 13 | The status bar counts the cursor column twice (`update_status_bar` called in both `draw_if_stale` and `draw`, plus runs on non-cursor inputs; watch `reparse` clearing `language` in between) | `editor.rs`, `scratch.rs` | small |
| 42 | Two heap alloc+frees per insert-mode keystroke in `Buffer::take_changes` (`P-NO-ALLOC-HOT`, `P-REUSE`) | `buffer.rs`, `editor/workspace.rs` | small |
| 43 | $O(\text{cells} \times \text{tints})$ linear scan in `TextBox::render` instead of forward sweep | `text_box/render.rs` | small |
| 44 | Per-frame allocations in `Workspace::settle_injections` and `FindPrompt` (`P-NO-ALLOC-HOT`, `P-REUSE`) | `editor/workspace.rs`, `text_box/find.rs` | small |
| 45 | `Resolvable<String>` → `Box<str>` and memoized `done` set in `Grammars::check_no_loop` (`P-BOXED`, plus cold-path `args.rs` / `cli/grammar.rs`) | `config/grammars.rs`, `wend-cli` | small |

## D. Tests and invariants

| # | Fix | Where | Size |
|---|---|---|---|
| 14 | Three dead seed files moved to the right paths (note: `view/fuzz.txt` collides with `text_box/fuzz.txt` and predates `line_limit`/`read_only` — merge or convert to unit tests) | `proptest-regressions/` | tiny |
| 46 | Five `Overlay::check_invariants` implementations omit `if !cfg!(debug_assertions) { return; }` and run in release builds (`S-INVARIANTS`) | `overlay/{diagnostics,search,servers,shell,trust}.rs` | tiny |
| 47 | Missing `check_invariants()` calls on mutating/failing paths, unchecked `ServerLogs` `MAX_LINE` invariant, and `Printed` invariants (`S-INVARIANTS`) | `text_box`, `scratch`, `buffer`, `syntax`, `overlay/*`, `server_logs.rs`, `cli/shell.rs` | medium |
| 16 | New fuzz tests: shell overlay, shell escape filter, LSP framing | several | medium |
| 48 | Missing `fuzz.rs` for `SearchOverlay`, `HoverBox`, `InputBox`, `CommandLine`, plus `Diagnostics`/`Servers` omitted in `overlay/keymap/fuzz.rs` (`S-INVARIANTS`) | `wend-core` | medium |
| 17 | The TextBox fuzz gets a text model (TODO 19.3) | `text_box/fuzz.rs` | medium |
| 49 | Replace sleeps / negative `recv_timeout` waits in `search.rs` and `shell.rs` tests (`TEST-FAST`) | `wend-cli` | small |

## E. Standards, design and tooling

| # | Fix | Where | Size |
|---|---|---|---|
| 18 | Adopt the managed config files, a `standards` recipe (excluding overridden `.githooks/pre-push`) and a `setup` recipe; add `submodules: true` + `just standards` to CI | repo root, `ci.yml` | small |
| 50 | Fix `justfile` (`J-COMMENT` 6 broken `just --list` lines, `J-SAFE` unquoted `theme`/`docs` args, `DEV-ONE-COMMAND` `tree-sitter-cli` in `_tools`) and CI `msrv` cache/toolchain order | `justfile`, `.github/workflows/ci.yml` | small |
| 19 | Add the "Code standards" paragraph to `AGENTS.md` (and trim sections duplicated from `code-standards/AGENTS.md`) | `AGENTS.md` | tiny |
| 20 | Fix the old `view/` paths in `STANDARDS.local.md` and remove/update the already-fixed `word_backward` row | doc | tiny |
| 21 | Pin the tool versions and update `pin-project-lite` | `justfile`, `ci.yml`, `Cargo.lock` | small |
| 51 | `S-QUALIFIED-FNS` (8 files importing functions bare), `S-WILDCARD` (8 `_` matches on internal enums), `S-FIELDS` (`layout/pane.rs` `Lines`), `S-DOCS` (misplaced doc comment in `lsp/session.rs`) | `wend-core`, `wend-cli` | small |
| 52 | Replace invalid `bool`/`Option` pairs with enums (`S-STATES`, `D-STATES`): `SearchOverlay`, `Annotations`, `Buffer`, `lsp::Slot`, `grammar::Task::Build` | `wend-core`, `wend-cli` | medium |
| 53 | `S-ERRORS` (`scratch`, `overlay`, `editor/workspace` returning lower module errors) and `D-SHARE` (duplicated grammar cache layout in `cli/grammar.rs` & `cli/language.rs`) | `wend-core`, `wend-cli` | medium |
| 54 | Stale docs and housekeeping (`Cargo.toml` bench/dist comments, `CONTRIBUTING.md` layout & review skill, `README.md` paths/status, `TODO.md` items 0/17/19.2/20.1, delete untracked `layout_plan.md`) | docs / repo root | small |
| 22 | Core and frontend each parse `[languages]` with their own struct | design call | **open** |

## Progress (2026-12-13, to resume after a limit)

**Status:** 53 of 54 items done. Only #22 (open, waits for the user) and the verification steps below are left. The working tree was clean at the last check.

**Commits:** `7420aea` (tooling and standards: group E config, recipes, pinned tools) and `a826a4f` (code: groups A to D and the code part of E and the docs).

**Done and committed:** groups A, B, C, D and E, every item except #22. At the last run `just standards`, fmt, clippy, doc, machete, deny and `PROPTEST_CASES=1000 cargo test --workspace` all passed (199 + 467 + 96 tests). The `review` skill (design and standards) was run on the whole diff and its findings were fixed.

**Left to do:**

- `just check-full` (40000 cases) was not finished: run it once and fix what the long fuzz runs find. It was cancelled after about 4 minutes, so expect it to take longer.
- `taplo fmt --check` needs to run outside the sandbox on macOS (`BypassSandbox`), since it panics inside it. It gave no error earlier, but its end result wasn't seen.
- Measure the 400 KB single-line `jump_to` (#5) again: the session benches at 100 KB didn't change (draw +1%, type +0.5%, file_forward +2%, all within noise), but the 572 ms case wasn't re-timed.
- **#22** is open and waits for the user.
- TODO 19.3 is unchecked again: the `TextBox` model predicts the text only, and takes the selection from the code under test. Left: predict the selection across edits and non-wrap motions.

**Notes for whoever continues:**

- The commits are split by tooling and docs, then code, not by group A to E, since files were touched by several groups.
- `taplo`, `cargo update` and `cargo deny` need network or the host, so run them with `BypassSandbox`.
- Never edit `code-standards/`. Don't commit unless asked.
- Delete this file when everything above is done.

## Why this order

A and 15 first: they are cheap, stop panics/hangs/safety bugs, and 15 makes the fuzz tests catch the next one. Save (7) after the smaller behaviour fixes, because it is the largest change and needs real I/O fault tests. Speed (C) after the tests, so the wrap and TextBox fuzz tests are stronger when hot paths change. E last, because it touches the gate, refactors and docs and should be done on a green tree.

## Gates

`just check` after each group, `just check-full` once at the end (stateful types change), then the `review` skill on the whole diff. Nothing is committed unless asked, one commit per group suggested.

## Open

- **22:** recommended to leave until the config is next touched, since merging the two structs means choosing which crate owns the config format. Waiting for the user.

## Also pending

- Code-standards design rules, found in the review of `DESIGN.md`, `TESTING.md` and `PLANNING.md` (a patch for upstream, if the user wants one): D-LOCAL contradicts D-OWNER (effects on the object's own state are fine, effects outside it must be visible); D-IFS-UP is too absolute (applies when the check chooses between different work, not for idempotent callees); D-TOGETHER needs "not when stages pass a defined intermediate form"; PLAN-DELIBERATE should excuse a seam only for items near the front of the TODO order; the testing table's "private helper: no" disagrees with TEST-CHEAP, and TEST-SOURCE needs an exception for labelled characterization and golden tests; D-BOUNDARY needs "report a stale doc as a question"; D-REUSE should say a dependency for one function isn't reuse; PLAN-DONE needs an archive rule.
