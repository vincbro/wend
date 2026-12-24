use std::{fs, path::Path, sync::mpsc, thread};

use anyhow::Result;
use wend_core::{
    input::{DirEntry, Input},
    output::Output,
};
use wend_term::frame::Frame;

use crate::{
    files::Files,
    harness_worker::HarnessWorker,
    language::Languages,
    lsp::{Document, Lsp},
    preview::Previews,
    search::Search,
    shell::Shell,
    watch::Watch,
};

/// What the draw loop does with an output once the router has seen it. Everything that isn't
/// drawing is already on the thread that does it.
pub(crate) enum Routed {
    /// A frame to draw, the only work the draw loop does.
    Frame(Frame),
    /// The editor is ending.
    Quit,
    /// Another thread has it, and tells the editor what it finds as input.
    Handed,
}

/// Matches each output of the editor and hands it to the thread that does the work, so the draw
/// loop never waits for a disk, a process or a language. Nothing here blocks: a method of a
/// worker either sends a request down a channel or starts a thread.
pub(crate) struct Router {
    files: Files,
    search: Search,
    previews: Previews,
    shell: Shell,
    harness: HarnessWorker,
    lsp: Lsp,
    languages: Languages,
    watch: Watch,
    input: mpsc::Sender<Input>,
}

impl Router {
    #[allow(
        clippy::too_many_arguments,
        reason = "wires every background worker into the single router"
    )]
    pub(crate) fn new(
        files: Files,
        search: Search,
        shell: Shell,
        harness: HarnessWorker,
        lsp: Lsp,
        languages: Languages,
        watch: Watch,
        input: mpsc::Sender<Input>,
    ) -> Self {
        Self {
            files,
            search,
            previews: Previews::new(input.clone()),
            shell,
            harness,
            lsp,
            languages,
            watch,
            input,
        }
    }

    /// Hands `output` to the thread that does what it asks, or gives back what the draw loop
    /// does itself.
    pub(crate) fn route(&mut self, output: Output) -> Result<Routed> {
        match output {
            Output::Frame(frame) => return Ok(Routed::Frame(frame)),
            Output::Quit => return Ok(Routed::Quit),
            Output::Harness(command) => self.harness.send(command),
            // The thread of the editor waits for it, and sends none on
            Output::Wake(_) => {}
            Output::Document {
                path,
                language,
                version,
                rope,
            } => {
                // Told for each version, which the thread of the watch takes as no news
                self.watch.open(path.clone());
                // A file of no language has no server
                if let Some(language) = language {
                    let document = Document {
                        language: language.as_str().into(),
                        version,
                        rope,
                    };
                    self.lsp.document(path, document);
                }
            }
            Output::Close { path } => {
                self.watch.close(path.clone());
                self.lsp.close(path);
            }
            Output::Hover {
                id,
                path,
                version,
                at,
            } => self.lsp.hover(id, path, version, at),
            Output::Completion {
                id,
                path,
                version,
                at,
                trigger,
            } => self.lsp.completion(id, path, version, at, trigger),
            Output::ResolveCompletion {
                id,
                path,
                version,
                raw,
            } => self.lsp.resolve_completion(id, path, version, raw),
            Output::CodeActions {
                id,
                path,
                version,
                range,
                problems,
            } => self.lsp.code_actions(id, path, version, range, problems),
            Output::Trust { folder, trusted } => self.lsp.trust(folder, trusted),
            Output::Save { to, rope } => self.files.save(to, rope)?,
            Output::Read { path, line } => self.files.read(path, line)?,
            Output::Search { id, kind, query } => self.search.start(id, kind, &query),
            Output::Preview { id, path } => self.previews.read(id, path),
            Output::ListDir { path } => spawn_list_dir(path, self.input.clone()),
            Output::Shell { id, command } => self.shell.start(id, &command),
            Output::ShellStop { id } => self.shell.stop(id),
            Output::Language { tag, path } => self.languages.ask(tag, &path, &self.input),
            Output::Grammar { tag } => self.languages.ask_grammar(tag, &self.input),
        }
        Ok(Routed::Handed)
    }
}

fn spawn_list_dir(path: Box<Path>, tx: mpsc::Sender<Input>) {
    thread::spawn(move || {
        let entries = read_dir_entries(&path);
        drop(tx.send(Input::DirEntries { path, entries }));
    });
}

fn read_dir_entries(path: &Path) -> Box<[DirEntry]> {
    let Ok(read_dir) = fs::read_dir(path) else {
        return Box::default();
    };
    let mut entries: Vec<DirEntry> = read_dir
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            if name == ".git" {
                return None;
            }
            let is_dir = entry.file_type().is_ok_and(|kind| kind.is_dir());
            Some(DirEntry {
                name: name.into(),
                is_dir,
            })
        })
        .collect();
    entries.sort_by(|left, right| {
        right.is_dir.cmp(&left.is_dir).then_with(|| {
            left.name
                .bytes()
                .map(|byte| byte.to_ascii_lowercase())
                .cmp(right.name.bytes().map(|byte| byte.to_ascii_lowercase()))
        })
    });
    entries.into_boxed_slice()
}

#[cfg(test)]
mod tests {
    use std::{
        env, fs, iter,
        path::{Path, PathBuf},
        process,
        time::Duration,
    };

    use wend_core::{
        FilePath, Rope, config::Config, input::action::SearchKind, output::SaveTarget,
        server::ServerState,
    };
    use wend_syntax::LanguageTag;
    use wend_term::frame::Area;

    use super::*;
    use crate::{
        files::{
            Files,
            testing::{folder, pipe},
        },
        trust::Trust,
    };

