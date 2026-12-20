/// Cuts a stream of bytes into lines, for a CLI that prints one JSON message to a line. A piece
/// that ends in the middle of a line is kept until the rest comes, so the lines are the same
/// however the stream was cut into pieces.
///
/// After every public call the part kept holds no line break.
#[derive(Debug, Default)]
pub struct Lines {
    partial: Vec<u8>,
}

impl Lines {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Calls `line` with each line that `bytes` finishes, without its line break. An empty line is
    /// skipped.
    pub fn feed(&mut self, bytes: &[u8], mut line: impl FnMut(&[u8])) {
        let mut rest = bytes;
        while let Some(end) = rest.iter().position(|&byte| byte == b'\n') {
            let (head, tail) = rest.split_at(end);
            // The tail starts at the line break that was found
            rest = tail.split_first().map_or(&[][..], |(_, after)| after);
            if self.partial.is_empty() {
                emit(head, &mut line);
            } else {
                self.partial.extend_from_slice(head);
                emit(&self.partial, &mut line);
                self.partial.clear();
            }
        }
        self.partial.extend_from_slice(rest);
        self.check_invariants();
    }

    /// Calls `line` with what is kept, for a stream that ended without a last line break.
    pub fn finish(&mut self, mut line: impl FnMut(&[u8])) {
        emit(&self.partial, &mut line);
        self.partial.clear();
        self.check_invariants();
    }

    fn check_invariants(&self) {
        if !cfg!(debug_assertions) {
            return;
        }
        assert!(
            !self.partial.contains(&b'\n'),
            "a line break ends a line, so none is kept"
        );
    }
}

fn emit(line: &[u8], call: &mut impl FnMut(&[u8])) {
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    if !line.is_empty() {
        call(line);
    }
}

#[cfg(test)]
mod fuzz;

#[cfg(test)]
mod tests {
    use super::*;

    fn collect(pieces: &[&[u8]]) -> Vec<Vec<u8>> {
        let mut lines = Lines::new();
        let mut found = Vec::new();
        for piece in pieces {
            lines.feed(piece, |line| found.push(line.to_vec()));
        }
        lines.finish(|line| found.push(line.to_vec()));
        found
    }

    #[test]
    fn a_line_cut_in_two_pieces_is_one_line() {
        assert_eq!(collect(&[b"{\"a\":", b"1}\n"]), [b"{\"a\":1}".to_vec()]);
    }

    #[test]
    fn a_last_line_with_no_break_comes_at_the_end() {
        assert_eq!(collect(&[b"one\ntwo"]), [b"one".to_vec(), b"two".to_vec()]);
    }

    #[test]
    fn empty_lines_and_carriage_returns_are_dropped() {
        assert_eq!(collect(&[b"\n\r\none\r\n\n"]), [b"one".to_vec()]);
    }
}
