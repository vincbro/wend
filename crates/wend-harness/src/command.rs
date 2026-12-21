use std::path::Path;

/// A program to run, with what it needs to be run the same way each time. The frontend connects
/// its input and output to the driver's [`Protocol`](crate::Protocol).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Command {
    pub program: Box<str>,
    pub arguments: Box<[Box<str>]>,
    pub directory: Box<Path>,
    /// Variables to set besides the ones the frontend runs with, as name and value.
    pub environment: Box<[(Box<str>, Box<str>)]>,
}
