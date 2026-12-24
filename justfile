set shell := ["bash", "-uc"]

# rustfmt's import options (code-standards/rust/STYLE.md S-IMPORTS) are nightly-only, so formatting
# runs on this pinned nightly. Bump it like the toolchain: in its own change.
fmt_toolchain := "nightly-2026-10-13"

# The kani-verifier that `just prove` runs. It ships its own compiler and solver, which
# `cargo kani setup` downloads, so this version also decides which Rust the proofs build with.
# Bump it in its own change.
kani_version := "0.68.0"

# List available recipes
default:
    @just --list

# Everything a fresh clone needs: submodules, toolchains, cargo tools and git hooks
setup:
    git submodule update --init
    just toolchain

# Run wend from source; extra args go to wend: just run [args]
run *args:
    cargo run -p wend -- {{ args }}

# Run a task on an agent CLI in this folder, through the orchestra: just agent [--model M] [--access read|edit|full] PROMPT
[positional-arguments]
agent *args:
    cargo run -p wend -- agent ${@+"$@"}

# Run the gallery of wend-core's UI elements: just ui [scene]
ui *args:
    cargo run -p wend -- --ui {{ args }}

# Create a theme that ships with wend, a copy of the default to edit: just theme NAME
theme name:
    test ! -e themes/{{ quote(name) }}.toml || { echo "themes/{{ quote(name) }}.toml already exists"; exit 1; }
    cp themes/default.toml themes/{{ quote(name) }}.toml
    @echo "created themes/{{ quote(name) }}.toml: change its colors and the comment at its top; the next build ships it"

# Build wend from source and install the `wend` binary into cargo's bin folder (~/.cargo/bin)
install:
    cargo install --path crates/wend-cli --locked

# Build the workspace
build:
    cargo build --workspace

# Build the binary we ship (fat LTO, stripped) into target/dist/wend
dist:
    cargo build -p wend --profile dist --locked

# Format every Rust and TOML file, and sort Cargo.toml dependency tables
fmt:
    cargo +{{ fmt_toolchain }} fmt --all
    cargo sort --workspace --no-format
    taplo fmt

# Apply clippy's automatic fixes, then format
fix:
    cargo clippy --fix --allow-dirty --allow-staged --workspace --all-targets
    cargo +{{ fmt_toolchain }} fmt --all

# The loop while something is being built: unit and property tests only, 16 cases each. No lints,
# docs, doctests, integration tests or deps, which wait for `just check`.
quick: grammars
    cargo build --workspace --examples --locked
    PROPTEST_CASES=16 cargo test --workspace --lib --bins --locked

# The everyday gate: run it before you call a change done
check: standards fmt-check clippy doc test deps

# What CI runs, and nothing more: the managed files, formatting, lints and the quick tests. The rest is for you to run
ci: standards fmt-check clippy quick

# The gate with 40000 cases per property test: after touching a stateful type
check-full: standards fmt-check clippy doc test-full deps

# What the pre-push hook runs: all that CI does, with `check`'s fewer cases per property test
pre-push: commits check msrv

# Managed files are changed upstream, never in the project.
# `.githooks/pre-push` is excluded because wend overrides it to run `just pre-push` (see STANDARDS.local.md).

# Fail if a managed config file or git hook differs from code-standards/templates
standards:
    #!/usr/bin/env bash
    set -euo pipefail
    [ -d code-standards/templates ] || { echo "code-standards submodule missing: git submodule update --init" >&2; exit 1; }
    status=0
    for pair in rust/rustfmt.toml:rustfmt.toml rust/clippy.toml:clippy.toml rust/taplo.toml:taplo.toml githooks/commit-msg:.githooks/commit-msg; do
        diff -q "code-standards/templates/${pair%%:*}" "${pair#*:}" >/dev/null 2>&1 \
            || { echo "${pair#*:} differs from code-standards/templates/${pair%%:*}: copy it over, or change it upstream" >&2; status=1; }
    done
    exit $status

# Build on rust-version, the oldest Rust wend says it builds on, in a target folder of its own
msrv:
    #!/usr/bin/env bash
    set -euo pipefail
    msrv=$(sed -n 's/^rust-version = "\(.*\)"/\1/p' Cargo.toml)
    rustup toolchain install "$msrv" --profile minimal
    CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target/msrv}" cargo "+$msrv" build --workspace --all-targets --locked

# Fail on any file `just fmt` would change
fmt-check:
    cargo +{{ fmt_toolchain }} fmt --all -- --check
    cargo sort --workspace --no-format --check
    taplo fmt --check

# Fail on any lint
clippy:
    cargo clippy --workspace --all-targets --all-features --locked -- -D warnings

# Build the docs; any rustdoc warning fails
doc:
    RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps --document-private-items --locked

# Builds Rust and Markdown grammars into $XDG_CACHE_HOME/wend/grammars from config/default.toml,
# ignoring your personal config. Needs git and tree-sitter CLI; skips grammars already built.

# Build the grammars that the tests and the benches highlight with
grammars:
    #!/usr/bin/env bash
    set -euo pipefail
    config=$(mktemp -d)
    trap 'rm -rf "$config"' EXIT
    XDG_CONFIG_HOME="$config" cargo run --quiet -p wend -- grammar build rust markdown markdown_inline

# Run every test in the workspace, the property tests for 1000 cases each
test: grammars
    PROPTEST_CASES=1000 cargo test --workspace --locked

