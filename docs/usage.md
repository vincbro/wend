# Using wend

What you can do with wend today. The [README](../README.md) describes where it is going.

## Commands

```sh
wend [file]              # edit a file, or an unnamed buffer with no argument
wend --ui [scene]        # interactive gallery of wend-core's UI elements
wend config default      # print the default config
wend config check        # read your config and say what is wrong with it
wend theme <name>        # print a built-in theme
wend theme list          # the names of the themes you can use
wend grammar build       # build the grammars your languages use (also: list, clean)
wend agent "prompt"      # run a task on an agent CLI (`agy` or `opencode`) and watch it work
wend --help              # and --version
```

A file is opened as it is, so `EDITOR=wend` works for `git commit` and the like. The first word is a subcommand only when it is `config`, `theme`, `grammar` or `agent`. To open a file with one of those names, write `wend ./theme` or `wend -- theme`.

## What works today

- **Modal editing.** Normal, select and insert mode. A motion in select mode extends the selection, and `d` deletes it. Everything moves by grapheme, so emoji and wide characters behave. There is no undo history: `u` reverts to the last save.
- **Text that fits.** Long lines wrap with a marker, line numbers sit in a gutter, the line the cursor is on is lit, and the cursor keeps a margin to the edge as it scrolls. The text is centered in a block of at most 100 columns.
- **Languages.** Rust, TOML, JSON, Markdown, Bash, Python, JavaScript, TypeScript (and TSX), YAML, Go, C, C++, HTML and CSS are in the default config, with grammars pinned to a commit. A language is any name in `[languages.<name>]` with the endings of its files, and what it says about its grammar, its text width and its tab width. A width can be a number or a command, so Rust asks `rustfmt` what it would format a file with. Any language or grammar can say `inherits = "other"` to be that item with changes, and an item named with a `_` first is only for inheriting from. Syntax highlighting is with tree-sitter grammars that are built from the sources the config names and never bundled in the binary. `wend grammar build` builds them into a cache, from a git commit or a folder of yours or files you already built, and `wend grammar list` says what is built.
- **A command line** on `:`. A command is the name of an action, so anything you can bind you can type.
- **Find in the file** on `/`, searching as you type.
- **Shell commands.** `:sh ls | wc -l` runs a command and shows what it prints in a window as it comes in, with the same keys as the text, so it can be searched and scrolled. Closing the window with `Esc` stops the command.
- **Search the project.** `<leader>f` lists the files that match a query and `<leader>/` the lines that do, and `Enter` opens the result.
- **Config and themes.** One file for every setting and key, and eleven built-in themes.
- **Language server diagnostics.** Configured language servers start for trusted project roots, report diagnostics underlined, in a hover box, and in a diagnostics list, and show their status and logs. `<space>k` shows what the server says of the text under the cursor, such as its type and docs, and `<space>K` goes into it to scroll and copy. `<space>a` lists what the server can do about the selection, with a preview of the change each one makes, and `Enter` does it. In insert mode, completions come up as you type words, each with a mark of its kind and what the server says it is. `Tab` and `Shift-Tab` go through them, `Enter` takes the one picked (the rest of its word shows dim in the text, and what it imports shows under the list), and `Esc` closes them. A new line, with `Enter`, `o` or `O`, starts at the depth of the line it comes from, one deeper after `{`, `(` or `[`.
- **An agent workspace, early.** `<leader>h` opens a chat with an agent (`agy` or `opencode`), `<leader>p` shows the tasks and their progress and `<leader>i` the inbox. Accepting work, review and `/setup` are not built yet.
- **Fast drawing.** Only the cells that changed since the last frame are written to the terminal.

Not yet: waypoints, more LSP requests (go to definition, rename), merging a change on disk into unsaved edits (a warning says so for now), remote editing. [TODO.md](../TODO.md) has the order they come in.

## Keys

Normal and select mode share a keymap, select only makes motions extend the selection. `<leader>` is the space bar.

| Key             | Does                                    |
| --------------- | --------------------------------------- |
| `h` `l`         | one grapheme left, right                |
| `j` `k`         | one row down, up                        |
| `w` `b`         | select the next, previous word          |
| `e`             | select to the end of the word           |
| `f` `t`         | then a character: select to the next one, up to it |
| `{` `}`         | select back to the paragraph start, the paragraph |
| `m`             | to the matching bracket                 |
| `H` `L`         | start, end of the line                  |
| `gh` `gl`       | the same, start and end of the line     |
| `J` `K`         | to the last, first row on screen        |
| `<C-d>` `<C-u>` | half a screen down, up                  |
| `gs` `ge`       | start, end of the file                  |
| `i` `a`         | insert at the start, append after the selection, `Esc` to leave |
| `I` `A`         | insert at the start, append at the end of the line |
| `o` `O`         | open a line below, above and insert     |
| `c`             | change: delete the selection and insert |
| `Esc`           | drop the selection, back to normal mode |
| `d`             | delete the selection                    |
| `x`             | select the screen row                   |
| `%`             | select all                              |
| `;`             | drop the selection down to the cursor   |
| `u`             | revert to the last save                 |
| `v`             | toggle select mode                      |
| `:`             | type a command, `Enter` runs it         |

