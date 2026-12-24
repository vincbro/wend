//! Interactive gallery of every `wend-core` UI element (`wend --ui [scene]`), driven through
//! real `Editor` instances with realistic fixture data.

use std::{
    collections::{BTreeMap, VecDeque},
    io,
    path::Path,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use wend_core::{
    FilePath,
    actions::{ActionsAnswer, Change, CodeAction},
    config::Config,
    diagnostics::{Diagnostic, Position, Severity, Unit},
    editor::Editor,
    input::{
        DirEntry, Failure, HarnessInput, HarnessState, HoverAnswer, Input, Message, PreviewFile,
        ShellEvent,
        action::{Action, EditorAction, SearchKind},
    },
    output::{HarnessOutput, Output},
    places::Places,
    server::{ServerKey, ServerState},
};
use wend_harness::{
    Event as HarnessEvent, InboxItem, InboxStatus, InputKind, InputOption, InputRequest,
    ModelGroup, ModelOverrides, OptionKind, ProjectRecord, ReasoningVariant, RunId, RunnerUsage,
    TaskRecord, TaskStatus, Usage, WorktreeRecord,
};
use wend_term::{
    event::{self, Event, Key, KeyCode},
    frame::{Area, Cell, CellPosition, Frame, Grapheme, Layer},
    screen::{self, Screen, TerminalGuard},
    style::{Color, Modifiers, Style},
    theme::Theme,
};
use wend_text::text::TextEdit;

use crate::{config, input};

const SAMPLE_ROOT: &str = "/workspace/wend";
const SAMPLE_FILE: &str = "/workspace/wend/src/editor.rs";

const SAMPLE_RUST: &str = r"//! Core editor loop and frame rendering.

use std::time::Duration;

pub struct Editor {
    dirty: bool,
    frame_count: u64,
}

impl Editor {
    pub fn new() -> Self {
        Self {
            dirty: true,
            frame_count: 0,
        }
    }

    pub fn tick(&mut self, elapsed: Duration) {
        if elapsed.as_millis() > 0 {
            self.frame_count += 1;
        }
    }

    pub fn render_if_dirty(&mut self) -> bool {
        let was_dirty = self.dirty;
        self.dirty = false;
        was_dirty
    }
}
";

const SAMPLE_SPEC: &str = "# Task: Unify sidebars and model picker\n\n\
## Objective\n\
Make `Progress` and `Inbox` sidebars share one `SidePanel` component and add grouped model + reasoning selection.\n\n\
## Checklist\n\
- Share border, title pill, and footer hint chrome\n\
- Hide zeroed idle counters to reduce visual noise\n\
- Probe ACP `configOptions` for available models\n\n\
```rust\n\
let panel = SidePanel::new(\"Progress\", Some(\"<leader>p\"));\n\
```\n";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SceneKind {
    Harness,
    Scratch,
    DiffPreview,
    Progress,
    Explorer,
    Search,
    Inbox,
    Question,
    Runners,
    Permission,
    Trust,
    Flow,
    QuickNote,
    Diagnostics,
    Servers,
    Hover,
    Notifications,
    Shell,
}

impl SceneKind {
    const ALL: &[Self] = &[
        Self::Harness,
        Self::Scratch,
        Self::DiffPreview,
        Self::Progress,
        Self::Explorer,
        Self::Search,
        Self::Inbox,
        Self::Question,
        Self::Runners,
        Self::Permission,
        Self::Trust,
        Self::Flow,
        Self::QuickNote,
        Self::Diagnostics,
        Self::Servers,
        Self::Hover,
        Self::Notifications,
        Self::Shell,
    ];

    const fn name(self) -> &'static str {
        match self {
            Self::Harness => "harness",
            Self::Scratch => "scratch",
            Self::DiffPreview => "diff",
            Self::Progress => "progress",
            Self::Explorer => "explorer",
            Self::Search => "search",
            Self::Inbox => "inbox",
            Self::Question => "question",
            Self::Runners => "runners",
            Self::Permission => "permission",
            Self::Trust => "trust",
            Self::Flow => "flow",
            Self::QuickNote => "quick-note",
            Self::Diagnostics => "diagnostics",
            Self::Servers => "servers",
            Self::Hover => "hover",
            Self::Notifications => "notifications",
            Self::Shell => "shell",
        }
    }
}

