//! What a completion request says and how its answer is read.

use lsp_types::{
    CompletionContext, CompletionItem as ServerItem, CompletionItemKind, CompletionParams,
    CompletionResponse, CompletionTextEdit, CompletionTriggerKind, PartialResultParams,
    TextDocumentIdentifier, TextDocumentPositionParams, TextEdit as ServerEdit, Uri,
    WorkDoneProgressParams,
};
use serde_json::Value;
use wend_core::{
    Rope, completion,
    completion::{CompletionAnswer, CompletionItem, ItemKind, Resolved, Trigger},
    diagnostics::Unit,
};
use wend_text::text::TextEdit;

use super::position;

/// What the request for the completions at byte `at` of `rope` says, none when that isn't in it
/// or `trigger` is a character the server doesn't take as one, which is in `triggers`.
pub(super) fn params(
    uri: &Uri,
    rope: &Rope,
    unit: Unit,
    at: usize,
    trigger: Trigger,
    triggers: &str,
) -> Option<CompletionParams> {
    let (kind, character) = match trigger {
        Trigger::Manual | Trigger::Word => (CompletionTriggerKind::INVOKED, None),
        Trigger::Incomplete => (
            CompletionTriggerKind::TRIGGER_FOR_INCOMPLETE_COMPLETIONS,
            None,
        ),
        Trigger::Typed(typed) if triggers.contains(typed) => (
            CompletionTriggerKind::TRIGGER_CHARACTER,
            Some(typed.to_string()),
        ),
        Trigger::Typed(_) => return None,
    };
    Some(CompletionParams {
        text_document_position: TextDocumentPositionParams {
            text_document: TextDocumentIdentifier { uri: uri.clone() },
            position: position::position(rope, unit, at)?,
        },
        work_done_progress_params: WorkDoneProgressParams::default(),
        partial_result_params: PartialResultParams::default(),
        context: Some(CompletionContext {
            trigger_kind: kind,
            trigger_character: character,
        }),
    })
}

/// Reads the response to a completion request made at byte `at` of `rope`.
pub(super) fn answer(
    message: &Value,
    rope: &Rope,
    unit: Unit,
    at: usize,
    can_resolve: bool,
) -> CompletionAnswer {
    if let Some(error) = message.get("error").filter(|error| !error.is_null()) {
        let said = error["message"].as_str().unwrap_or("no reason given");
        return CompletionAnswer::Unavailable(
            format!("the language server answered: {said}").into(),
        );
    }
    let Ok(response) =
        serde_json::from_value::<Option<CompletionResponse>>(message["result"].clone())
    else {
        return CompletionAnswer::Unavailable(
            "the language server's completions can't be read".into(),
        );
    };
    let (offered, is_incomplete) = match response {
        None => return CompletionAnswer::Nothing,
        Some(CompletionResponse::Array(items)) => (items, false),
        Some(CompletionResponse::List(list)) => (list.items, list.is_incomplete),
    };
    let items: Box<[CompletionItem]> = offered
        .into_iter()
        .filter_map(|item| item_of(item, rope, unit, at, can_resolve))
        .collect();
    if items.is_empty() {
        CompletionAnswer::Nothing
    } else {
        CompletionAnswer::Items {
            items,
            is_incomplete,
        }
    }
}

