//! Adds random text to the logs and checks their invariants after each (S-INVARIANTS).

use std::path::Path;

use proptest::{collection, prelude::*};

use super::ServerLogs;
use crate::{server::ServerKey, text_box::fuzz as text_box_fuzz};

proptest! {
    #[test]
    fn no_sequence_of_lines_breaks_the_invariants(
        calls in collection::vec((0..3usize, text_box_fuzz::text(), 1..3000usize), 0..8),
    ) {
        let mut logs = ServerLogs::default();
        for (server, line, times) in calls {
            let key = ServerKey {
                name: ["a", "b", "c"][server].into(),
                root: Path::new("/p").into(),
            };
            logs.add(&key, &format!("{line}\n").repeat(times));
            logs.check_invariants();
        }
    }
}
