//! Drives a store with random calls, checks its invariants after each one (S-INVARIANTS) and
//! compares it with a plain map that gets the same calls.

use std::{collections::BTreeMap, path::Path};

use proptest::{collection, prelude::*};

use super::{Counts, Diagnostic, Position, Severity, Store, Unit};
use crate::FilePath;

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
    ]
}

fn file(index: usize) -> FilePath {
    FilePath::new(Path::new(FILES[index])).unwrap()
}

fn diagnostic(severity: Severity) -> Diagnostic {
    let at = Position { line: 0, column: 0 };
    Diagnostic {
        start: at,
        end: at,
        severity,
        message: "m".into(),
        source: None,
        code: None,
    }
}

proptest! {
    #[test]
    fn no_sequence_of_calls_breaks_the_invariants(calls in collection::vec(call(), 0..32)) {
        let mut store = Store::default();
        let mut model = BTreeMap::<(usize, usize), Vec<Severity>>::new();

        for call in calls {
            match call {
                Call::Replace { file: at, server, severities } => {
                    let diagnostics = severities.iter().copied().map(diagnostic).collect();
                    store.replace(&file(at), SERVERS[server].into(), Unit::Utf8, diagnostics);
                    model.insert((at, server), severities);
                }
                Call::Forget { file: at } => {
                    store.forget(&file(at));
                    model.retain(|key, _| key.0 != at);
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
