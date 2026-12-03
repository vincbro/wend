//! What language servers say is wrong with the files, as the frontend hands it to the editor,
//! and the store the editor keeps it in.

use std::{collections::BTreeMap, ops::Range};

use crop::Rope;

use crate::{FilePath, buffer::Changes};

#[cfg(test)]
mod fuzz;
mod place;

/// What the columns of a `Position` count, which each server picks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unit {
    Utf8,
    Utf16,
}

/// A place in a text as a server gives it. Nothing says it is inside the text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Position {
    /// Counted from 0.
    pub line: u32,
    /// How far into the line, in the `Unit` of the list.
    pub column: u32,
}

/// How bad a diagnostic is, the worst ordered first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Severity {
    Error,
    Warning,
    Information,
    Hint,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: Position,
    pub end: Position,
    pub severity: Severity,
    pub message: Box<str>,
    /// Who found it, such as `rustc` or `clippy`.
    pub source: Option<Box<str>>,
    pub code: Option<Box<str>>,
}

/// The most diagnostics a store is checked with, since the check passes over every one.
const MAX_CHECKED_ITEMS: usize = 1 << 10;

/// How many diagnostics there are of each severity.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Counts {
    pub errors: usize,
    pub warnings: usize,
    pub information: usize,
    pub hints: usize,
}

impl Counts {
    fn of(items: &[Item]) -> Self {
        let mut counts = Self::default();
        for item in items {
            *match item.severity {
                Severity::Error => &mut counts.errors,
                Severity::Warning => &mut counts.warnings,
                Severity::Information => &mut counts.information,
                Severity::Hint => &mut counts.hints,
            } += 1;
        }
        counts
    }

    fn sum(self) -> usize {
        self.errors + self.warnings + self.information + self.hints
    }

    fn add(&mut self, other: Self) {
        self.errors += other.errors;
        self.warnings += other.warnings;
        self.information += other.information;
        self.hints += other.hints;
    }

    /// Takes away `other`, which was added before.
    fn remove(&mut self, other: Self) {
        self.errors -= other.errors;
        self.warnings -= other.warnings;
        self.information -= other.information;
        self.hints -= other.hints;
    }
}

/// What a diagnostic says, apart from where it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub severity: Severity,
    pub message: Box<str>,
    /// Who found it, such as `rustc` or `clippy`.
    pub source: Option<Box<str>>,
    pub code: Option<Box<str>>,
}

/// Where the diagnostics of a report are, all of them in the same state.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ranges {
    /// As the server gave them, of a file that isn't open.
    Sent {
        unit: Unit,
        ranges: Box<[Range<Position>]>,
    },
    /// Bytes of the text of the open document, which follow its edits. Each is on char
    /// boundaries inside the text and starts no later than it ends.
    Placed(Box<[Range<usize>]>),
    /// The text became another with nothing to say how, so they are nowhere until the server
    /// sends a new list.
    Lost,
}

impl Ranges {
    /// How many there are, none when they are lost.
    fn len(&self) -> Option<usize> {
        match self {
            Self::Sent { ranges, .. } => Some(ranges.len()),
            Self::Placed(ranges) => Some(ranges.len()),
            Self::Lost => None,
        }
    }

    fn check_order(&self) {
        if let Self::Placed(ranges) = self {
            assert!(
                ranges.iter().all(|range| range.start <= range.end),
                "a range starts no later than it ends"
            );
        }
    }

    /// Turns what was sent into bytes of `rope`.
    fn place(&mut self, rope: &Rope) {
        let Self::Sent { unit, ranges } = self else {
            return;
        };
        let placed = ranges
            .iter()
            .map(|range| {
                let start = place::byte_of(rope, range.start, *unit);
                // A server may give a range that ends before it starts
                start..place::byte_of(rope, range.end, *unit).max(start)
            })
            .collect();
        *self = Self::Placed(placed);
    }

    /// Moves what is placed along with `changes`.
    fn follow(&mut self, changes: &Changes) {
        let Self::Placed(ranges) = self else {
            return;
        };
        let Changes::Edits(edits) = changes else {
            *self = Self::Lost;
            return;
        };
        for range in ranges {
            for edit in edits {
                let start = edit.map_pos(range.start);
                *range = start..edit.map_end(range.end).max(start);
            }
        }
    }
}

/// What one server last said is wrong with one file. Where each diagnostic is stays apart from
/// what it says, so following an edit passes over positions only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    server: Box<str>,
    ranges: Ranges,
    items: Box<[Item]>,
    counts: Counts,
}

impl Report {
    #[must_use]
    pub fn server(&self) -> &str {
        &self.server
    }

    /// Where each of `items` is, in the same order.
    #[must_use]
    pub fn ranges(&self) -> &Ranges {
        &self.ranges
    }

    #[must_use]
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    #[must_use]
    pub fn counts(&self) -> Counts {
        self.counts
    }
}

/// The diagnostics of every file a server has said something of, open or not.
///
/// After every call each file has at least one report, no two of them from one server, no report
/// is empty, a report that has ranges has as many as items, none ending before it starts, and the counts of each report and the total
/// are of the items kept. `check_invariants` checks them, in a store of at most
/// `MAX_CHECKED_ITEMS`.
#[derive(Debug, Default)]
pub struct Store {
    files: BTreeMap<FilePath, Vec<Report>>,
    total: Counts,
    revision: u64,
}

