use std::path::Path;

/// A program to run, with what it needs to be run the same way each time. The frontend gives its
/// output to the [`Parser`](crate::Parser).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: Box<str>,
    pub arguments: Box<[Box<str>]>,
    pub directory: Box<Path>,
    /// Variables to set besides the ones the frontend runs with, as name and value.
    pub environment: Box<[(Box<str>, Box<str>)]>,
    /// What to write to its input before closing it, for a CLI that is given its prompt there.
    /// None means the input is closed at once.
    pub input: Option<Box<str>>,
}
