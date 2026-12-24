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
    /// The window that lists configured agent runner profiles, usage, and model overrides.
    Runners,
    /// The window that asks the user to answer an agent permission request.
    Permission,
    /// The window that lists project tasks for approval and dispatch.
    Tasks,
    /// The window that lists user inbox questions and lets the user reply.
    Inbox,
    /// The window that picks the orchestra flow or starts a fresh session.
    Flow,
    /// The floating input box that sends a note with selected context to the orchestra.
    QuickNote,
    /// The collapsible file & task tree explorer with live preview.
    Explorer,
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
    Runners(RunnersAction),
    Permission(PermissionAction),
    Tasks(TasksAction),
    Inbox(InboxAction),
    Flow(FlowAction),
    QuickNote(QuickNoteAction),
    Explorer(ExplorerAction),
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

/// What the runner picker overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunnersAction {
    /// Picks the runner profile on the cursor line, or saves the model override being edited.
    Pick,
    /// Starts editing the project's orchestra model override.
    EditOrchestraModel,
    /// Starts editing the project's task model override.
    EditTaskModel,
    /// Starts editing the project's worker (subagent) model override.
    EditWorkerModel,
}

/// What the agent permission overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionAction {
    /// Answers the permission request with the option on the cursor line.
    Pick,
}

/// What the tasks overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TasksAction {
    /// Approves a ready task or dispatches an approved unblocked task.
    Pick,
}

/// What the inbox overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InboxAction {
    /// Starts replying to the open inbox item on the cursor line, or submits the reply.
    Pick,
}

/// What the orchestra flow overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FlowAction {
    /// Activates the flow or session action on the cursor line.
    Pick,
}

/// What the quick-note overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuickNoteAction {
    /// Sends the note and captured context to the orchestra and closes the overlay.
    Send,
}

/// What the file/task explorer overlay does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExplorerAction {
    /// Expands/collapses a folder or opens the selected file in `Scratch`.
    Pick,
}

/// What the prompt that searches a text does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FindAction {
    /// Closes the prompt and keeps the match it selected, and the query for `n` and `N`.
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
            Self::Runners(RunnersAction::Pick) => "pick_runner",
            Self::Runners(RunnersAction::EditOrchestraModel) => "edit_orchestra_model",
            Self::Runners(RunnersAction::EditTaskModel) => "edit_task_model",
            Self::Runners(RunnersAction::EditWorkerModel) => "edit_worker_model",
            Self::Permission(PermissionAction::Pick) => "pick_permission",
            Self::Tasks(TasksAction::Pick) => "pick_task",
            Self::Inbox(InboxAction::Pick) => "pick_inbox",
            Self::Flow(FlowAction::Pick) => "pick_flow",
            Self::QuickNote(QuickNoteAction::Send) => "send_note",
            Self::Explorer(ExplorerAction::Pick) => "pick_entry",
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
            Self::Runners(RunnersAction::Pick) => "pick the runner or save the model override",
            Self::Runners(RunnersAction::EditOrchestraModel) => "override the orchestra model",
            Self::Runners(RunnersAction::EditTaskModel) => "override the task model",
            Self::Runners(RunnersAction::EditWorkerModel) => "override the worker model",
            Self::Permission(PermissionAction::Pick) => "answer with the permission option picked",
            Self::Tasks(TasksAction::Pick) => "approve or dispatch the task picked",
            Self::Inbox(InboxAction::Pick) => "reply to the inbox question picked",
            Self::Flow(FlowAction::Pick) => "switch to the flow or session action picked",
            Self::QuickNote(QuickNoteAction::Send) => "send the note to the orchestra",
            Self::Explorer(ExplorerAction::Pick) => "open file or expand folder",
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
            (OverlayKind::Runners, "pick_runner") => Some(Self::Runners(RunnersAction::Pick)),
            (OverlayKind::Runners, "edit_orchestra_model") => {
                Some(Self::Runners(RunnersAction::EditOrchestraModel))
            }
            (OverlayKind::Runners, "edit_task_model") => {
                Some(Self::Runners(RunnersAction::EditTaskModel))
            }
            (OverlayKind::Runners, "edit_worker_model") => {
                Some(Self::Runners(RunnersAction::EditWorkerModel))
            }
            (OverlayKind::Permission, "pick_permission") => {
                Some(Self::Permission(PermissionAction::Pick))
            }
            (OverlayKind::Tasks, "pick_task") => Some(Self::Tasks(TasksAction::Pick)),
            (OverlayKind::Inbox, "pick_inbox") => Some(Self::Inbox(InboxAction::Pick)),
            (OverlayKind::Flow, "pick_flow") => Some(Self::Flow(FlowAction::Pick)),
            (OverlayKind::QuickNote, "send_note") => Some(Self::QuickNote(QuickNoteAction::Send)),
            (OverlayKind::Explorer, "pick_entry") => Some(Self::Explorer(ExplorerAction::Pick)),
            (
                OverlayKind::Test
                | OverlayKind::Command
                | OverlayKind::Search
                | OverlayKind::Find
                | OverlayKind::Diagnostics
                | OverlayKind::Servers
                | OverlayKind::Shell
                | OverlayKind::Trust
                | OverlayKind::Actions
                | OverlayKind::Runners
                | OverlayKind::Permission
                | OverlayKind::Tasks
                | OverlayKind::Inbox
                | OverlayKind::Flow
                | OverlayKind::QuickNote
                | OverlayKind::Explorer,
                _,
            ) => None,
        }
    }
}
