use std::path::Path;

use super::SearchKind;
use crate::input;

/// What any target can do, wherever the keys came from. It needs nothing of a document or of
/// text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EditorAction {
    /// Asks the frontend for the file at the path, which the editor then shows.
    Open(Box<Path>),
    /// Asks the frontend for the file at the path, which the editor then shows with the cursor
    /// on the line, counted from 1.
    OpenAt {
        path: Box<Path>,
        line: usize,
    },
    /// Opens the overlay that tries out arranging two windows.
    OpenTestOverlay,
    /// Opens the command line, which runs the action its text names.
    OpenCommandLine,
    /// Opens the search, which lists what the frontend finds and opens the one picked.
    OpenSearch(SearchKind),
    /// Switches the main surface to the agent harness overview.
    OpenHarness,
    /// Opens the runner profile picker for the current project.
    OpenRunners,
    /// Opens the project file explorer (`<leader>e`).
    OpenExplorer,
    /// Opens the live task dependency & agent progress overview (`<leader>p`).
    OpenProgress,
    /// Opens the user inbox overlay (read/answer escalated questions).
    OpenInbox,
    /// Opens the orchestra flow and session overlay.
    OpenFlow,
    /// Opens a floating input box with the current selection as context to send to the Orchestra.
    OpenQuickNote,
    /// Cancels an active harness run.
    CancelRun,
    /// Gives the keys to the box of what is wrong at the cursor or on its line.
    OpenLineDiagnostics,
    /// Opens a window with what is wrong with the whole file, which jumps to the one picked.
    OpenFileDiagnostics,
    /// Asks the language server what it says of the text at the cursor, and shows the answer
    /// in a box next to it, which doesn't take the keys.
    ShowHover,
    /// Gives the keys to that box, asking for it first when it isn't up.
    OpenHover,
    /// Asks the language server what it can do about the selection, and lists what it offers
    /// with a preview of what each would change.
    OpenActions,
    /// Asks the language server what to complete at the cursor, and opens the menu with what it
    /// offers.
    Complete,
    /// Moves to the next entry of the menu of completions, which is open.
    CompleteNext,
    /// What `Tab` does: the next entry of the completions when they are open, and a tab when
    /// they are not.
    CompleteNextOrTab,
    CompletePrevious,
    /// Puts the entry of the menu the cursor is on in the text.
    CompleteAccept,
    /// What `Enter` does: puts the entry of the completions in the text when they are open, and
    /// breaks the line when they are not.
    CompleteAcceptOrNewline,
    /// Closes the menu of completions.
    CompleteClose,
    /// Opens the list of the language servers.
    OpenServers,
    /// Opens the list that asks whether the folder the editor works in is trusted.
    OpenTrust,
    /// Runs the text as a command with the shell, and opens a window that shows what it prints.
    Shell(Box<str>),
    Quit,
    ForceQuit,
}

impl EditorAction {
    /// The action with arguments that `name` means, none when `name` takes none.
    pub(super) fn with_arguments(name: &str, arguments: &str) -> Option<input::Result<Self>> {
        match name {
            "open" | "o" | "shell" | "sh" if arguments.is_empty() => {
                Some(Err(input::Error::MissingArguments(name.into())))
            }
            "open" | "o" => Some(Ok(Self::Open(Path::new(arguments).into()))),
            "open_at" => Some(Self::open_at(arguments)),
            "shell" | "sh" => Some(Ok(Self::Shell(arguments.into()))),
            "open_search" if !arguments.is_empty() => Some(
                SearchKind::from_name(arguments)
                    .map(Self::OpenSearch)
                    .ok_or(input::Error::InvalidArguments {
                        name: "open_search",
                        expected: "`files` or `text`",
                    }),
            ),
            _ => None,
        }
    }

    /// Reads the arguments of `open_at`: a path, a colon and a line, counted from 1.
    fn open_at(arguments: &str) -> input::Result<Self> {
        let invalid = || input::Error::InvalidArguments {
            name: "open_at",
            expected: "a path and a line, as `path:line`",
        };
        let (path, line) = arguments.rsplit_once(':').ok_or_else(invalid)?;
        if path.is_empty() {
            return Err(invalid());
        }
        let line = line.parse().map_err(|_| invalid())?;
        Ok(Self::OpenAt {
            path: Path::new(path).into(),
            line,
        })
    }

