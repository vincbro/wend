use std::{fs, path::Path};

use proptest::{prelude::*, test_runner::Config as Runner};

use super::*;
use crate::files::testing::folder;

/// Folders and paths, with the ones that must never count: empty, relative, climbing out with
/// `..`, and one that can't be saved on a line.
const PATHS: [&str; 10] = [
    "/p",
    "/p/a",
    "/p/a/b",
    "/pa",
    "/q\nx",
    "",
    "p",
    "/p/..",
    "/p/a/../../q",
    "/q",
];

/// The positions in `PATHS` of the absolute paths with no `..`.
const NORMAL: [usize; 6] = [0, 1, 2, 3, 4, 9];

proptest! {
    // Each case writes to the disk, so only some of them run
    #![proptest_config(Runner::with_cases(Runner::default().cases / 4 + 1))]

    #[test]
    fn only_what_is_under_a_trusted_folder_is_covered_before_and_after_a_reload(
        calls in prop::collection::vec((0..PATHS.len(), any::<bool>()), 0..12),
    ) {
        let directory = folder("trust-fuzz");
        let file = directory.join("trusted");
        let mut trust = Trust::load(Some(file.clone().into()));
        // The positions of the trusted folders
        let mut model: Vec<usize> = vec![];
        let under = |path: usize, folders: &[usize]| {
            NORMAL.contains(&path)
                && folders
                    .iter()
                    .any(|&folder| Path::new(PATHS[path]).starts_with(PATHS[folder]))
        };

        for (at, trusted) in calls {
            trust.set(Path::new(PATHS[at]), trusted).unwrap();
            if NORMAL.contains(&at) {
                if !trusted {
                    model.retain(|&known| !Path::new(PATHS[at]).starts_with(PATHS[known]));
                } else if !under(at, &model) {
                    model.push(at);
                }
            }
            trust.check_invariants();

            let saved: Vec<usize> = model
                .iter()
                .copied()
                .filter(|&known| !PATHS[known].contains('\n'))
                .collect();
            // Only a call that changed the list has written it
            let reloaded = Trust::load(Some(file.clone().into()));
            for (path, spelled) in PATHS.iter().enumerate() {
                let covered = trust.covers(Path::new(spelled));
                prop_assert_eq!(covered, under(path, &model), "{:?}", spelled);
                if file.exists() && NORMAL.contains(&at) {
                    let covered = reloaded.covers(Path::new(spelled));
                    prop_assert_eq!(covered, under(path, &saved), "saved {:?}", spelled);
                }
            }
        }
        drop(fs::remove_dir_all(directory));
    }

    #[test]
    fn a_list_cut_off_anywhere_trusts_only_whole_lines(cut in 0..24_usize) {
        let directory = folder("trust-cut");
        let file = directory.join("trusted");
        let whole = b"/home/x/project\n/srv/a\n";
        fs::write(&file, &whole[..cut.min(whole.len())]).unwrap();

        let trust = Trust::load(Some(file.into()));

        prop_assert!(!trust.covers(Path::new("/home/other")));
        prop_assert!(!trust.covers(Path::new("/srv/b")));
        drop(fs::remove_dir_all(directory));
    }
}
