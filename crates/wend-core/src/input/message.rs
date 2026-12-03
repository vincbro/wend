use crate::input::Failure;

/// Something the frontend has to tell the user. What the editor works with has an input of its
/// own.
#[derive(Debug, Clone)]
pub enum Message {
    /// Something it was asked to do and could not, which the editor also recovers from. A
    /// frontend reports every failure this way, not by exiting.
    Failed(Failure),
}
