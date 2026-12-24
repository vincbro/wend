//! What a user can change about the editor. The frontend reads it from wherever it lives and
//! sends it in, because the core never touches the disk. `config/default.toml` in the repo is
//! the one place the defaults are written down: `DEFAULT` is that file, and a user's file
//! goes over it.

use serde::Deserialize;
use toml_edit::{DocumentMut, Item, Table, de};
use wend_term::canvas::Border;

mod actions;
mod chord;
mod error;
mod grammars;
mod inherit;
mod keys;
mod languages;
pub(crate) mod notation;
mod resolvable;
mod runners;
mod servers;
mod settings;
pub use actions::Actions;
pub use chord::{Chord, Stroke};
pub use error::{Error, Result};
pub use grammars::{Build, Files, Git, Grammar, Grammars, Mode, Part, Source};
pub use keys::{Bindings, KeyTrees, Keys, Leader, Overrides, Target};
pub use languages::Languages;
pub use resolvable::Resolvable;
pub use runners::{Runner, Runners};
pub use servers::{Server, Servers, Value};
pub use settings::{
    Animation, Completion, Diagnostics, Harness, Hover, LanguageSettings, Level, LineNumbers,
    Messages, Millis, Scroll, Search, Text,
};
pub use wend_widgets::notifications::Motion;

/// The default config as a file, with a comment on every setting. A config file only needs to
/// hold what it changes.
pub const DEFAULT: &str = include_str!("../../../config/default.toml");

/// The settings of the editor.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The name of the theme the frontend draws with. The core only carries it.
    pub theme: Box<str>,
    pub border: Border,
    pub keys: Keys,
    pub scroll: Scroll,
    pub text: Text,
    pub line_numbers: LineNumbers,
    pub search: Search,
    pub messages: Messages,
    pub animation: Animation,
    pub harness: Harness,
    pub diagnostics: Diagnostics,
    pub hover: Hover,
    pub completion: Completion,
    /// Which language each file is, by its ending.
    pub languages: Languages,
    /// Where the grammars the languages are highlighted with come from.
    pub grammars: Grammars,
    /// The language servers a language may list, which the frontend runs.
    pub servers: Servers,
    /// Named ACP agent runner profiles (`[runners.<name>]`) with per-tier models.
    pub runners: Runners,
}

impl Default for Config {
    fn default() -> Self {
        Self::parse("").expect("the default config file is a valid config")
    }
}

impl Config {
    /// Reads the text of a config file. A setting it leaves out keeps its value from
    /// `DEFAULT`, and a combo it binds to an empty list loses its default binding.
    pub fn parse(text: &str) -> Result<Self> {
        Ok(de::from_document(merged(text)?)?)
    }
}

/// The default config with what the file `text` says laid over it, before it is read as a
/// config. The frontend reads the parts of it that the core doesn't, such as what a language
/// does with a command.
pub fn merged(text: &str) -> Result<DocumentMut> {
    let mut document: DocumentMut = DEFAULT.parse()?;
    let file: DocumentMut = text.parse()?;
    merge(document.as_table_mut(), file.into_table());
    for collection in ["languages", "grammars", "servers", "runners"] {
        if let Some(Item::Table(items)) = document.as_table_mut().get_mut(collection) {
            inherit::resolve(collection, items)?;
        }
    }
    Ok(document)
}

/// Lays what `file` says over `base`, going into the sections both have.
fn merge(base: &mut Table, file: Table) {
    for (key, item) in file {
        // An inline table is a section too, so `scroll = { margin = 0 }` merges like `[scroll]`
        match item.into_table() {
            Ok(section) => merge_section(base, &key, section),
            Err(value) => {
                base.insert(&key, value);
            }
        }
    }
}

