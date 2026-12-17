# wend-cli

The terminal frontend of [wend](../../README.md), which builds the `wend` binary. It runs [`wend-core`](../wend-core/README.md), draws its frames with [`wend-term`](../wend-term/README.md), and does everything the core won't: files, searches, shell commands, language servers and grammars.

## Example

From the root of the repo:

```sh
cargo run -p wend                        # an empty buffer
cargo run -p wend -- src/main.rs         # a file
cargo run -p wend -- config default      # print the default config
cargo run -p wend -- theme list          # the themes you can use
cargo install --path crates/wend-cli     # install `wend`
```