    fn start(input: &mpsc::Sender<Input>) -> Router {
        let config = Config::default();
        Router::new(
            Files::new(input.clone(), |_| {}),
            Search::new(&config.search, input.clone()),
            Shell::new(input.clone()),
            HarnessWorker::new(
                config.harness.clone(),
                config.runners.clone(),
                PathBuf::from("."),
                input.clone(),
            ),
            Lsp::new(
                Languages::new("", Config::default().grammars, None).unwrap(),
                Trust::default(),
                input.clone(),
            ),
            Languages::new("", config.grammars, None).unwrap(),
            Watch::new(input.clone()),
            input.clone(),
        )
    }

    fn is_handed(routed: &Routed) -> bool {
        matches!(routed, Routed::Handed)
    }

    #[test]
    fn only_a_frame_and_the_end_are_left_to_the_draw_loop() {
        let (input, _answers) = mpsc::channel();
        let mut router = start(&input);
        let area = Area::new(4, 2);

        assert!(
            matches!(
                router.route(Output::Frame(Frame::new(area, None))).unwrap(),
                Routed::Frame(_)
            ),
            "a frame is drawn on the draw loop"
        );
        assert!(
            matches!(router.route(Output::Quit).unwrap(), Routed::Quit),
            "the end is the draw loop's too"
        );
    }

    #[test]
    fn every_other_output_is_handed_on_while_the_files_are_busy() {
        let folder = folder("router");
        // A write to a pipe nobody reads waits for good, so whatever touches the disk on the
        // thread that routes would never come back
        let pipe = pipe(&folder);
        let (input, answers) = mpsc::channel();
        let mut router = start(&input);
        let tag = LanguageTag::new("rust");

        let outputs = [
            Output::Save {
                to: SaveTarget::Own {
                    path: FilePath::new(&pipe).unwrap(),
                    name: pipe.as_path().into(),
                },
                rope: Rope::from("x"),
            },
            Output::Read {
                path: folder.join("a.txt").into(),
                line: None,
            },
            Output::Language {
                tag: tag.clone(),
                path: folder.join("a.rs").into(),
            },
            Output::Grammar { tag },
            Output::Search {
                id: 1,
                kind: SearchKind::Files,
                query: "".into(),
            },
            Output::Preview {
                id: 1,
                path: folder.join("a.txt").into(),
            },
            Output::Shell {
                id: 2,
                command: "true".into(),
            },
            Output::ShellStop { id: 2 },
        ];
        for output in outputs {
            assert!(
                is_handed(&router.route(output).unwrap()),
                "the work isn't done by the router"
            );
        }

        // The read is behind the write, so the file is not read yet, though the router is done
        assert!(
            !iter::from_fn(|| answers.recv_timeout(Duration::from_millis(300)).ok())
                .any(|answer| matches!(answer, Input::File { .. } | Input::Missing { .. })),
            "the read waits behind the write on the thread of the files"
        );

        // Let the write end, and the thread of the files goes on
        fs::read(&pipe).unwrap();
        drop(fs::remove_dir_all(folder));
    }

    #[test]
    fn documents_and_trust_answers_reach_the_servers() {
        let config = "[servers.gone]\ncommand = \"wend-no-such-server\"\n\
                      [languages.x]\nservers = [\"gone\"]\n";
        let grammars = Config::parse(config).unwrap().grammars;
        let languages = Languages::new(config, grammars, None).unwrap();
        let (input, answers) = mpsc::channel();
        let mut router = Router::new(
            Files::new(input.clone(), |_| {}),
            Search::new(&Config::default().search, input.clone()),
            Shell::new(input.clone()),
            HarnessWorker::new(
                Config::default().harness,
                Config::default().runners,
                PathBuf::from("."),
                input.clone(),
            ),
            Lsp::new(languages.clone(), Trust::default(), input.clone()),
            languages,
            Watch::new(input.clone()),
            input.clone(),
        );
        let document = Output::Document {
            path: FilePath::new(Path::new("/p/a.x")).unwrap(),
            language: Some(LanguageTag::new("x")),
            version: 1,
            rope: Rope::from("x"),
        };
        assert!(is_handed(&router.route(document).unwrap()));
        let trust = Output::Trust {
            folder: Path::new("/p").into(),
            trusted: true,
        };
        assert!(is_handed(&router.route(trust).unwrap()));

        let mut said = iter::from_fn(|| answers.recv_timeout(Duration::from_secs(10)).ok());
        assert!(
            said.any(|input| matches!(
                input,
                Input::Server {
                    state: ServerState::Failed { .. },
                    ..
                }
            )),
            "the server of the document was tried once its folder was trusted"
        );
    }

    #[test]
    fn read_dir_entries_hides_git_and_sorts_dirs_before_files_case_insensitively() {
        let dir = env::temp_dir().join(format!("wend-router-listdir-{}", process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(dir.join(".git")).unwrap();
        fs::create_dir_all(dir.join("Beta")).unwrap();
        fs::create_dir_all(dir.join("alpha")).unwrap();
        fs::write(dir.join("Zed.rs"), "").unwrap();
        fs::write(dir.join("a.rs"), "").unwrap();

        let entries = read_dir_entries(&dir);
        let names: Vec<(&str, bool)> = entries
            .iter()
            .map(|entry| (entry.name.as_ref(), entry.is_dir))
            .collect();
        assert_eq!(
            names,
            [
                ("alpha", true),
                ("Beta", true),
                ("a.rs", false),
                ("Zed.rs", false),
            ]
        );
        drop(fs::remove_dir_all(&dir));
    }
}
