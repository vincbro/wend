//! What language servers say is wrong with the files, as the frontend hands it to the editor,
//! and the store the editor keeps it in.

use std::{collections::BTreeMap, ops::Range};

use crate::FilePath;

#[cfg(test)]
mod fuzz;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

/// What one server last said is wrong with one file. Where each diagnostic is stays apart from
/// what it says, so following an edit passes over positions only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    server: Box<str>,
    unit: Unit,
    ranges: Box<[Range<Position>]>,
    items: Box<[Item]>,
    counts: Counts,
}

impl Report {
    #[must_use]
    pub fn server(&self) -> &str {
        &self.server
    }

    /// What the columns of `ranges` count.
    #[must_use]
    pub fn unit(&self) -> Unit {
        self.unit
    }

    /// Where each of `items` is, in the same order, as the server gave it.
    #[must_use]
    pub fn ranges(&self) -> &[Range<Position>] {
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
/// is empty, a report has as many ranges as items, and the counts of each report and the total
/// are of the items kept. `check_invariants` checks them, in a store of at most
/// `MAX_CHECKED_ITEMS`.
#[derive(Debug, Default)]
pub struct Store {
    files: BTreeMap<FilePath, Vec<Report>>,
    total: Counts,
}

impl Store {
    /// The reports of the file at `path`, one for each server that finds something wrong.
    #[must_use]
    pub fn reports(&self, path: &FilePath) -> &[Report] {
        self.files.get(path).map_or(&[], Vec::as_slice)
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
                unit,
                ranges: ranges.into(),
                items: items.into(),
                counts,
            });
        }
        if reports.is_empty() {
            self.files.remove(path);
        }
        self.check_invariants();
    }

    /// Forgets everything said of the file at `path`.
    pub(crate) fn forget(&mut self, path: &FilePath) {
        for report in self.files.remove(path).into_iter().flatten() {
            self.total.remove(report.counts);
        }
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
                assert_eq!(report.ranges.len(), report.items.len(), "one range each");
                assert_eq!(report.counts, Counts::of(&report.items), "of its items");
                total.add(report.counts);
            }
        }
        assert_eq!(self.total, total, "the total is of every report");
    }
}
