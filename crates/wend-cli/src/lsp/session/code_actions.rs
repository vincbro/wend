//! What a code action request says and how its answer is read.

use std::{collections::BTreeMap, ops::Range};

use lsp_types::{
    CodeActionContext, CodeActionOrCommand, CodeActionParams, CodeActionTriggerKind,
    Diagnostic as Problem, DiagnosticSeverity, DocumentChangeOperation, DocumentChanges,
    NumberOrString, OneOf, PartialResultParams, TextDocumentIdentifier, TextEdit as ServerEdit,
    Uri, WorkDoneProgressParams, WorkspaceEdit,
};
use serde_json::Value;
use wend_core::{
    Rope, actions,
    actions::{ActionsAnswer, Change, CodeAction},
    diagnostics::{Severity, Unit},
};
use wend_text::text::TextEdit;

use super::position;
use crate::lsp::location;

/// What the request for the actions at `range` of `rope` says, none when `range` isn't in it.
pub(super) fn params(
    uri: &Uri,
    rope: &Rope,
    unit: Unit,
    range: &Range<usize>,
    problems: &[actions::Problem],
) -> Option<CodeActionParams> {
    let start = position::position(rope, unit, range.start)?;
    let end = position::position(rope, unit, range.end)?;
    let diagnostics = problems
        .iter()
        .filter_map(|problem| {
            Some(Problem {
                range: lsp_types::Range::new(
                    position::position(rope, unit, problem.range.start)?,
                    position::position(rope, unit, problem.range.end)?,
                ),
                severity: Some(severity(problem.severity)),
                code: problem
                    .code
                    .as_deref()
                    .map(|code| NumberOrString::String(code.to_owned())),
                source: problem.source.as_deref().map(str::to_owned),
                message: problem.message.to_string(),
                ..Problem::default()
            })
        })
        .collect();
    Some(CodeActionParams {
        text_document: TextDocumentIdentifier { uri: uri.clone() },
        range: lsp_types::Range::new(start, end),
        context: CodeActionContext {
            diagnostics,
            only: None,
            trigger_kind: Some(CodeActionTriggerKind::INVOKED),
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
    })
}

fn severity(severity: Severity) -> DiagnosticSeverity {
    match severity {
        Severity::Error => DiagnosticSeverity::ERROR,
        Severity::Warning => DiagnosticSeverity::WARNING,
        Severity::Information => DiagnosticSeverity::INFORMATION,
        Severity::Hint => DiagnosticSeverity::HINT,
    }
}

/// Reads the response to a code action request about the document at `uri`, which held `rope`.
pub(super) fn answer(message: &Value, uri: &Uri, rope: &Rope, unit: Unit) -> ActionsAnswer {
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let said = error["message"].as_str().unwrap_or("no reason given");
        return ActionsAnswer::Unavailable(format!("the language server answered: {said}").into());
    }
    let offered =
        match serde_json::from_value::<Option<Vec<CodeActionOrCommand>>>(message["result"].clone())
        {
            Ok(offered) => offered.unwrap_or_default(),
            Err(_) => {
                return ActionsAnswer::Unavailable(
                    "the language server's code actions can't be read".into(),
                );
            }
        };
    let actions: Box<[CodeAction]> = offered
        .into_iter()
        .map(|offer| action(offer, uri, rope, unit))
        .collect();
    if actions.is_empty() {
        ActionsAnswer::Nothing
    } else {
        ActionsAnswer::Actions(actions)
    }
}

fn action(offer: CodeActionOrCommand, uri: &Uri, rope: &Rope, unit: Unit) -> CodeAction {
    let beyond = |title: String, why: &str, kind: Option<String>, is_preferred: bool| CodeAction {
        title: title.into(),
        kind: kind.map(Into::into),
        is_preferred,
        change: Change::Beyond(why.into()),
    };
    let offer = match offer {
        CodeActionOrCommand::Command(command) => {
            return beyond(
                command.title,
                "it runs a command on the server",
                None,
                false,
            );
        }
        CodeActionOrCommand::CodeAction(offer) => offer,
    };
    let kind = offer.kind.map(|kind| kind.as_str().to_owned());
    let is_preferred = offer.is_preferred.unwrap_or(false);
    if let Some(disabled) = offer.disabled {
        let why = format!("the server says it can't be done here: {}", disabled.reason);
        return beyond(offer.title, &why, kind, is_preferred);
    }
    let change = match (offer.edit, offer.command) {
        (_, Some(_)) => Change::Beyond("it also runs a command on the server".into()),
        (None, None) => Change::Beyond("the server didn't say what it changes".into()),
        (Some(edit), None) => edits(edit, uri, rope, unit),
    };
    CodeAction {
        title: offer.title.into(),
        kind: kind.map(Into::into),
        is_preferred,
        change,
    }
}

