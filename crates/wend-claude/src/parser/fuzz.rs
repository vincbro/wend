//! Feeds the parser a recorded run that is cut short, has lines of garbage put in it, and is cut
//! into pieces anywhere, and checks that it never panics, that every run ends with exactly one
//! answer or failure, and that the events are those of the same bytes read whole.

use proptest::{collection, prelude::*};

use super::*;

const RECORDINGS: [&str; 2] = [
    include_str!("../../tests/fixtures/reply.jsonl"),
    include_str!("../../tests/fixtures/tool.jsonl"),
];

/// A line that is not a message, with the awkward ones: not JSON, JSON of another shape, empty,
/// a result with no fields and one that is not UTF-8.
fn garbage() -> impl Strategy<Value = Vec<u8>> {
    prop_oneof![
        Just(b"not json".to_vec()),
        Just(b"[1,2]".to_vec()),
        Just(b"{\"type\":\"result\"}".to_vec()),
        Just(b"{\"type\":\"stream_event\",\"event\":null}".to_vec()),
        Just(Vec::new()),
        collection::vec(any::<u8>(), 0..40),
    ]
}

fn run(bytes: &[u8], cuts: &[usize], exit: Exit) -> Vec<Event> {
    let mut parser = ClaudeParser::new();
    let mut all = Vec::new();
    let mut events = Vec::new();
    let mut from = 0;
    for &cut in cuts.iter().chain([&bytes.len()]) {
        let cut = cut.clamp(from, bytes.len());
        parser.feed(&bytes[from..cut], &mut events);
        all.append(&mut events);
        from = cut;
    }
    parser.finish(exit, b"", &mut events);
    all.append(&mut events);
    all
}

proptest! {
    #[test]
    fn a_run_ends_with_one_answer_however_it_is_cut_short_or_spoiled(
        recording in 0..RECORDINGS.len(),
        // Where it stops, as a share of its length, and where garbage goes, as line numbers
        stop in prop_oneof![Just(100usize), 0..=100usize],
        spoiled in collection::vec((0..30usize, garbage()), 0..4),
        cuts in collection::vec(0..4000usize, 0..8),
        exit in prop_oneof![Just(Exit::Code(0)), Just(Exit::Code(1)), Just(Exit::Killed)],
    ) {
        let mut lines: Vec<Vec<u8>> = RECORDINGS[recording].lines().map(|line| line.as_bytes().to_vec()).collect();
        for (at, line) in spoiled {
            let at = at.min(lines.len());
            lines.insert(at, line);
        }
        let mut bytes: Vec<u8> = lines.join(&b'\n');
        bytes.push(b'\n');
        bytes.truncate(bytes.len() * stop / 100);
        let mut cuts = cuts;
        cuts.sort_unstable();

        let events = run(&bytes, &cuts, exit);

        let answers = events
            .iter()
            .filter(|event| matches!(event, Event::Finished { .. } | Event::Failed(_)))
            .count();
        prop_assert_eq!(answers, 1, "a run ends with one answer or one failure");
        prop_assert!(
            matches!(events.last(), Some(Event::Finished { .. } | Event::Failed(_))),
            "and it is the last thing"
        );
        prop_assert_eq!(events, run(&bytes, &[], exit), "the same as when the bytes come whole");
    }
}