/// The item as bytes of `rope`, none when a place of it isn't in it.
fn item_of(
    item: ServerItem,
    rope: &Rope,
    unit: Unit,
    at: usize,
    can_resolve: bool,
) -> Option<CompletionItem> {
    // What it needs to be asked with, for an item that has data to be asked about
    let resolve = (can_resolve && item.data.is_some() && item.additional_text_edits.is_none())
        .then(|| serde_json::to_string(&item).ok())
        .flatten();
    let edit = match item.text_edit {
        Some(CompletionTextEdit::Edit(edit)) => text_edit(&edit, rope, unit)?,
        Some(CompletionTextEdit::InsertAndReplace(edit)) => text_edit(
            &ServerEdit {
                range: edit.insert,
                new_text: edit.new_text,
            },
            rope,
            unit,
        )?,
        None => TextEdit {
            range: completion::name_start(rope, at)..at,
            text: item.insert_text.as_deref().unwrap_or(&item.label).into(),
        },
    };
    // What is typed is from where the edit starts to the cursor, so it can't start after it
    if edit.range.start > at {
        return None;
    }
    let extra = item
        .additional_text_edits
        .into_iter()
        .flatten()
        .map(|edit| text_edit(&edit, rope, unit))
        .collect::<Option<Box<[_]>>>()?;
    let filter = item.filter_text.as_deref().unwrap_or(&item.label);
    let sort = item.sort_text.as_deref().unwrap_or(&item.label);
    Some(CompletionItem {
        filter: filter.into(),
        sort: sort.into(),
        // The description of the label details is what a server that sends no detail says of the
        // type or the signature
        detail: item
            .detail
            .or_else(|| {
                item.label_details
                    .and_then(|details| details.detail.or(details.description))
            })
            .map(Into::into),
        label: item.label.into(),
        kind: item.kind.map_or(ItemKind::Other, kind_of),
        edit,
        extra,
        resolve: resolve.map(Into::into),
    })
}

/// What the kind the server gave is drawn as.
fn kind_of(kind: CompletionItemKind) -> ItemKind {
    match kind {
        CompletionItemKind::METHOD
        | CompletionItemKind::FUNCTION
        | CompletionItemKind::CONSTRUCTOR => ItemKind::Function,
        CompletionItemKind::FIELD | CompletionItemKind::PROPERTY => ItemKind::Field,
        CompletionItemKind::VARIABLE | CompletionItemKind::VALUE => ItemKind::Variable,
        CompletionItemKind::CONSTANT | CompletionItemKind::ENUM_MEMBER => ItemKind::Constant,
        CompletionItemKind::CLASS
        | CompletionItemKind::INTERFACE
        | CompletionItemKind::ENUM
        | CompletionItemKind::STRUCT
        | CompletionItemKind::TYPE_PARAMETER => ItemKind::Type,
        CompletionItemKind::MODULE => ItemKind::Module,
        CompletionItemKind::KEYWORD => ItemKind::Keyword,
        CompletionItemKind::SNIPPET => ItemKind::Snippet,
        _ => ItemKind::Other,
    }
}

/// What the response to a request to fill in an item says: its detail and the other edits it
/// makes. None when it doesn't say, or says what can't be read.
pub(super) fn resolved(message: &Value, rope: &Rope, unit: Unit) -> Option<Resolved> {
    let item: ServerItem = serde_json::from_value(message.get("result")?.clone()).ok()?;
    let extra = item
        .additional_text_edits
        .into_iter()
        .flatten()
        .map(|edit| text_edit(&edit, rope, unit))
        .collect::<Option<Box<[_]>>>()?;
    Some(Resolved {
        detail: item.detail.map(Into::into),
        extra,
    })
}