impl Store {
    /// Goes up whenever the reports of any file may have changed, so what is made from them is
    /// only made again then.
    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    /// The bytes of the open document of `path` that something is wrong with, and how badly, in
    /// no order. They may overlap.
    pub(crate) fn marks(
        &self,
        path: &FilePath,
    ) -> impl Iterator<Item = (Range<usize>, Severity)> + '_ {
        self.reports(path).iter().flat_map(|report| {
            let placed = match &report.ranges {
                Ranges::Placed(ranges) => &**ranges,
                Ranges::Sent { .. } | Ranges::Lost => &[],
            };
            placed
                .iter()
                .cloned()
                .zip(report.items.iter().map(|item| item.severity))
        })
    }

    /// The reports of the file at `path`, one for each server that finds something wrong.
    #[must_use]
    pub fn reports(&self, path: &FilePath) -> &[Report] {
        self.files.get(path).map_or(&[], Vec::as_slice)
    }

    /// The counts of what `server` says of the files `is_theirs` picks. Passes over every file.
    pub(crate) fn counts_of(&self, server: &str, is_theirs: impl Fn(&FilePath) -> bool) -> Counts {
        let mut counts = Counts::default();
        let reports = self
            .files
            .iter()
            .filter(|(path, _)| is_theirs(path))
            .filter_map(|(_, reports)| reports.iter().find(|report| *report.server == *server));
        for report in reports {
            counts.add(report.counts);
        }
        counts
    }

    /// The counts over every file.
    #[must_use]
    pub fn total(&self) -> Counts {
        self.total
    }

    /// Replaces what `server` said of the file at `path` with `diagnostics`, whose columns count
    /// `unit`. An empty list clears it.
    pub(crate) fn replace(
        &mut self,
        path: &FilePath,
        server: Box<str>,
        unit: Unit,
        diagnostics: Box<[Diagnostic]>,
    ) {
        self.revision += 1;
        let reports = self.files.entry(path.clone()).or_default();
        if let Some(index) = reports.iter().position(|report| report.server == server) {
            self.total.remove(reports.swap_remove(index).counts);
        }
        if !diagnostics.is_empty() {
            let (ranges, items): (Vec<_>, Vec<_>) = diagnostics
                .into_iter()
                .map(|diagnostic| {
                    let item = Item {
                        severity: diagnostic.severity,
                        message: diagnostic.message,
                        source: diagnostic.source,
                        code: diagnostic.code,
                    };
                    (diagnostic.start..diagnostic.end, item)
                })
                .unzip();
            let counts = Counts::of(&items);
            self.total.add(counts);
            reports.push(Report {
                server,
                ranges: Ranges::Sent {
                    unit,
                    ranges: ranges.into(),
                },
                items: items.into(),
                counts,
            });
        }
        if reports.is_empty() {
            self.files.remove(path);
        }
        self.check_invariants();
    }

    /// Places what was sent of the file at `path`, whose open document holds `rope`. The
    /// changes of the document have to be taken first, or the next `follow` moves the ranges by
    /// edits the text already had when they were placed.
    pub(crate) fn place(&mut self, path: &FilePath, rope: &Rope) {
        for report in self.files.get_mut(path).into_iter().flatten() {
            report.ranges.place(rope);
            self.revision += 1;
        }
        self.check_invariants();
    }

    /// Takes in that the open document of `path` now holds `rope`, which `changes` led to. What
    /// was placed moves with them, and what was only sent is placed.
    pub(crate) fn follow(&mut self, path: &FilePath, rope: &Rope, changes: &Changes) {
        for report in self.files.get_mut(path).into_iter().flatten() {
            report.ranges.follow(changes);
            report.ranges.place(rope);
            self.revision += 1;
        }
        self.check_invariants();
    }

    /// Forgets everything said of the file at `path`.
    pub(crate) fn forget(&mut self, path: &FilePath) {
        for report in self.files.remove(path).into_iter().flatten() {
            self.total.remove(report.counts);
            self.revision += 1;
        }
        self.check_invariants();
    }

    /// Forgets what `server` said of every file that `is_gone` says it was of, for a server
    /// that no longer runs.
    pub(crate) fn drop_server(&mut self, server: &str, is_gone: impl Fn(&FilePath) -> bool) {
        self.files.retain(|path, reports| {
            if let Some(index) = reports.iter().position(|report| *report.server == *server)
                && is_gone(path)
            {
                self.total.remove(reports.swap_remove(index).counts);
                self.revision += 1;
            }
            !reports.is_empty()
        });
        self.check_invariants();
    }

    pub(crate) fn check_invariants(&self) {
        if !cfg!(debug_assertions) || self.total.sum() > MAX_CHECKED_ITEMS {
            return;
        }
        let mut total = Counts::default();
        for reports in self.files.values() {
            assert!(!reports.is_empty(), "a file is kept for its reports");
            for (index, report) in reports.iter().enumerate() {
                assert!(
                    !reports[..index]
                        .iter()
                        .any(|other| other.server == report.server),
                    "a server has one report of a file"
                );
                assert!(!report.items.is_empty(), "an empty list is no report");
                report.ranges.check_order();
                let len = report.ranges.len().unwrap_or(report.items.len());
                assert_eq!(len, report.items.len(), "one range each");
                assert_eq!(report.counts, Counts::of(&report.items), "of its items");
                total.add(report.counts);
            }
        }
        assert_eq!(self.total, total, "the total is of every report");
    }
}
