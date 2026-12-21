use std::result;

use toml_edit::{TomlError, de};

use crate::input;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the config isn't valid TOML")]
    Toml(#[from] TomlError),
    #[error("the config has a setting that is wrong or unknown")]
    Invalid(#[from] de::Error),
    #[error("a key combo can't be empty")]
    EmptyChord,
    #[error("`<` is never closed in `{0}`")]
    UnclosedBracket(Box<str>),
    #[error("unknown key `{0}`")]
    UnknownKey(Box<str>),
    #[error("`{0}` shifts a character, write the shifted character instead")]
    ShiftedCharacter(Box<str>),
    #[error(transparent)]
    Action(#[from] input::Error),
    #[error(
        "`[keys.{overlay}.<mode>]` binds nothing that closes it in any mode, so there is no way out of it"
    )]
    NoWayOut { overlay: &'static str },
    #[error(
        "`[keys.{table}]` has `<esc>` bound to more than `collapse_selection` and `normal_mode`, so a window would never close on it"
    )]
    EscapeHeld { table: Box<str> },
    #[error(
        "in {mode} mode, `{chord}` is bound to more than a text box action, which belongs in a target's table"
    )]
    NotTextBoxAction { mode: &'static str, chord: Box<str> },
    #[error("the leader can't be `<leader>`")]
    LeaderIsLeader,
    #[error(
        "the ending `{ending}` is claimed by both `{first}` and `{second}`, so take it out of one"
    )]
    EndingClaimed {
        ending: Box<str>,
        first: Box<str>,
        second: Box<str>,
    },
    #[error("the language `{0}` has an ending that is empty")]
    EmptyEnding(Box<str>),
    #[error("the name `{name}` is claimed by both `{first}` and `{second}`, so take it out of one")]
    NameClaimed {
        name: Box<str>,
        first: Box<str>,
        second: Box<str>,
    },
    #[error(
        "the language `{language}` has the name `{name}`, which is the language `{tag}`, so take it out"
    )]
    NameIsATag {
        name: Box<str>,
        language: Box<str>,
        tag: Box<str>,
    },
    #[error("the language `{0}` has a name that is empty")]
    EmptyName(Box<str>),
    #[error("the language `{0}` lists a server name that is empty")]
    EmptyLanguageServer(Box<str>),
    #[error("a server name can't be empty")]
    EmptyServerName,
    #[error("a runner name can't be empty")]
    EmptyRunnerName,
    #[error("in `[{collection}]`, `{name}` inherits from `{parent}`, which isn't there")]
    InheritsMissing {
        collection: &'static str,
        name: Box<str>,
        parent: Box<str>,
    },
    #[error(
        "in `[{collection}]`, `{name}` inherits from itself, through the items it inherits from"
    )]
    InheritsLoop {
        collection: &'static str,
        name: Box<str>,
    },
    #[error("in `[{collection}]`, `inherits` of `{name}` has to be the name of an item")]
    InheritsNotAName {
        collection: &'static str,
        name: Box<str>,
    },
    #[error(
        "the grammar `{name}` lists `{entry}`, and only `name:highlights` names another grammar"
    )]
    GrammarPart { name: Box<str>, entry: Box<str> },
    #[error(
        "the grammar `{name}` uses the highlights of `{refers}`, which the config doesn't have"
    )]
    GrammarRefMissing { name: Box<str>, refers: Box<str> },
    #[error("the grammar `{0}` uses its own highlights, through the grammars it names")]
    GrammarRefLoop(Box<str>),
    #[error("the grammar `{0}` has no `git`, `source` or `path` table")]
    GrammarNoTable(Box<str>),
    #[error(
        "the grammar `{name}` has {tables} tables, so say which it uses: add `use = \"…\"` to `[grammars.{name}]`"
    )]
    GrammarWhichMode { name: Box<str>, tables: Box<str> },
    #[error("the grammar `{name}` uses `{mode}`, and has no table for it")]
    GrammarModeMissing { name: Box<str>, mode: &'static str },
    #[error("the grammar `{name}` needs `{field}`")]
    GrammarMissing { name: Box<str>, field: &'static str },
    #[error("in {mode} mode, `{chord}` is bound as a key and also as the start of a longer combo")]
    Conflict { mode: &'static str, chord: Box<str> },
}

pub type Result<T> = result::Result<T, Error>;