/// What `edit` changes, when it is only text of the document at `uri`, which held `rope`.
fn edits(edit: WorkspaceEdit, uri: &Uri, rope: &Rope, unit: Unit) -> Change {
    let mut per_file: BTreeMap<Box<str>, Vec<ServerEdit>> = BTreeMap::new();
    let mut add = |at: &Uri, edits: Vec<ServerEdit>| {
        per_file
            .entry(
                location::path(at.as_str())
                    .map_or_else(|| at.as_str().into(), |path| path.to_string_lossy().into()),
            )
            .or_default()
            .extend(edits);
    };
    for (at, list) in edit.changes.into_iter().flatten() {
        add(&at, list);
    }
    match edit.document_changes {
        Some(DocumentChanges::Edits(documents)) => {
            for document in documents {
                add(&document.text_document.uri, plain(document.edits));
            }
        }
        Some(DocumentChanges::Operations(operations)) => {
            for operation in operations {
                match operation {
                    DocumentChangeOperation::Edit(document) => {
                        add(&document.text_document.uri, plain(document.edits));
                    }
                    DocumentChangeOperation::Op(_) => {
                        return Change::Beyond("it creates, renames or deletes files".into());
                    }
                }
            }
        }
        None => {}
    }
    let this: Box<str> = location::path(uri.as_str())
        .map_or_else(|| uri.as_str().into(), |path| path.to_string_lossy().into());
    if per_file.keys().any(|file| *file != this) {
        return Change::Beyond("it changes other files".into());
    }
    let mut made = Vec::new();
    for edit in per_file.remove(&this).into_iter().flatten() {
        let start = position::offset(rope, unit, edit.range.start);
        let end = position::offset(rope, unit, edit.range.end);
        let (Some(start), Some(end)) = (start, end) else {
            return Change::Beyond("an edit starts or ends inside a character".into());
        };
        made.push(TextEdit {
            range: start..end.max(start),
            text: edit.new_text.into(),
        });
    }
    if let Some(why) = actions::check_edits(&made, rope) {
        return Change::Beyond(format!("the server's edits can't be made: {why}").into());
    }
    Change::Edits(made.into())
}

