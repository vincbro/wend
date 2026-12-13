use std::{fs, path::PathBuf, sync::mpsc};

use proptest::{prelude::*, test_runner::Config as Runner};
use wend_core::{FilePath, Rope, config::Config};

use super::*;
use crate::files::testing::folder;

#[derive(Debug, Clone)]
enum Call {
    Sync { file: usize, language: usize },
    Save { file: usize },
    Close { file: usize },
    Heard { server: usize, closed: bool },
    Trust { project: usize, trusted: bool },
}

/// Two projects and a folder in neither, and a file whose name needs escaping.
const FILES: [&str; 4] = ["a/x", "a/deep/é #", "b/x", "x"];

/// The folders that are trusted or not: all of them, and each project.
const PROJECTS: [&str; 3] = ["", "a", "b"];

/// A language whose server runs, one whose server can't, one with no server and an unknown one.
const LANGUAGES: [&str; 4] = ["runs", "missing", "plain", "unknown"];

const CONFIG: &str = r#"
[servers.cat]
command = "cat"
roots = ["marker"]
[servers.gone]
command = "wend-no-such-server"
[languages.runs]
servers = ["cat"]
[languages.missing]
servers = ["gone"]
[languages.plain]
"#;

fn call() -> impl Strategy<Value = Call> {
    prop_oneof![
        3 => (0..FILES.len(), 0..LANGUAGES.len())
            .prop_map(|(file, language)| Call::Sync { file, language }),
        1 => (0..FILES.len()).prop_map(|file| Call::Close { file }),
        1 => (0..FILES.len()).prop_map(|file| Call::Save { file }),
        1 => (0..8_usize, any::<bool>())
            .prop_map(|(server, closed)| Call::Heard { server, closed }),
        2 => (0..PROJECTS.len(), any::<bool>())
            .prop_map(|(project, trusted)| Call::Trust { project, trusted }),
    ]
}

fn projects() -> PathBuf {
    let folder = folder("lsp-fuzz");
    for project in ["a/deep", "b"] {
        fs::create_dir_all(folder.join(project)).unwrap();
    }
    fs::write(folder.join("a/marker"), "").unwrap();
    folder
}

fn manager(input: mpsc::Sender<Input>) -> (Manager, mpsc::Receiver<Message>) {
    let grammars = Config::parse(CONFIG).unwrap().grammars;
    let (messages, waiting) = mpsc::channel();
    let manager = Manager {
        languages: Languages::new(CONFIG, grammars, None).unwrap(),
        input,
        messages,
        servers: Vec::new(),
        trust: Trust::default(),
        documents: BTreeMap::new(),
        unsaid: BTreeSet::new(),
        told: BTreeMap::new(),
    };
    (manager, waiting)
}

proptest! {
    // Each case starts processes, so only a few of them run
    #![proptest_config(Runner::with_cases(Runner::default().cases / 16 + 1))]

    #[test]
    fn a_server_runs_only_where_trusted_and_each_allowed_document_has_one(
        calls in prop::collection::vec(call(), 0..16),
    ) {
        let folder = projects();
        let (input, answers) = mpsc::channel();
        let (mut manager, _waiting) = manager(input);

        for call in calls {
            match call {
                Call::Sync { file, language } => {
                    let document = Document {
                        language: LANGUAGES[language].into(),
                        version: 1,
                        rope: Rope::from("x"),
                    };
                    let path = FilePath::new(&folder.join(FILES[file])).unwrap();
                    manager.sync(&path, document);
                }
                Call::Save { file } => {
                    manager.saved(FilePath::new(&folder.join(FILES[file])).unwrap());
                }
                Call::Close { file } => {
                    let path = FilePath::new(&folder.join(FILES[file])).unwrap();
                    manager.close(&path);
                    prop_assert!(!manager.documents.contains_key(&path), "{path:?} is kept");
                }
                Call::Heard { server, closed } if !manager.servers.is_empty() => {
                    let heard = if closed {
                        Heard::Closed
                    } else {
                        Heard::Message(serde_json::json!({"id": 1, "result": {}}))
                    };
                    manager.heard(server % manager.servers.len(), heard);
                }
                Call::Heard { .. } => {}
                Call::Trust { project, trusted } => {
                    manager.set_trust(&folder.join(PROJECTS[project]), trusted);
                }
            }
            // Also that none runs where it isn't trusted
            manager.check_invariants();
            for (path, document) in &manager.documents {
                let allowed = manager.is_allowed(path, document);
                let has_one = manager.servers.iter().any(|slot| {
                    !slot.is_revoked() && path.as_path().starts_with(&slot.root)
                });
                prop_assert!(!allowed || has_one, "{path:?} has no server");
            }
        }

        let failed = manager
            .servers
            .iter()
            .filter(|slot| matches!(slot.state, SlotState::Failed))
            .count();
        let said = answers
            .try_iter()
            .filter(|input| {
                matches!(
                    input,
                    Input::Server {
                        state: ServerState::Failed { .. },
                        ..
                    }
                )
            })
            .count();
        prop_assert_eq!(said, failed, "each failure is said once");
        drop(fs::remove_dir_all(folder));
    }
}
