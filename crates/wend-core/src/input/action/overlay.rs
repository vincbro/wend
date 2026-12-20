/// The overlays that take keys, so a place that reads actions as text can say whose
/// group it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayKind {
    Test,
    Command,
    Search,
    Find,
    /// The window of what is wrong with a line or a file.
    Diagnostics,
    /// The list of the language servers and their logs.
    Servers,
    /// The window that shows what a command prints.
    Shell,
    /// The list that asks whether a folder is trusted.
    Trust,
    /// The window of what a language server offers to do.
    Actions,
}

/// What the search looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchKind {
    /// The files of the project, a result being a path.
    Files,
    /// The text in the files of the project, a result being `path:line:text`.
    Text,
}

impl SearchKind {
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Files => "files",
            Self::Text => "text",
        }
    }

    /// The kind `name` means, the inverse of `name`.
    #[must_use]
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "files" => Some(Self::Files),
            "text" => Some(Self::Text),
            _ => None,
        }
    }
}

/// What an overlay does, as a group for each overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverlayAction {
    Test(TestOverlayAction),
    Command(CommandAction),
    Search(SearchAction),
    Find(FindAction),
    Diagnostics(DiagnosticsAction),
    Servers(ServersAction),
    Trust(TrustAction),
    Actions(ActionsAction),
}

/// What the test overlay does. It has no actions yet, so there is no value of this type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TestOverlayAction {}

/// What the command line does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandAction {
    /// Closes the command line and runs the action its text names.
    Run,
}

/// What the search overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchAction {
    /// Closes the search and opens the file on the line the results' cursor is on, or the line
    /// the preview's is on while that has the keys.
    Pick,
    /// Gives the keys to the preview, or back from it.
    SwitchFocus,
}

/// What the window of diagnostics does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticsAction {
    /// Closes the window and selects the diagnostic the cursor is on.
    Pick,
}

/// What the window of code actions does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionsAction {
    /// Closes the window and does the action the cursor is on.
    Pick,
}

/// What the window of the language servers does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServersAction {
    /// Shows the log of the server the list's cursor is on.
    Log,
}

/// What the list that asks about trust does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustAction {
    /// Answers with the line the cursor is on and closes the list.
    Pick,
}

/// What the prompt that searches a text does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAction {
    /// Closes the prompt and keeps the match it selected, and the query for `n` and `p`.
    Confirm,
    /// Closes the prompt and puts the selection back to where it was.
    Close,
}

impl OverlayAction {
    /// The name a config gives this action.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Test(action) => match action {},
            Self::Command(CommandAction::Run) => "run_command",
            Self::Search(SearchAction::Pick) => "pick_result",
            Self::Search(SearchAction::SwitchFocus) => "switch_focus",
            Self::Find(FindAction::Confirm) => "confirm_find",
            Self::Find(FindAction::Close) => "close_find",
            Self::Diagnostics(DiagnosticsAction::Pick) => "pick_diagnostic",
            Self::Servers(ServersAction::Log) => "open_log",
            Self::Trust(TrustAction::Pick) => "pick_trust",
            Self::Actions(ActionsAction::Pick) => "pick_action",
        }
    }

    #[must_use]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Test(action) => match action {},
            Self::Command(CommandAction::Run) => "run the command typed",
            Self::Search(SearchAction::Pick) => "open the file on the line picked",
            Self::Search(SearchAction::SwitchFocus) => "move in or out of the preview",
            Self::Find(FindAction::Confirm) => "keep the match selected",
            Self::Find(FindAction::Close) => "close the search",
            Self::Diagnostics(DiagnosticsAction::Pick) => "go to the diagnostic picked",
            Self::Servers(ServersAction::Log) => "show the log of the server picked",
            Self::Trust(TrustAction::Pick) => "answer with the line picked",
            Self::Actions(ActionsAction::Pick) => "do the action picked",
        }
    }

    /// The action of the overlay `kind` that `name` means, the inverse of `name`.
    #[must_use]
    pub fn from_name(kind: OverlayKind, name: &str) -> Option<Self> {
        match (kind, name) {
            (OverlayKind::Command, "run_command") => Some(Self::Command(CommandAction::Run)),
            (OverlayKind::Search, "pick_result") => Some(Self::Search(SearchAction::Pick)),
            (OverlayKind::Search, "switch_focus") => Some(Self::Search(SearchAction::SwitchFocus)),
            (OverlayKind::Find, "confirm_find") => Some(Self::Find(FindAction::Confirm)),
            (OverlayKind::Find, "close_find") => Some(Self::Find(FindAction::Close)),
            (OverlayKind::Diagnostics, "pick_diagnostic") => {
                Some(Self::Diagnostics(DiagnosticsAction::Pick))
            }
            (OverlayKind::Servers, "open_log") => Some(Self::Servers(ServersAction::Log)),
            (OverlayKind::Trust, "pick_trust") => Some(Self::Trust(TrustAction::Pick)),
            (OverlayKind::Actions, "pick_action") => Some(Self::Actions(ActionsAction::Pick)),
            (
                OverlayKind::Test
                | OverlayKind::Command
                | OverlayKind::Search
                | OverlayKind::Find
                | OverlayKind::Diagnostics
                | OverlayKind::Servers
                | OverlayKind::Shell
                | OverlayKind::Trust
                | OverlayKind::Actions,
                _,
            ) => None,
        }
    }
}