fn text_edit(edit: &ServerEdit, rope: &Rope, unit: Unit) -> Option<TextEdit> {
    Some(TextEdit {
        range: position::offset(rope, unit, edit.range.start)?
            ..position::offset(rope, unit, edit.range.end)?,
        text: edit.new_text.as_str().into(),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn read(result: &Value, text: &str, at: usize) -> CompletionAnswer {
        answer(
            &json!({ "result": result }),
            &Rope::from(text),
            Unit::Utf16,
            at,
            false,
        )
    }

    #[test]
    fn an_item_with_no_edit_replaces_the_name_typed_with_what_it_inserts() {
        let answer = read(
            &json!([{ "label": "push", "insertText": "push(" }]),
            "v.pu",
            4,
        );

        let CompletionAnswer::Items { items, .. } = answer else {
            panic!("it offers the item");
        };
        assert_eq!(items[0].edit.range, 2..4);
        assert_eq!(&*items[0].edit.text, "push(");
        assert_eq!(&*items[0].filter, "push", "the label is what is matched");
    }

    #[test]
    fn an_item_with_an_edit_and_more_edits_is_read_in_bytes() {
        let answer = read(
            &json!({ "isIncomplete": true, "items": [{
                "label": "HashMap",
                "detail": "struct",
                "textEdit": { "newText": "HashMap",
                    "range": { "start": { "line": 1, "character": 0 },
                               "end": { "line": 1, "character": 2 } } },
                "additionalTextEdits": [{ "newText": "use a::HashMap;\n",
                    "range": { "start": { "line": 0, "character": 0 },
                               "end": { "line": 0, "character": 0 } } }],
            }]}),
            "fn\nHa",
            5,
        );

        let CompletionAnswer::Items {
            items,
            is_incomplete,
        } = answer
        else {
            panic!("it offers the item");
        };
        assert!(is_incomplete);
        assert_eq!(items[0].edit.range, 3..5);
        assert_eq!(items[0].extra[0].range, 0..0);
        assert_eq!(items[0].detail.as_deref(), Some("struct"));
    }

    #[test]
    fn an_item_with_data_is_kept_to_be_asked_about_when_the_server_resolves() {
        let result = json!([{ "label": "HashMap", "data": { "imports": [1] } }]);
        let read = |can_resolve| {
            let message = json!({ "result": result });
            answer(&message, &Rope::from("Hash"), Unit::Utf16, 4, can_resolve)
        };

        let CompletionAnswer::Items { items, .. } = read(true) else {
            panic!("it offers one");
        };
        assert!(
            items[0]
                .resolve
                .as_deref()
                .is_some_and(|raw| raw.contains("imports"))
        );
        let CompletionAnswer::Items { items, .. } = read(false) else {
            panic!("it offers one");
        };
        assert!(
            items[0].resolve.is_none(),
            "a server that doesn't resolve isn't asked"
        );
    }

    #[test]
    fn the_detail_falls_back_to_what_the_label_details_say() {
        let detail_of = |item: Value| {
            let CompletionAnswer::Items { items, .. } = read(&json!([item]), "v.pu", 4) else {
                panic!("it offers the item");
            };
            items[0].detail.as_deref().map(str::to_owned)
        };

        assert_eq!(
            detail_of(json!({ "label": "push", "detail": "fn(T)",
                "labelDetails": { "description": "other" } }))
            .as_deref(),
            Some("fn(T)"),
            "the detail comes first"
        );
        assert_eq!(
            detail_of(json!({ "label": "push",
                "labelDetails": { "description": "fn(&mut self, T)" } }))
            .as_deref(),
            Some("fn(&mut self, T)")
        );
        assert_eq!(detail_of(json!({ "label": "push" })), None);
    }

    #[test]
    fn what_the_server_fills_in_is_read_as_bytes() {
        let message = json!({ "result": { "label": "HashMap", "detail": "struct",
            "additionalTextEdits": [{ "newText": "use a::HashMap;\n",
                "range": { "start": { "line": 0, "character": 0 },
                           "end": { "line": 0, "character": 0 } } }] } });

        let resolved = resolved(&message, &Rope::from("fn"), Unit::Utf16).unwrap();

        assert_eq!(resolved.detail.as_deref(), Some("struct"));
        assert_eq!(resolved.extra[0].range, 0..0);
    }

    #[test]
    fn nothing_offered_and_an_error_are_told_apart() {
        assert_eq!(read(&Value::Null, "a", 1), CompletionAnswer::Nothing);
        assert_eq!(read(&json!([]), "a", 1), CompletionAnswer::Nothing);
        let error = answer(
            &json!({ "error": { "message": "busy" } }),
            &Rope::from("a"),
            Unit::Utf16,
            1,
            false,
        );
        assert!(matches!(error, CompletionAnswer::Unavailable(why) if why.contains("busy")));
    }

    #[test]
    fn a_character_is_only_a_trigger_when_the_server_says_so() {
        let uri: Uri = "file:///a.rs".parse().unwrap();
        let rope = Rope::from("v.");

        let asked = |trigger| params(&uri, &rope, Unit::Utf16, 2, trigger, ".:");

        assert!(asked(Trigger::Typed('.')).is_some());
        assert!(asked(Trigger::Typed('(')).is_none());
        assert!(asked(Trigger::Word).is_some());
    }
}
