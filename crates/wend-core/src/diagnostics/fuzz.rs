//! Drives a store with random calls, checks its invariants after each one (S-INVARIANTS) and
//! compares it with a plain map that gets the same calls.

use std::{collections::BTreeMap, path::Path};

use crop::Rope;
use proptest::{collection, prelude::*};

use super::{Counts, Diagnostic, Position, Ranges, Severity, Store, Unit};
use crate::{
    FilePath,
    buffer::{Buffer, Changes},
    text::fuzz as text_fuzz,
};

/// Has `store` follow `changes`, which took the open document of `path` to `rope`.
fn follow(store: &mut Store, path: &FilePath, rope: &Rope, changes: &Changes) {
    let edits = match changes {
        Changes::Edits(edits) => Some(&**edits),
        Changes::Replaced => None,
    };
    store.follow_edits(path, rope, edits);
}

#[derive(Debug, Clone)]
enum Call {
    Replace {
        file: usize,
        server: usize,
        severities: Vec<Severity>,
    },
    Forget {
        file: usize,
    },
    DropServer {
        server: usize,
        file: usize,
    },
    /// Edits the text of the file, which opens it, and has the store follow.
    Edit {
        file: usize,
        at: usize,
        len: usize,
        text: String,
    },
}

const FILES: [&str; 3] = ["/a", "/b", "/c"];
const SERVERS: [&str; 2] = ["one", "two"];

fn call() -> impl Strategy<Value = Call> {
    let severity = prop::sample::select(vec![
        Severity::Error,
        Severity::Warning,
        Severity::Information,
        Severity::Hint,
    ]);
    prop_oneof![
        4 => (0..FILES.len(), 0..SERVERS.len(), collection::vec(severity, 0..4))
            .prop_map(|(file, server, severities)| Call::Replace { file, server, severities }),
        1 => (0..FILES.len()).prop_map(|file| Call::Forget { file }),
        1 => (0..SERVERS.len(), 0..FILES.len())
            .prop_map(|(server, file)| Call::DropServer { server, file }),
        4 => (0..FILES.len(), any::<usize>(), 0..6usize, text_fuzz::text())
            .prop_map(|(file, at, len, text)| Call::Edit { file, at, len, text }),
    ]
}

fn file(index: usize) -> FilePath {
    FilePath::new(Path::new(FILES[index])).unwrap()
}

fn diagnostic(severity: Severity) -> Diagnostic {
    Diagnostic {
        start: Position { line: 0, column: 1 },
        end: Position { line: 1, column: 2 },
        severity,
        message: "m".into(),
        source: None,
        code: None,
    }
}

/// Moves `byte` back onto a char boundary of the text of `buffer`.
fn snap(buffer: &Buffer, mut byte: usize) -> usize {
    while !buffer.rope().is_char_boundary(byte) {
        byte -= 1;
    }
    byte
}

/// Checks that what is placed of a file is in the text `buffer` holds of it.
fn check_placed(store: &Store, path: &FilePath, buffer: &Buffer) {
    let rope = buffer.rope();
    for report in store.reports(path) {
        if let Ranges::Placed(ranges) = report.ranges() {
            assert!(
                ranges.iter().all(|range| range.end <= rope.byte_len()
                    && rope.is_char_boundary(range.start)
                    && rope.is_char_boundary(range.end)),
                "{ranges:?} are in the text"
            );
        }
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..32)) {
        let mut store = Store::default();
        let mut buffers: [Option<Buffer>; FILES.len()] = Default::default();
        let mut model = BTreeMap::<(usize, usize), Vec<Severity>>::new();

        for call in calls {
            match call {
                Call::Replace { file: at, server, severities } => {
                    let diagnostics = severities.iter().copied().map(diagnostic).collect();
                    store.replace(&file(at), SERVERS[server].into(), Unit::Utf8, diagnostics);
                    // As the editor does, whose buffers have had their changes taken by then
                    if let Some(buffer) = &buffers[at] {
                        store.place(&file(at), buffer.rope());
                    }
                    model.insert((at, server), severities);
                }
                Call::Forget { file: at } => {
                    store.forget(&file(at));
                    model.retain(|key, _| key.0 != at);
                }
                Call::DropServer { server, file: of } => {
                    let gone = file(of);
                    store.drop_server(SERVERS[server], |path| *path == gone);
                    model.remove(&(of, server));
                }
                Call::Edit { file: at, at: from, len, text } => {
                    let buffer = buffers[at].get_or_insert_with(|| {
                        let mut buffer = Buffer::from("é\r\n🦀 text\n");
                        let changes = buffer.take_changes();
                        follow(&mut store, &file(at), buffer.rope(), &changes);
                        buffer
                    });
                    let start = snap(buffer, from % (buffer.rope().byte_len() + 1));
                    let end = snap(buffer, (start + len).min(buffer.rope().byte_len()));
                    buffer.edit(start..end, &text);
                    let changes = buffer.take_changes();
                    follow(&mut store, &file(at), buffer.rope(), &changes);
                }
            }
            for (at, buffer) in buffers.iter().enumerate() {
                if let Some(buffer) = buffer {
                    check_placed(&store, &file(at), buffer);
                }
            }
            store.check_invariants();

            for (at, server) in (0..FILES.len()).flat_map(|at| [(at, 0), (at, 1)]) {
                let kept: Vec<_> = store
                    .reports(&file(at))
                    .iter()
                    .filter(|report| report.server() == SERVERS[server])
                    .flat_map(|report| report.items().iter().map(|item| item.severity))
                    .collect();
                let said = model.get(&(at, server)).cloned().unwrap_or_default();
                prop_assert_eq!(kept, said, "the newest list of each server is kept");
            }
            let errors = model.values().flatten().filter(|&&said| said == Severity::Error).count();
            let Counts { errors: counted, .. } = store.total();
            prop_assert_eq!(counted, errors);
        }
    }
}