/// The edits of a document, annotated or not, as plain edits.
fn plain(edits: Vec<OneOf<ServerEdit, lsp_types::AnnotatedTextEdit>>) -> Vec<ServerEdit> {
    edits
        .into_iter()
        .map(|edit| match edit {
            OneOf::Left(edit) => edit,
            OneOf::Right(annotated) => annotated.text_edit,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use serde_json::json;

    use super::*;

    fn uri() -> Uri {
        location::uri(Path::new("/p/a.x"))
    }

    fn read(result: &Value) -> ActionsAnswer {
        let message = json!({"id": 3, "result": result});
        answer(&message, &uri(), &Rope::from("one\ntwo é\n"), Unit::Utf16)
    }

    fn only(answer: ActionsAnswer) -> CodeAction {
        match answer {
            ActionsAnswer::Actions(actions) => {
                assert_eq!(actions.len(), 1);
                actions.into_vec().remove(0)
            }
            other => panic!("one action: {other:?}"),
        }
    }

    fn edit_in(file: &str, line: u32, from: u32, to: u32, text: &str) -> Value {
        json!({"changes": {file: [{
            "range": {"start": {"line": line, "character": from}, "end": {"line": line, "character": to}},
            "newText": text,
        }]}})
    }

    #[test]
    fn an_edit_of_the_document_is_read_as_bytes() {
        let result = json!([{
            "title": "Shout",
            "kind": "quickfix",
            "isPreferred": true,
            "edit": edit_in("file:///p/a.x", 1, 4, 5, "E"),
        }]);

        let action = only(read(&result));

        assert_eq!(&*action.title, "Shout");
        assert_eq!(action.kind.as_deref(), Some("quickfix"));
        assert!(action.is_preferred);
        let Change::Edits(edits) = action.change else {
            panic!("edits: {:?}", action.change);
        };
        // "one\n" is 4 bytes, "two " is 4 more, and the é is the two bytes after
        assert_eq!(
            &*edits,
            [TextEdit {
                range: 8..10,
                text: "E".into()
            }]
        );
    }

    #[test]
    fn edits_in_document_changes_are_read_too() {
        let result = json!([{
            "title": "Shout",
            "edit": {"documentChanges": [{
                "textDocument": {"uri": "file:///p/a.x", "version": 1},
                "edits": [{
                    "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                    "newText": "ONE",
                }],
            }]},
        }]);

        let Change::Edits(edits) = only(read(&result)).change else {
            panic!("edits");
        };
        assert_eq!(
            &*edits,
            [TextEdit {
                range: 0..3,
                text: "ONE".into()
            }]
        );
    }

    #[test]
    fn what_wend_cannot_do_yet_is_kept_with_why() {
        let other = edit_in("file:///p/b.x", 0, 0, 0, "x");
        let result = json!([
            {"title": "Other file", "edit": other},
            {"title": "Run", "command": {"title": "Run", "command": "x"}},
            {"title": "Both", "edit": edit_in("file:///p/a.x", 0, 0, 0, "x"), "command": {"title": "r", "command": "x"}},
            {"title": "Off", "disabled": {"reason": "nothing selected"}},
            {"title": "Create", "edit": {"documentChanges": [{"kind": "create", "uri": "file:///p/n.x"}]}},
            {"title": "Bare"},
            {"title": "Plain command", "command": "x", "arguments": []},
        ]);

        let ActionsAnswer::Actions(actions) = read(&result) else {
            panic!("actions");
        };

        assert_eq!(
            actions.len(),
            7,
            "every one is offered, so the user sees what exists"
        );
        assert!(
            actions
                .iter()
                .all(|action| matches!(action.change, Change::Beyond(_)))
        );
        assert!(
            matches!(&actions[3].change, Change::Beyond(why) if why.contains("nothing selected"))
        );
    }

    #[test]
    fn edits_that_cannot_be_made_are_beyond_too() {
        let overlapping = json!({"changes": {"file:///p/a.x": [
            {"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}}, "newText": ""},
            {"range": {"start": {"line": 0, "character": 2}, "end": {"line": 0, "character": 3}}, "newText": ""},
        ]}});
        let action = only(read(&json!([{"title": "Bad", "edit": overlapping}])));
        assert!(matches!(action.change, Change::Beyond(why) if why.contains("same text")));
    }

    #[test]
    fn no_answer_or_an_empty_one_is_nothing() {
        assert_eq!(read(&Value::Null), ActionsAnswer::Nothing);
        assert_eq!(read(&json!([])), ActionsAnswer::Nothing);
    }

    #[test]
    fn an_error_or_a_shape_that_is_not_one_says_why() {
        let error = json!({"id": 3, "error": {"code": -32801, "message": "content modified"}});
        assert_eq!(
            answer(&error, &uri(), &Rope::new(), Unit::Utf16),
            ActionsAnswer::Unavailable("the language server answered: content modified".into())
        );
        assert!(matches!(
            read(&json!("nope")),
            ActionsAnswer::Unavailable(_)
        ));
    }

    #[test]
    fn the_request_carries_the_range_and_what_is_wrong_in_it() {
        let rope = Rope::from("one\ntwo\n");
        let problem = actions::Problem {
            range: 4..7,
            severity: Severity::Warning,
            message: "unused".into(),
            source: Some("rustc".into()),
            code: Some("W1".into()),
        };

        let asked = params(&uri(), &rope, Unit::Utf8, &(5..6), &[problem]).unwrap();

        assert_eq!(asked.range.start, lsp_types::Position::new(1, 1));
        let sent = &asked.context.diagnostics[0];
        assert_eq!(sent.range.end, lsp_types::Position::new(1, 3));
        assert_eq!(sent.severity, Some(DiagnosticSeverity::WARNING));
        assert_eq!(sent.code, Some(NumberOrString::String("W1".into())));
        assert_eq!(sent.source.as_deref(), Some("rustc"));
        assert!(params(&uri(), &rope, Unit::Utf8, &(0..99), &[]).is_none());
    }
}
