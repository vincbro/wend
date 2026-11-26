set shell := ["bash", "-uc"]

# rustfmt's import options (code-standards/rust/STYLE.md S-IMPORTS) are nightly-only, so formatting
# runs on this pinned nightly. Bump it like the toolchain: in its own change.
fmt_toolchain := "nightly-2026-10-13"

# List available recipes
default:
    @just --list

# Run wend from source; extra args go to wend: just run [args]
run *args:
    cargo run -p wend -- {{ args }}

# Create a theme that ships with wend, a copy of the default to edit: just theme NAME
theme name:
    test ! -e themes/{{ name }}.toml || { echo "themes/{{ name }}.toml already exists"; exit 1; }
    cp themes/default.toml themes/{{ name }}.toml
    @echo "created themes/{{ name }}.toml: change its colors and the comment at its top; the next build ships it"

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

# The CI gate: run it before you push
check: fmt-check clippy doc test deps

# The CI gate with every property test run for 40000 cases instead of 256, which takes
# a few minutes: run it before a release and after touching a stateful type
check-full: fmt-check clippy doc test-full deps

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

# Build the Rust grammar that the tests and the benches highlight with into the cache wend reads
# (`wend/grammars/rust/<rev>` under $XDG_CACHE_HOME or ~/.cache), from the commit that
# config/default.toml pins. Needs git and the tree-sitter CLI, and does nothing when the grammar
# is there, except to say where it is.
grammars:
    #!/usr/bin/env bash
    set -euo pipefail
    section='/^\[grammars\.rust\.git\]/,/^$/'
    url=$(sed -n "$section s/^url = \"\(.*\)\"/\1/p" config/default.toml)
    rev=$(sed -n "$section s/^rev = \"\(.*\)\"/\1/p" config/default.toml)
    built="${XDG_CACHE_HOME:-$HOME/.cache}/wend/grammars/rust/$rev"
    if [ -f "$built/grammar.wasm" ] && [ -f "$built/highlights.scm" ]; then
        echo "the Rust grammar is built: $built"
        exit 0
    fi
    work=$(mktemp -d)
    trap 'rm -rf "$work"' EXIT
    git clone --quiet "$url" "$work/rust"
    git -C "$work/rust" checkout --quiet "$rev"
    tree-sitter build --wasm --output "$work/grammar.wasm" "$work/rust"
    mkdir -p "$built"
    cp "$work/grammar.wasm" "$built/grammar.wasm"
    cp "$work/rust/queries/highlights.scm" "$built/highlights.scm"
    echo "built the Rust grammar into $built"

# Run every test in the workspace
test: grammars
    cargo test --workspace --locked

# Run every test in the workspace, the property tests for 40000 cases each
test-full: grammars
    PROPTEST_CASES=40000 cargo test --workspace --locked

# Time an editing session over growing files; criterion compares with the last
# run. Extra args go to criterion: just bench [args]
bench *args: grammars
    cargo bench -p wend-core --bench session -- {{ args }}

# Time a key press to the written frame, and the frames per second. Extra args go
# to criterion: just bench-latency [args]
bench-latency *args: grammars
    cargo bench -p wend --bench latency -- {{ args }}

# Time key presses on the real release binary, through a pseudo terminal. Extra args
# go to the script: just bench-e2e [--size 100000]
bench-e2e *args:
    cargo build --release -p wend
    python3 scripts/e2e_latency.py {{ args }}

# Fail on unused dependencies, or on any cargo-deny check in deny.toml:
# advisories, licenses, dependencies not shared through the workspace, sources
deps:
    cargo machete
    cargo deny --locked check

# Build the docs, private items included, and open a crate's page: just docs [crate]
docs crate="wend_core":
    cargo doc --workspace --no-deps --document-private-items
    open target/doc/{{ crate }}/index.html

# Set every crate's version, internal requirements included: just bump 0.1.0
bump version:
    cargo set-version --workspace {{ quote(version) }}

# Install the pinned toolchain from rust-toolchain.toml and the nightly rustfmt
# `just fmt` uses, and off CI the cargo tools other recipes call (CI installs
# those prebuilt) and the git hooks
toolchain:
    rustup toolchain install
    rustup toolchain install {{ fmt_toolchain }} --profile minimal --component rustfmt
    @[ -n "${CI:-}" ] || just _tools hooks

# Use the hooks in .githooks: commit-msg checks code-standards/COMMITS.md S-COMMITS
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

# Each tool only if it's missing: command:crate
_tools:
    for tool in cargo-set-version:cargo-edit cargo-machete:cargo-machete cargo-deny:cargo-deny cargo-sort:cargo-sort taplo:taplo-cli; do command -v "${tool%%:*}" >/dev/null || cargo install --locked "${tool#*:}"; done