# Run every test in the workspace, the property tests for 40000 cases each
test-full: grammars
    PROPTEST_CASES=40000 cargo test --workspace --locked

# Prove every Kani harness in the workspace, for every input up to its bounds: just prove [cargo kani args]
prove *args: _kani
    cargo kani {{ args }}

# Criterion compares with the last run.

# Time an editing session over growing files: just bench [args]
bench *args: grammars
    cargo bench -p wend-core --bench session -- {{ args }}

# Time the syntax layers on their own, over documents of each kind: just bench-syntax [args]
bench-syntax *args: grammars
    cargo bench -p wend-syntax --features testing --bench syntax -- {{ args }}

# Time a key press to the written frame, and the frames per second: just bench-latency [args]
bench-latency *args: grammars
    cargo bench -p wend --bench latency -- {{ args }}

# Time a key press that waits behind a burst of diagnostics: just bench-diagnostics [args]
bench-diagnostics *args:
    cargo bench -p wend --bench diagnostics -- {{ args }}

# Time key presses on the real release binary, through a pseudo terminal: just bench-e2e [--size 100000]
bench-e2e *args:
    cargo build --release -p wend
    python3 scripts/e2e_latency.py {{ args }}

# cargo-deny checks advisories, licenses, dependencies not shared through the workspace and sources.

# Fail on unused dependencies or on any cargo-deny check in deny.toml
deps:
    cargo machete
    cargo deny --locked check

# Build the docs, private items included, and open a crate's page: just docs [crate]
docs crate="wend_core":
    cargo doc --workspace --no-deps --document-private-items
    open target/doc/{{ quote(crate) }}/index.html

# Set every crate's version, internal requirements included: just bump 0.1.0
bump version:
    cargo set-version --workspace {{ quote(version) }}

# That is rust-toolchain.toml's toolchain and the nightly rustfmt `just fmt` uses. CI installs
# the cargo tools prebuilt.

# Install the pinned toolchains, and off CI the cargo tools, Kani and git hooks
toolchain:
    rustup toolchain install
    rustup toolchain install {{ fmt_toolchain }} --profile minimal --component rustfmt
    @[ -n "${CI:-}" ] || just _tools _kani hooks

# Use the hooks in .githooks: commit-msg checks the message, pre-push runs `just pre-push`
hooks:
    git config core.hooksPath .githooks

# Fail on a commit message that breaks code-standards/COMMITS.md S-COMMITS: just commit-msg <file>
commit-msg file:
    #!/usr/bin/env bash
    set -euo pipefail
    # Comments and the diff `git commit -v` appends aren't part of the message
    message=$(sed '/^# ------------------------ >8 ------------------------$/,$d' {{ quote(file) }} | grep -v '^#' || true)
    subject=$(printf '%s\n' "$message" | head -n 1)
    fail() { printf 'commit message: %s\n  %s\nSee code-standards/COMMITS.md S-COMMITS.\n' "$1" "$subject" >&2; exit 1; }
    # Merges and fixups are rewritten or generated, not written
    [[ "$subject" =~ ^(Merge|fixup!|squash!|amend!) ]] && exit 0
    [[ "$subject" =~ ^[a-z0-9][a-z0-9_/-]*(,\ [a-z0-9][a-z0-9_/-]*)*:\ [^\ ] ]] || fail "first line must be 'area: summary', area lowercase"
    summary=${subject#*: }
    [[ "$summary" =~ ^[a-z0-9\`] ]] || fail "summary must start lowercase (or with \`code\`)"
    [[ "$subject" != *. ]] || fail "first line must not end with a period"
    (( ${#subject} <= 72 )) || fail "first line is ${#subject} characters, at most 72"
    second=$(printf '%s\n' "$message" | sed -n 2p)
    [[ -z "$second" ]] || fail "second line must be blank"

# Check every commit since `base` against code-standards/COMMITS.md S-COMMITS: just commits [base]
commits base="origin/main":
    #!/usr/bin/env bash
    set -euo pipefail
    status=0
    for commit in $(git rev-list --no-merges {{ quote(base) }}..HEAD); do
        git log -1 --format=%B "$commit" > "${TMPDIR:-/tmp}/wend-commit-msg"
        just commit-msg "${TMPDIR:-/tmp}/wend-commit-msg" || { echo "  in $(git log -1 --format=%h "$commit")" >&2; status=1; }
    done
    exit $status

# kani-verifier at kani_version and the compiler and solver it runs on, replacing any other version
_kani:
    #!/usr/bin/env bash
    set -euo pipefail
    have=$(cargo kani --version 2>/dev/null | sed -n 's/^Kani Rust Verifier \([^ ]*\).*/\1/p' || true)
    [ "$have" = {{ quote(kani_version) }} ] && exit 0
    cargo install --locked kani-verifier --version {{ quote(kani_version) }}
    cargo kani setup

# Each tool only if it's missing: command:crate@version
_tools:
    for tool in cargo-set-version:cargo-edit@0.13.13 cargo-machete:cargo-machete@0.9.2 cargo-deny:cargo-deny@0.20.2 cargo-sort:cargo-sort@2.1.4 taplo:taplo-cli@0.10.0 tree-sitter:tree-sitter-cli@0.27.2; do command -v "${tool%%:*}" >/dev/null || cargo install --locked "${tool#*:}"; done