Saving and quitting are commands and have no key by default: `:save` or `:w` (`:write`, and `:w path` to write to another file), `:quit` or `:q`.

`/` opens a prompt along the bottom that searches the text as you type: the match is selected, so `d` deletes it. `Enter` keeps it and `Esc` goes back to where you were. `n` and `N` then select the next and the previous match, wrapping around, and in select mode they extend the selection. A query with no capital ignores case. Every match is highlighted, as you type and after `Enter`, so you see where `n` and `N` will go. Confirming an empty query (`/` then `Enter`) clears it.

`<leader>f` opens the search: type a query, and the files that match are listed under it. `Esc` moves from the query to the list, `j` and `k` move in it, `i` goes back to the query and `Enter` opens the file the cursor is on. `<leader>/` is the same search over the text in the files, and `Enter` opens the file on the line of the result. On a terminal at least 120 columns wide, the file of the result the cursor is on is shown beside the search, at the matching line for a text search. `Tab` moves into that preview, where the keys move and search as in any file and `Enter` opens it on the line of the cursor, and `Tab` or `Esc` moves back. What finds them are the `files` and `text` commands of `[search]`, which need `rg` installed by default and match the query as plain text. Swap the second `rg` for `fzf --filter "$WEND_QUERY"` to match fuzzily.

## Config

The config file is `$XDG_CONFIG_HOME/wend/config.toml`, or `~/.config/wend/config.toml`. It holds every setting, with a comment on each, so the file is the documentation.

With no config file wend uses the defaults. `wend config default` prints them as a file, so `wend config default > ~/.config/wend/config.toml` gives you one to edit, and `wend config check` reads your file and says what is wrong with it. A config that is wrong never stops wend: it starts on the defaults and says why in a message. The same file is in the repo as [`config/default.toml`](../config/default.toml). A setting the file leaves out keeps its default.

Bindings in the file go over the defaults. Bind a combo to `[]` to remove it, so `h = []` removes the left key. Nothing is bound to save or quit by default, so add `s = "save"` and `q = "quit"` to `[keys.scratch.normal]` if you want them.

For example:

```toml
theme = "nord"

[keys.scratch.normal]
s = "save"
q = "quit"

[keys.normal]
h = []
```

Keys come in tables per mode. `[keys.normal]`, `[keys.select]` and `[keys.insert]` hold the motions and edits every text box answers to, the editor and the command line alike. What is about the document and the editor (`:`, and whatever you bind to `save` or `quit`) is in `[keys.scratch.<mode>]`, and the command line has `[keys.command.<mode>]` for what only it does, such as `Enter`. A target's table goes over the shared one.

A command is the name of an action, such as `:save`, `:left` or `:open src/main.rs`.

## Themes

The built-in themes are the files in the repo's [`themes`](../themes) folder, compiled into the binary: Default, Mellow, Catppuccin Mocha, Tokyo Night, Gruvbox Dark, Nord, Dracula, Rosé Pine, One Dark, Solarized Dark and Solarized Light. Pick one with `theme = "name"` in the config file; it is `default` until you do.

To make your own, print a built-in theme and save it as `<name>.toml` in the `themes` folder next to the config file: `wend theme default > ~/.config/wend/themes/dusk.toml`. Every theme file explains itself, with a comment on every rule that says what it colors and an example. A theme file in that folder is loaded when it is the selected theme, and goes before a built-in theme of the same name.

To add a theme that ships with wend, run `just theme <name>` in a checkout. It copies `themes/default.toml` to `themes/<name>.toml`, and the next build lists it as a built-in theme, with no code to change.

A theme file says every rule. A rule sets a `foreground` and a `background` as `#rrggbb`, and `modifiers` from `bold`, `dim`, `italic`, `underline` and `strikethrough`. It can also set the kind of `underline` (`line`, `double`, `curly`, `dotted` or `dashed`) and an `underline_color` for the line alone, which is how the `diagnostic_` rules mark what a language server finds wrong. Layers stack (plain text, then the highlight, the diagnostic, the current line, the selection or a match of the search, and the cursor), and a layer only changes what it sets. The selection and the cursor can also change with the mode: `cursor_select`, `cursor_insert`, `selection_select` and `selection_insert` go over `cursor` and `selection`, and normal mode uses those as they are. The cursor is your terminal's own. A theme with `cursor_drawn_by = "wend"` draws it with the `cursor` rules instead, and the built-in themes color those by mode, so you can tell select and insert mode at a glance.