    #[must_use]
    pub const fn name(&self) -> &'static str {
        match self {
            Self::Open(_) => "open",
            Self::OpenAt { .. } => "open_at",
            Self::OpenTestOverlay => "open_test_overlay",
            Self::OpenCommandLine => "open_command_line",
            Self::OpenSearch(_) => "open_search",
            Self::OpenHarness => "open_harness",
            Self::OpenRunners => "runners",
            Self::OpenExplorer => "explorer",
            Self::OpenProgress => "progress",
            Self::OpenInbox => "inbox",
            Self::OpenFlow => "flow",
            Self::OpenQuickNote => "quick_note",
            Self::CancelRun => "cancel_run",
            Self::OpenLineDiagnostics => "line_diagnostics",
            Self::OpenFileDiagnostics => "file_diagnostics",
            Self::ShowHover => "hover",
            Self::OpenHover => "open_hover",
            Self::OpenActions => "code_actions",
            Self::Complete => "complete",
            Self::CompleteNext => "complete_next",
            Self::CompleteNextOrTab => "tab",
            Self::CompletePrevious => "complete_previous",
            Self::CompleteAccept => "complete_accept",
            Self::CompleteAcceptOrNewline => "enter",
            Self::CompleteClose => "complete_close",
            Self::OpenServers => "lsp",
            Self::OpenTrust => "trust",
            Self::Shell(_) => "shell",
            Self::Quit => "quit",
            Self::ForceQuit => "quit!",
        }
    }

    #[must_use]
    pub const fn description(&self) -> &'static str {
        match self {
            Self::Open(_) => "open a file",
            Self::OpenAt { .. } => "open a file at a line",
            Self::OpenTestOverlay => "two windows side by side",
            Self::OpenCommandLine => "type a command",
            Self::OpenSearch(SearchKind::Files) => "search for a file",
            Self::OpenSearch(SearchKind::Text) => "search for text in the files",
            Self::OpenHarness => "open the agent harness",
            Self::OpenRunners => "pick the agent runner profile for this project",
            Self::OpenExplorer => "browse project files",
            Self::OpenProgress => "view task dependency tree and live agent progress",
            Self::OpenInbox => "read and answer questions in your inbox",
            Self::OpenFlow => "pick the orchestra flow or start a fresh session",
            Self::OpenQuickNote => "send a note with the selected context to the orchestra",
            Self::CancelRun => "cancel the active agent turn",
            Self::OpenLineDiagnostics => "read the diagnostics at the cursor",
            Self::OpenFileDiagnostics => "list the diagnostics of the file",
            Self::ShowHover => "show the docs of what is at the cursor",
            Self::OpenHover => "go into the docs of what is at the cursor",
            Self::OpenActions => "list what the language server can do here",
            Self::Complete => "ask the language server what to complete",
            Self::CompleteNext => "the next entry of the completions",
            Self::CompleteNextOrTab => "the next entry of the completions, or a tab",
            Self::CompletePrevious => "the previous entry of the completions",
            Self::CompleteAccept => "put the entry of the completions in the text",
            Self::CompleteAcceptOrNewline => {
                "put the entry of the completions in the text, or break the line"
            }
            Self::CompleteClose => "close the completions",
            Self::OpenServers => "list the language servers",
            Self::OpenTrust => "choose whether this folder is trusted",
            Self::Shell(_) => "run a command and show its output",
            Self::Quit => "quit",
            Self::ForceQuit => "quit without saving",
        }
    }

    /// The action `name` means when it takes no arguments, the inverse of `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "open_test_overlay" => Self::OpenTestOverlay,
            "open_command_line" => Self::OpenCommandLine,
            "open_search" => Self::OpenSearch(SearchKind::Files),
            "open_harness" => Self::OpenHarness,
            "runners" => Self::OpenRunners,
            "explorer" => Self::OpenExplorer,
            "progress" => Self::OpenProgress,
            "inbox" => Self::OpenInbox,
            "flow" => Self::OpenFlow,
            "quick_note" => Self::OpenQuickNote,
            "cancel_run" => Self::CancelRun,
            "line_diagnostics" => Self::OpenLineDiagnostics,
            "file_diagnostics" => Self::OpenFileDiagnostics,
            "hover" => Self::ShowHover,
            "open_hover" => Self::OpenHover,
            "code_actions" => Self::OpenActions,
            "complete" => Self::Complete,
            "complete_next" => Self::CompleteNext,
            "tab" => Self::CompleteNextOrTab,
            "complete_previous" => Self::CompletePrevious,
            "complete_accept" => Self::CompleteAccept,
            "enter" => Self::CompleteAcceptOrNewline,
            "complete_close" => Self::CompleteClose,
            "lsp" => Self::OpenServers,
            "trust" => Self::OpenTrust,
            "quit" | "q" => Self::Quit,
            "quit!" | "q!" => Self::ForceQuit,
            _ => return None,
        })
    }
}