/// Runs the interactive `wend-core` UI gallery until the user quits.
pub(crate) fn run(initial: Option<&str>) -> Result<()> {
    let config::Loaded { config, .. } = config::load();
    let (theme, _) = config::theme::load_or_default(&config.theme);

    let mut current = initial.and_then(find_scene).unwrap_or(0);
    let _guard = TerminalGuard::enter().context("failed to set up the terminal")?;
    let mut terminal = Screen::new();
    let mut stdout = io::stdout().lock();
    let mut area = screen::size().context("failed to read the terminal size")?;
    let began = Instant::now();

    let (mut editor, mut last_frame, mut wake) =
        build_scene(SceneKind::ALL[current], area, &config, &theme)?;

    loop {
        let composite = compose_frame(area, last_frame.as_ref(), current);
        drop(
            terminal
                .present(composite, &mut stdout)
                .context("failed to draw gallery frame")?,
        );

        let wait = wake.map(|target| target.saturating_sub(began.elapsed()));
        let event = event::read_timeout(wait).context("failed to read terminal event")?;
        match event {
            None => {
                feed(
                    &mut editor,
                    Input::Tick(began.elapsed()),
                    &mut last_frame,
                    &mut wake,
                );
            }
            Some(Event::Resize(resized)) => {
                area = resized;
                feed(
                    &mut editor,
                    Input::Resize(editor_area(area)),
                    &mut last_frame,
                    &mut wake,
                );
            }
            Some(Event::Key(key)) => match gallery_nav(key, current, SceneKind::ALL.len()) {
                Nav::Quit => return Ok(()),
                Nav::Reset => {
                    let built = build_scene(SceneKind::ALL[current], area, &config, &theme)?;
                    editor = built.0;
                    last_frame = built.1;
                    wake = built.2;
                }
                Nav::To(next) => {
                    current = next;
                    let built = build_scene(SceneKind::ALL[current], area, &config, &theme)?;
                    editor = built.0;
                    last_frame = built.1;
                    wake = built.2;
                }
                Nav::Forward => {
                    feed(
                        &mut editor,
                        Input::Tick(began.elapsed()),
                        &mut last_frame,
                        &mut wake,
                    );
                    feed(
                        &mut editor,
                        input::to_input(Event::Key(key)),
                        &mut last_frame,
                        &mut wake,
                    );
                }
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nav {
    To(usize),
    Reset,
    Quit,
    Forward,
}

fn gallery_nav(key: Key, current: usize, count: usize) -> Nav {
    if !key.modifiers.control {
        return Nav::Forward;
    }
    match key.code {
        KeyCode::Char('q' | 'c') => Nav::Quit,
        KeyCode::Char('n') => Nav::To((current + 1) % count),
        KeyCode::Char('p') => Nav::To((current + count - 1) % count),
        KeyCode::Char('r') => Nav::Reset,
        _ => Nav::Forward,
    }
}

fn find_scene(wanted: &str) -> Option<usize> {
    let lower = wanted.to_ascii_lowercase();
    SceneKind::ALL
        .iter()
        .position(|scene| scene.name().starts_with(&lower))
        .or_else(|| {
            let number: usize = wanted.parse().ok()?;
            number
                .checked_sub(1)
                .filter(|&index| index < SceneKind::ALL.len())
        })
}

fn editor_area(area: Area) -> Area {
    Area::new(area.cols, area.rows.saturating_sub(1))
}

fn build_scene(
    scene: SceneKind,
    area: Area,
    config: &Config,
    theme: &Theme,
) -> Result<(Editor, Option<Frame>, Option<Duration>)> {
    let inner_area = editor_area(area);
    let mut editor = Editor::new(inner_area, config).context("failed to build gallery editor")?;
    let mut last_frame = None;
    let mut wake = None;

    feed(
        &mut editor,
        Input::Theme(Box::new(*theme)),
        &mut last_frame,
        &mut wake,
    );
    feed(
        &mut editor,
        Input::Start {
            places: Places::new(Path::new(SAMPLE_ROOT), None),
            is_trusted: true,
        },
        &mut last_frame,
        &mut wake,
    );
    feed(
        &mut editor,
        Input::Resize(inner_area),
        &mut last_frame,
        &mut wake,
    );
    feed(
        &mut editor,
        Input::Harness(Box::new(HarnessInput::State(Box::new(
            sample_harness_state(),
        )))),
        &mut last_frame,
        &mut wake,
    );

    populate_scene(scene, &mut editor, &mut last_frame, &mut wake);
    // Advance time once so slide-open animations reach their full height cleanly.
    feed(
        &mut editor,
        Input::Tick(Duration::from_secs(2)),
        &mut last_frame,
        &mut wake,
    );
    Ok((editor, last_frame, wake))
}

fn populate_scene(
    scene: SceneKind,
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    match scene {
        SceneKind::Harness => populate_harness(editor, last_frame, wake),
        SceneKind::Scratch => populate_scratch(editor, last_frame, wake),
        SceneKind::DiffPreview => populate_diff_preview(editor, last_frame, wake),
        SceneKind::Progress => {
            populate_harness(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenProgress, last_frame, wake);
        }
        SceneKind::Explorer => {
            populate_scratch(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenExplorer, last_frame, wake);
        }
        SceneKind::Search => {
            populate_scratch(editor, last_frame, wake);
            feed_action(
                editor,
                EditorAction::OpenSearch(SearchKind::Files),
                last_frame,
                wake,
            );
        }
        SceneKind::Inbox => {
            populate_harness(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenInbox, last_frame, wake);
        }
        SceneKind::Question => populate_question(editor, last_frame, wake),
        SceneKind::Runners => {
            populate_harness(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenRunners, last_frame, wake);
        }
        SceneKind::Permission => populate_permission(editor, last_frame, wake),
        SceneKind::Trust => {
            populate_scratch(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenTrust, last_frame, wake);
        }
        SceneKind::Flow => {
            populate_harness(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenFlow, last_frame, wake);
        }
        SceneKind::QuickNote => {
            populate_scratch(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenQuickNote, last_frame, wake);
        }
        SceneKind::Diagnostics => {
            populate_scratch(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenFileDiagnostics, last_frame, wake);
        }
        SceneKind::Servers => {
            populate_scratch(editor, last_frame, wake);
            feed_servers(editor, last_frame, wake);
            feed_action(editor, EditorAction::OpenServers, last_frame, wake);
        }
        SceneKind::Hover => {
            populate_scratch(editor, last_frame, wake);
            feed_action(editor, EditorAction::ShowHover, last_frame, wake);
        }
        SceneKind::Notifications => {
            populate_scratch(editor, last_frame, wake);
            feed(
                editor,
                Input::Message(Message::Failed(Failure::Config {
                    reason: "unknown key `foo` in [harness]".into(),
                })),
                last_frame,
                wake,
            );
            feed(
                editor,
                Input::Message(Message::Failed(Failure::Watch {
                    reason: "inotify limit reached".into(),
                })),
                last_frame,
                wake,
            );
        }
        SceneKind::Shell => {
            populate_scratch(editor, last_frame, wake);
            feed_action(
                editor,
                EditorAction::Shell("git status -sb".into()),
                last_frame,
                wake,
            );
        }
    }
}

fn populate_question(
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    populate_harness(editor, last_frame, wake);
    let mut state = sample_harness_state();
    let mut items = state.inbox.into_vec();
    items.push(InboxItem {
        id: "q-new".into(),
        from: "orchestra".into(),
        status: InboxStatus::Open,
        question: "Which CLI invocation should open the UI gallery?".into(),
        options: Box::new([
            "wend --ui [scene]".into(),
            "wend ui [scene]".into(),
            "wend --gallery [scene]".into(),
        ]),
        multi: false,
        free_text: true,
        selected: Box::default(),
        answer: None,
    });
    state.inbox = items.into_boxed_slice();
    feed(
        editor,
        Input::Harness(Box::new(HarnessInput::State(Box::new(state)))),
        last_frame,
        wake,
    );
}

fn populate_permission(
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    populate_harness(editor, last_frame, wake);
    feed(
        editor,
        Input::Harness(Box::new(HarnessInput::Event {
            run: RunId::from_index(7),
            is_orchestra: true,
            event: HarnessEvent::NeedsInput(InputRequest {
                id: "perm-1".into(),
                prompt: "Run `cargo test --workspace` in pool-0?".into(),
                kind: InputKind::Execute,
                options: Box::new([
                    InputOption {
                        id: "allow_once".into(),
                        label: "Allow once".into(),
                        kind: OptionKind::AllowOnce,
                    },
                    InputOption {
                        id: "allow_always".into(),
                        label: "Always allow for this session".into(),
                        kind: OptionKind::AllowAlways,
                    },
                    InputOption {
                        id: "reject".into(),
                        label: "Reject".into(),
                        kind: OptionKind::RejectOnce,
                    },
                ]),
            }),
        })),
        last_frame,
        wake,
    );
}

fn populate_harness(
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    feed_action(editor, EditorAction::OpenHarness, last_frame, wake);
    let run = RunId::from_index(1);
    for event in [
        HarnessEvent::Tool {
            id: "t1".into(),
            name: "read_file crates/wend-core/src/harness.rs".into(),
            input: "".into(),
        },
        HarnessEvent::ToolResult {
            id: "t1".into(),
            output: "ok".into(),
            is_error: false,
        },
        HarnessEvent::Tool {
            id: "t2".into(),
            name: "rg render_progress_sidebar".into(),
            input: "".into(),
        },
        HarnessEvent::ToolResult {
            id: "t2".into(),
            output: "ok".into(),
            is_error: false,
        },
        HarnessEvent::Text(
            "## UI Symmetry Summary\n\n\
             Both sidebars can share one `SidePanel` component:\n\n\
             - **Left (`Progress`)**: runner status, active work, and `<leader>p` hint\n\
             - **Right (`Inbox`)**: open questions and `<leader>i` hint\n\n\
             ```rust\n\
             let panel = SidePanel::new(\"Progress\", Some(\"<leader>p\"));\n\
             ```\n"
                .into(),
        ),
        HarnessEvent::Usage(Usage {
            input_tokens: 42_000,
            output_tokens: 1_850,
            cost_micros: None,
            context_size: Some(200_000),
        }),
    ] {
        feed(
            editor,
            Input::Harness(Box::new(HarnessInput::Event {
                run,
                is_orchestra: true,
                event,
            })),
            last_frame,
            wake,
        );
    }
    feed(
        editor,
        Input::Harness(Box::new(HarnessInput::Activity {
            active_runs: 1,
            active_subagents: 2,
        })),
        last_frame,
        wake,
    );
}

fn populate_scratch(
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    let sample_path =
        FilePath::new(Path::new(SAMPLE_FILE)).expect("sample path is absolute and normalized");
    feed(
        editor,
        Input::File {
            path: sample_path.clone(),
            name: Path::new("src/editor.rs").into(),
            bytes: SAMPLE_RUST.as_bytes().into(),
            line: Some(18),
        },
        last_frame,
        wake,
    );
    feed(
        editor,
        Input::Diagnostics {
            path: sample_path,
            server: "rust-analyzer".into(),
            version: None,
            unit: Unit::Utf8,
            items: Box::new([
                Diagnostic {
                    start: Position {
                        line: 17,
                        column: 11,
                    },
                    end: Position {
                        line: 17,
                        column: 15,
                    },
                    severity: Severity::Warning,
                    message: "method `tick` can be `const` when elapsed is unused".into(),
                    source: Some("clippy".into()),
                    code: Some("clippy::missing_const_for_fn".into()),
                },
                Diagnostic {
                    start: Position {
                        line: 24,
                        column: 12,
                    },
                    end: Position {
                        line: 24,
                        column: 21,
                    },
                    severity: Severity::Error,
                    message: "expected `Result<bool, Error>`, found `bool`".into(),
                    source: Some("rustc".into()),
                    code: Some("E0308".into()),
                },
            ]),
        },
        last_frame,
        wake,
    );
    feed(
        editor,
        Input::Harness(Box::new(HarnessInput::Activity {
            active_runs: 1,
            active_subagents: 1,
        })),
        last_frame,
        wake,
    );
}

fn populate_diff_preview(
    editor: &mut Editor,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    populate_scratch(editor, last_frame, wake);
    feed_action(editor, EditorAction::OpenActions, last_frame, wake);
}

fn feed_servers(editor: &mut Editor, last_frame: &mut Option<Frame>, wake: &mut Option<Duration>) {
    for (name, state) in [
        ("rust-analyzer", ServerState::Ready),
        (
            "taplo",
            ServerState::Busy {
                task: "indexing schemas".into(),
                percent: Some(68),
            },
        ),
        (
            "pyright",
            ServerState::Failed {
                reason: "binary not found in PATH".into(),
            },
        ),
    ] {
        feed(
            editor,
            Input::Server {
                key: ServerKey {
                    name: name.into(),
                    root: Path::new(SAMPLE_ROOT).into(),
                },
                state,
            },
            last_frame,
            wake,
        );
    }
}

fn feed_action(
    editor: &mut Editor,
    action: EditorAction,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    feed(
        editor,
        Input::Action(Action::Editor(action)),
        last_frame,
        wake,
    );
}

fn feed(
    editor: &mut Editor,
    input: Input,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    let mut queue = VecDeque::from([input]);
    let mut steps = 0usize;
    while let Some(next) = queue.pop_front() {
        steps += 1;
        debug_assert!(
            steps <= 200,
            "gallery feed loop exceeded 200 steps on {next:?}"
        );
        if steps > 200 {
            break;
        }
        editor.apply(next);
        let outputs: Vec<Output> = editor.drain_outputs().collect();
        for output in outputs {
            handle_gallery_output(output, &mut queue, last_frame, wake);
        }
    }
}

fn handle_gallery_output(
    output: Output,
    queue: &mut VecDeque<Input>,
    last_frame: &mut Option<Frame>,
    wake: &mut Option<Duration>,
) {
    match output {
        Output::Frame(frame) => {
            if let Some(previous) = last_frame.replace(frame) {
                queue.push_back(Input::Drawn(previous));
            }
        }
        Output::Wake(target) => *wake = Some(target),
        Output::ListDir { path } => {
            queue.push_back(Input::DirEntries {
                entries: sample_dir_entries(&path),
                path,
            });
        }
        Output::Preview { id, path } => {
            if let Some(file_path) = FilePath::new(path.as_ref()) {
                queue.push_back(Input::Preview {
                    id,
                    file: PreviewFile::Text {
                        path: file_path,
                        text: SAMPLE_RUST.into(),
                    },
                });
            }
        }
        Output::Search { id, kind, .. } => {
            let text = match kind {
                SearchKind::Files => {
                    "crates/wend-core/src/editor.rs\ncrates/wend-core/src/harness.rs\ncrates/wend-core/src/overlay/widgets.rs\nCargo.toml"
                }
                SearchKind::Text => {
                    "crates/wend-core/src/harness.rs:287:fn render_progress_sidebar(\ncrates/wend-core/src/harness.rs:393:fn render_inbox_sidebar("
                }
            };
            queue.push_back(Input::SearchResults {
                id,
                text: text.into(),
            });
        }
        Output::CodeActions { id, .. } => {
            queue.push_back(Input::CodeActions {
                id,
                answer: sample_code_actions(),
            });
        }
        Output::Hover { id, .. } => {
            queue.push_back(Input::Hover {
                id,
                answer: HoverAnswer::Docs {
                    text: "```rust\npub fn tick(&mut self, elapsed: Duration)\n```\n\nAdvances animations and wakes scheduled overlays.".into(),
                    is_markdown: true,
                },
            });
        }
        Output::Shell { id, .. } => {
            queue.push_back(Input::Shell {
                id,
                event: ShellEvent::Output(
                    "## main...origin/main\n M crates/wend-core/src/harness.rs\n M crates/wend-cli/src/ui.rs\n"
                        .into(),
                ),
            });
            queue.push_back(Input::Shell {
                id,
                event: ShellEvent::Exit(Some(0)),
            });
        }
        Output::Harness(HarnessOutput::LoadTaskPreview(task_id)) => {
            queue.push_back(Input::Harness(Box::new(HarnessInput::TaskPreview {
                task_id,
                markdown: SAMPLE_SPEC.into(),
            })));
        }
        Output::Harness(HarnessOutput::FetchModels { runner }) => {
            queue.push_back(Input::Harness(Box::new(HarnessInput::Models {
                runner,
                groups: sample_model_groups(),
            })));
        }
        _ => {}
    }
}

fn sample_dir_entries(path: &Path) -> Box<[DirEntry]> {
    if path == Path::new(SAMPLE_ROOT) {
        Box::new([
            DirEntry {
                name: "crates".into(),
                is_dir: true,
            },
            DirEntry {
                name: "src".into(),
                is_dir: true,
            },
            DirEntry {
                name: "Cargo.toml".into(),
                is_dir: false,
            },
            DirEntry {
                name: "README.md".into(),
                is_dir: false,
            },
        ])
    } else {
        Box::new([
            DirEntry {
                name: "editor.rs".into(),
                is_dir: false,
            },
            DirEntry {
                name: "harness.rs".into(),
                is_dir: false,
            },
            DirEntry {
                name: "overlay.rs".into(),
                is_dir: false,
            },
        ])
    }
}

fn sample_code_actions() -> ActionsAnswer {
    let tick_start = SAMPLE_RUST.find("    pub fn tick").unwrap_or(0);
    let tick_end = SAMPLE_RUST
        .find("    pub fn render_if_dirty")
        .unwrap_or(SAMPLE_RUST.len());
    let render_start = SAMPLE_RUST
        .find("        let was_dirty")
        .unwrap_or(SAMPLE_RUST.len());
    let render_end = SAMPLE_RUST.len().saturating_sub(3);

    ActionsAnswer::Actions(Box::new([
        CodeAction {
            title: "Use mem::replace in render_if_dirty and guard tick".into(),
            kind: Some("quickfix".into()),
            is_preferred: true,
            change: Change::Edits(Box::new([
                TextEdit {
                    range: tick_start..tick_end,
                    text: "    pub fn tick(&mut self, elapsed: Duration) {\n        if !elapsed.is_zero() {\n            self.frame_count = self.frame_count.saturating_add(1);\n            self.dirty = true;\n        }\n    }\n\n"
                        .into(),
                },
                TextEdit {
                    range: render_start..render_end,
                    text: "        std::mem::take(&mut self.dirty)\n    }\n".into(),
                },
            ])),
        },
        CodeAction {
            title: "Derive Default for Editor".into(),
            kind: Some("refactor".into()),
            is_preferred: false,
            change: Change::Edits(Box::new([TextEdit {
                range: 0..0,
                text: "#[derive(Default)]\n".into(),
            }])),
        },
    ]))
}

fn sample_model_groups() -> Box<[ModelGroup]> {
    Box::new([
        ModelGroup {
            base: "Gemini Neon".into(),
            variants: Box::new([
                ReasoningVariant {
                    level: "Low".into(),
                    value: "Gemini Neon (Low)".into(),
                },
                ReasoningVariant {
                    level: "Medium".into(),
                    value: "Gemini Neon (Medium)".into(),
                },
                ReasoningVariant {
                    level: "High".into(),
                    value: "Gemini Neon (High)".into(),
                },
                ReasoningVariant {
                    level: "XHigh".into(),
                    value: "Gemini Neon (XHigh)".into(),
                },
            ]),
        },
        ModelGroup {
            base: "Gemini Carbon".into(),
            variants: Box::new([
                ReasoningVariant {
                    level: "Low".into(),
                    value: "Gemini Carbon (Low)".into(),
                },
                ReasoningVariant {
                    level: "Medium".into(),
                    value: "Gemini Carbon (Medium)".into(),
                },
                ReasoningVariant {
                    level: "High".into(),
                    value: "Gemini Carbon (High)".into(),
                },
            ]),
        },
        ModelGroup {
            base: "Claude Sonnet 4.6".into(),
            variants: Box::new([
                ReasoningVariant {
                    level: "Default".into(),
                    value: "claude-sonnet-4-6".into(),
                },
                ReasoningVariant {
                    level: "Thinking".into(),
                    value: "claude-sonnet-4-6-thinking".into(),
                },
            ]),
        },
    ])
}

fn sample_harness_state() -> HarnessState {
    let mut usage = BTreeMap::new();
    usage.insert(
        Box::from("agy"),
        RunnerUsage {
            input_tokens: 42_000,
            output_tokens: 1_850,
            runs: 3,
        },
    );
    HarnessState {
        project: ProjectRecord {
            id: "wend".into(),
            repo_root: Path::new(SAMPLE_ROOT).into(),
            origin_url: Some("git@github.com:vincbro/wend.git".into()),
            runner: Some("agy".into()),
            model_overrides: ModelOverrides {
                orchestra: Some("gemini-3.1-pro-high".into()),
                task: Some("gemini-3.1-pro-medium".into()),
                worker: None,
            },
            runner_usage: usage,
            allowed_runners: Box::new(["agy".into(), "opencode".into()]),
            worktrees: vec![WorktreeRecord {
                slot: 0,
                path: Path::new("/tmp/wend/pool-0").into(),
                bound_task: Some("ui-symmetry".into()),
            }],
        },
        branch: Some("main".into()),
        runner: "agy".into(),
        tasks: Box::new([
            TaskRecord {
                id: "ui-gallery".into(),
                title: "Build wend --ui gallery and drop wend-dummy".into(),
                status: TaskStatus::Done,
                depends_on: Box::default(),
                owned_modules: Box::new(["wend-cli/src/ui.rs".into()]),
                hand_written: false,
                branch: Some("task/ui-gallery".into()),
                runner: Some("agy".into()),
                model: None,
                bound_worktree: None,
            },
            TaskRecord {
                id: "ui-symmetry".into(),
                title: "Sync sidebars and reusable overlay widgets".into(),
                status: TaskStatus::Running,
                depends_on: Box::new(["ui-gallery".into()]),
                owned_modules: Box::new(["wend-core/src/overlay".into()]),
                hand_written: false,
                branch: Some("task/ui-symmetry".into()),
                runner: Some("agy".into()),
                model: None,
                bound_worktree: Some(0),
            },
            TaskRecord {
                id: "acp-models".into(),
                title: "Pull ACP models and group by reasoning level".into(),
                status: TaskStatus::Ready,
                depends_on: Box::new(["ui-symmetry".into()]),
                owned_modules: Box::new(["wend-harness/src/acp".into()]),
                hand_written: false,
                branch: None,
                runner: None,
                model: None,
                bound_worktree: None,
            },
        ]),
        inbox: Box::new([
            InboxItem {
                id: "q-1".into(),
                from: "orchestra".into(),
                status: InboxStatus::Open,
                question: "Keep `TestOverlay` or drop it with `wend-dummy`?".into(),
                options: Box::new(["Drop TestOverlay".into(), "Keep TestOverlay".into()]),
                multi: false,
                free_text: true,
                selected: Box::default(),
                answer: None,
            },
            InboxItem {
                id: "q-0".into(),
                from: "ui-gallery".into(),
                status: InboxStatus::Answered,
                question: "Use `wend --ui [scene]` as the CLI flag?".into(),
                options: Box::default(),
                multi: false,
                free_text: true,
                selected: Box::default(),
                answer: Some("Yes, --ui".into()),
            },
        ]),
    }
}

fn compose_frame(area: Area, editor_frame: Option<&Frame>, current: usize) -> Frame {
    let mut out = Frame::new(area, None);
    let inner_rows = area.rows.saturating_sub(1);
    if let Some(frame) = editor_frame {
        copy_editor_frame(frame, &mut out, area, inner_rows);
    }

    if area.rows == 0 || area.cols == 0 {
        return out;
    }
    let bar_row = area.rows - 1;
    let bar_style = Style {
        foreground: Some(Color::rgb(230, 234, 240)),
        background: Some(Color::rgb(36, 42, 54)),
        modifiers: Modifiers::default(),
        ..Style::default()
    };
    for col in 0..area.cols {
        out.write(
            CellPosition::new(col, bar_row),
            Cell {
                grapheme: Grapheme::from_char(' '),
                style: bar_style,
                layer: Layer::TOP,
                covered: false,
            },
        );
    }
    let label = format!(
        " UI {}/{}  {}  ·  Ctrl-n next · Ctrl-p prev · Ctrl-r reset · Ctrl-q quit",
        current + 1,
        SceneKind::ALL.len(),
        SceneKind::ALL[current].name(),
    );
    let mut col = 0u16;
    for ch in label.chars() {
        if col >= area.cols {
            break;
        }
        out.write(
            CellPosition::new(col, bar_row),
            Cell {
                grapheme: Grapheme::from_char(ch),
                style: bar_style,
                layer: Layer::TOP,
                covered: false,
            },
        );
        col = col.saturating_add(1);
    }
    out
}

fn copy_editor_frame(frame: &Frame, out: &mut Frame, area: Area, inner_rows: u16) {
    let copy_rows = frame.area().rows.min(inner_rows);
    let copy_cols = frame.area().cols.min(area.cols);
    for row in 0..copy_rows {
        let src = frame.row(row);
        for (col_u16, cell) in (0u16..copy_cols).zip(src.iter()) {
            out.write(CellPosition::new(col_u16, row), *cell);
        }
    }
    if let Some(cursor) = frame.cursor()
        && cursor.row < copy_rows
        && cursor.col < copy_cols
    {
        out.put_cursor(cursor, Layer::TOP);
        if frame.shown_cursor().is_some() {
            out.set_cursor_shown(true);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_ui_scene_builds_and_renders_across_terminal_sizes() {
        let config = Config::default();
        let theme = Theme::default();
        for (index, &scene) in SceneKind::ALL.iter().enumerate() {
            for (cols, rows) in [(0, 0), (20, 6), (80, 24), (160, 48)] {
                let area = Area::new(cols, rows);
                let (_, frame, _) = build_scene(scene, area, &config, &theme).unwrap();
                let rendered = compose_frame(area, frame.as_ref(), index);
                assert_eq!(
                    rendered.area(),
                    area,
                    "scene {} at {cols}x{rows}",
                    scene.name()
                );
            }
        }
    }

    #[test]
    fn scene_lookup_matches_prefix_and_one_based_index() {
        assert_eq!(find_scene("har"), Some(0));
        assert_eq!(find_scene("diff"), Some(2));
        assert_eq!(find_scene("1"), Some(0));
        assert_eq!(find_scene("999"), None);
    }
}
