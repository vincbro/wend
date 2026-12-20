//! Cuts a random stream into random pieces and checks the lines are the ones the whole stream
//! has, which is what a plain split of it gives.

use proptest::{collection, prelude::*};

use super::*;

proptest! {
    #[test]
    fn the_lines_do_not_depend_on_how_the_stream_is_cut(
        // Few distinct bytes, so line breaks and carriage returns are common
        stream in collection::vec(prop_oneof![Just(b'\n'), Just(b'\r'), Just(b'a'), any::<u8>()], 0..200),
        cuts in collection::vec(0..200usize, 0..8),
    ) {
        let mut cuts: Vec<usize> = cuts.into_iter().map(|cut| cut.min(stream.len())).collect();
        cuts.sort_unstable();
        cuts.dedup();

        let mut lines = Lines::new();
        let mut found: Vec<Vec<u8>> = Vec::new();
        let mut from = 0;
        for cut in cuts.iter().copied().chain([stream.len()]) {
            lines.feed(&stream[from..cut], |line| found.push(line.to_vec()));
            from = cut;
        }
        lines.finish(|line| found.push(line.to_vec()));

        let model: Vec<Vec<u8>> = stream
            .split(|&byte| byte == b'\n')
            .map(|line| line.strip_suffix(b"\r").unwrap_or(line).to_vec())
            .filter(|line| !line.is_empty())
            .collect();
        prop_assert_eq!(found, model);
    }
}