/// Merges `section` into the section `base` has under `key`, or adds it when `base` has none.
fn merge_section(base: &mut Table, key: &str, section: Table) {
    match base.get_mut(key) {
        Some(Item::Table(inner)) => merge(inner, section),
        _ => {
            base.insert(key, Item::Table(section));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::{error, time::Duration};

    use super::*;
    use crate::input::key::{Key, KeyCode};

    fn chord(text: &str) -> Chord {
        text.parse().unwrap()
    }

    #[test]
    fn the_settings_of_the_text_after_a_line_are_gone() {
        for setting in [
            "inline = \"hint\"",
            "marker = \"x\"",
            "show_count = true",
            "gap = 4",
        ] {
            let error = Config::parse(&format!("[diagnostics]\n{setting}\n")).unwrap_err();
            let Error::Invalid(error) = error else {
                panic!("{setting}: {error}");
            };
            assert!(
                error.to_string().contains("unknown field"),
                "a config of the old kind says what is unknown: {error}"
            );
        }
    }

    #[test]
    fn the_default_file_is_a_config() {
        let config = Config::default();

        assert_eq!(&*config.theme, "default");
        assert!(
            config.keys.normal.contains_key(&chord("h")),
            "it binds keys"
        );
        assert!(config.keys.insert.contains_key(&chord("<esc>")));
    }

    #[test]
    fn the_default_config_has_rust_analyzer_and_a_file_may_change_a_field_of_it() {
        let default = Config::default();
        let server = default.servers.get("rust-analyzer").unwrap();
        assert_eq!(&*server.command, "rust-analyzer");
        assert_eq!(
            &*server.roots,
            ["Cargo.toml".into(), "rust-project.json".into()]
        );

        let config = Config::parse("[servers.rust-analyzer]\nargs = [\"-v\"]\n").unwrap();
        let changed = config.servers.get("rust-analyzer").unwrap();
        assert_eq!(&*changed.args, ["-v".into()], "the field is the file's");
        assert_eq!(&*changed.command, "rust-analyzer", "the rest stays");
    }

    #[test]
    fn a_server_inherits_from_another_and_a_template_is_not_a_server() {
        let config = Config::parse(
            "[servers._base]\ncommand = \"base\"\nroots = [\".git\"]\n\
             [servers.child]\ninherits = \"_base\"\nargs = [\"x\"]\n",
        )
        .unwrap();

        let child = config.servers.get("child").unwrap();
        assert_eq!(&*child.command, "base", "taken from the parent");
        assert_eq!(&*child.args, ["x".into()], "its own");
        assert!(config.servers.get("_base").is_none(), "only for inheriting");
    }

    #[test]
    fn an_empty_file_is_the_default_config() {
        assert_eq!(Config::parse("").unwrap(), Config::default());
    }

    #[test]
    fn a_binding_goes_over_the_defaults() {
        let config =
            Config::parse("[keys.normal]\n\"<leader>z\" = \"revert\"\n\"z\" = \"up\"\n").unwrap();
        let default = Config::default();

        assert_eq!(config.keys.normal.len(), default.keys.normal.len() + 2);
        assert_eq!(
            config.keys.normal[&chord("h")],
            default.keys.normal[&chord("h")],
            "what the file doesn't mention stays"
        );
    }

    #[test]
    fn the_shared_tables_hold_only_text_box_actions() {
        assert!(
            matches!(
                Config::parse("[keys.normal]\nz = \"quit\"\n"),
                Err(Error::Invalid(_))
            ),
            "quitting is the editor's, so it goes in a target's table"
        );
        assert!(
            Config::parse("[keys.scratch.normal]\nz = \"quit\"\n").is_ok(),
            "and the scratch's table takes it"
        );
    }

    #[test]
    fn a_targets_table_wins_over_the_shared_one_and_can_unbind_it() {
        let config = Config::parse("[keys.scratch.normal]\nh = \"right\"\nl = []\n").unwrap();

        let trees = config.keys.trees(Target::Scratch).unwrap();
        let shared = config.keys.trees(Target::TextBox).unwrap();
        let key = |c| Key::new(KeyCode::Char(c));
        assert_ne!(
            format!("{:?}", trees.normal.get(&[key('h')])),
            format!("{:?}", shared.normal.get(&[key('h')])),
            "h means something else in the scratch"
        );
        assert!(
            trees.normal.get(&[key('l')]).is_none(),
            "l is unbound there"
        );
        assert!(
            shared.normal.get(&[key('l')]).is_some(),
            "and still bound elsewhere"
        );
    }

    #[test]
    fn an_empty_list_unbinds() {
        let config = Config::parse("[keys.normal]\nq = []\n").unwrap();

        assert!(!config.keys.normal.contains_key(&chord("q")));
    }

    #[test]
    fn the_leader_can_move() {
        let config = Config::parse("[keys]\nleader = \"<C-a>\"\n").unwrap();

        assert_ne!(config.keys.leader, Config::default().keys.leader);
    }

    #[test]
    fn settings_are_read_over_the_defaults() {
        let config = Config::parse("theme = \"dusk\"\n[text]\ntab_width = 2\n").unwrap();

        assert_eq!(&*config.theme, "dusk");
        assert_eq!(config.text.tab_width.get(), 2);
        assert_eq!(
            config.scroll,
            Config::default().scroll,
            "a section the file lacks stays"
        );
    }

    #[test]
    fn the_times_of_the_animations_are_in_milliseconds_and_none_turns_one_off() {
        let default = Config::default().animation;
        assert_eq!(default.open.duration(), Duration::from_millis(100));
        assert_eq!(default.close.duration(), Duration::from_millis(80));
        assert!(
            default.close.duration() < default.open.duration(),
            "a window leaves faster than it comes"
        );

        let config = Config::parse("[animation]\nopen = 0\nmessage_in = 50\n").unwrap();

        assert!(config.animation.open.is_zero());
        assert_eq!(
            config.animation.message_in.duration(),
            Duration::from_millis(50)
        );
        assert_eq!(config.animation.close, default.close, "the rest stays");
    }

    #[test]
    fn an_animation_that_is_not_a_setting_is_an_error() {
        assert!(Config::parse("[animation]\nspeed = 3\n").is_err());
        assert!(Config::parse("[animation]\nopen = -1\n").is_err());
    }

    #[test]
    fn an_inline_table_merges_like_a_section() {
        let config = Config::parse("scroll = { margin = 0 }\n").unwrap();

        assert_eq!(config.scroll.margin, 0);
        assert_eq!(config.keys, Config::default().keys);
    }

    #[test]
    fn bad_files_are_errors() {
        assert!(
            Config::parse("[keys.normal]\nx = \"fly\"\n").is_err(),
            "no such action"
        );
        assert!(
            Config::parse("[keys.normal]\n\"<nope>\" = \"quit\"\n").is_err(),
            "no such key"
        );
        assert!(
            Config::parse("[keys.normal]\ng = \"quit\"\n").is_err(),
            "g starts gs and ge"
        );
        assert!(
            Config::parse("[keys.norml]\n").is_err(),
            "a typo is not ignored"
        );
        assert!(
            Config::parse("[text]\ntab_width = 0\n").is_err(),
            "a tab has a width"
        );
        assert!(Config::parse("[scroll\n").is_err(), "not TOML");
    }

    #[test]
    fn escape_cannot_be_bound_to_something_that_never_runs_out() {
        for config in [
            "[keys.normal]\n\"<esc>\" = \"insert_mode\"\n",
            "[keys.select]\n\"<esc>\" = \"insert_mode\"\n",
            "[keys.insert]\n\"<esc>\" = \"select_mode\"\n",
            "[keys.servers.normal]\n\"<esc>\" = \"quit\"\n",
            "[keys.normal]\n\"<esc>\" = []\n\"<esc>x\" = \"left\"\n",
        ] {
            assert!(
                Config::parse(config).is_err(),
                "an overlay would never see an escape it could close on: {config}"
            );
        }
    }

    #[test]
    fn an_escape_that_is_held_is_blamed_on_the_table_that_binds_it() {
        let cases = [
            (
                "[keys.normal]\n\"<esc>\" = \"insert_mode\"\n",
                "[keys.normal]",
            ),
            (
                "[keys.insert]\n\"<esc>\" = \"select_mode\"\n",
                "[keys.insert]",
            ),
            (
                "[keys.servers.select]\n\"<esc>\" = \"quit\"\n",
                "[keys.servers.select]",
            ),
        ];
        for (config, table) in cases {
            let error = Config::parse(config).unwrap_err();
            let said = with_causes(&error);
            assert!(said.contains(table), "{table} is not named in: {said}");
        }
    }

    /// The message of `error` and of everything that caused it.
    fn with_causes(error: &Error) -> String {
        let mut said = error.to_string();
        let mut cause = error::Error::source(error);
        while let Some(error) = cause {
            said.push_str(": ");
            said.push_str(&error.to_string());
            cause = error.source();
        }
        said
    }

    #[test]
    fn the_config_in_the_readme_is_valid() {
        let readme = include_str!("../../../README.md");
        let (_, rest) = readme.split_once("```toml\n").unwrap();
        let (example, _) = rest.split_once("```").unwrap();
        Config::parse(example).unwrap();
    }

    #[test]
    fn escape_can_be_unbound() {
        assert!(Config::parse("[keys.normal]\n\"<esc>\" = []\n").is_ok());
    }

    #[test]
    fn an_overlay_table_binds_only_its_own_group_and_the_editors() {
        assert!(
            Config::parse("[keys.test.normal]\nx = \"left\"\n").is_err(),
            "a motion is the text box's"
        );
        assert!(
            Config::parse("[keys.test.normal]\nx = \"save\"\n").is_err(),
            "saving is the scratch's"
        );
        assert!(
            Config::parse("[keys.test.normal]\nx = [\"quit\", \"lsp\"]\n").is_ok(),
            "the editor's group is allowed, in a list too"
        );
    }

    #[test]
    fn find_prompt_requires_close_find() {
        let config = "[keys.find.normal]\n\"<esc>\" = []\n\"<enter>\" = []\nq = \"quit\"\n[keys.find.insert]\n\"<esc>\" = []\n\"<enter>\" = []\n";
        assert!(
            Config::parse(config).is_err(),
            "only close_find closes the prompt"
        );
    }
}
