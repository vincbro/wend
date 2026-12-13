//! The `Content-Length` framing a language server and its client talk in.

use std::io::{self, BufRead, Read};

use az::SaturatingAs;
use serde_json::Value;

/// The longest message that is read. A header that says more is junk, and reading it would
/// take that much memory.
const MESSAGE_LIMIT: usize = 256 << 20;

/// The longest header line that is read, so output with no line breaks is not collected.
const LINE_LIMIT: u64 = 8 << 10;

const LENGTH: &str = "Content-Length:";

/// The bytes that send `message`.
pub(super) fn frame(message: &Value) -> Vec<u8> {
    let body = message.to_string();
    format!("{LENGTH} {}\r\n\r\n{body}", body.len()).into_bytes()
}

/// Reads the next message, or none when the output ends. Whatever else a server prints is
/// skipped: lines that aren't a header, also when one runs into the header after it, and a
/// body that isn't JSON.
pub(super) fn read(reader: &mut impl BufRead) -> io::Result<Option<Value>> {
    let mut line = Vec::new();
    let mut length = None;
    loop {
        line.clear();
        if reader
            .by_ref()
            .take(LINE_LIMIT)
            .read_until(b'\n', &mut line)?
            == 0
        {
            return Ok(None);
        }
        if let Some(said) = content_length(&line) {
            length = Some(said);
            continue;
        }
        // The empty line ends the headers, and is junk when none said a length
        if !line.trim_ascii().is_empty() {
            continue;
        }
        let Some(length) = length.take().filter(|length| *length <= MESSAGE_LIMIT) else {
            continue;
        };
        // Read incrementally with a bounded initial capacity so a bogus huge header followed by
        // EOF cannot spike memory by 256 MiB
        let mut body = Vec::with_capacity(length.min(64 << 10));
        let read = reader
            .by_ref()
            .take(length.saturating_as::<u64>())
            .read_to_end(&mut body)?;
        if read < length {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "message ended before Content-Length bytes",
            ));
        }
        if let Ok(message) = serde_json::from_slice(&body) {
            return Ok(Some(message));
        }
    }
}

/// The length that `line` says, if it has a `Content-Length` header in it (ASCII case-insensitive).
fn content_length(line: &[u8]) -> Option<usize> {
    let needle = LENGTH.as_bytes();
    let at = line
        .windows(needle.len())
        .rposition(|window| window.eq_ignore_ascii_case(needle))?;
    let said = str::from_utf8(&line[at + needle.len()..]).ok()?;
    said.trim().parse().ok()
}

#[cfg(test)]
mod tests {
    use proptest::{collection, prelude::*, sample};
    use serde_json::json;

    use super::*;

    fn all(mut bytes: &[u8]) -> Vec<Value> {
        let mut messages = vec![];
        while let Ok(Some(message)) = read(&mut bytes) {
            messages.push(message);
        }
        messages
    }

    #[test]
    fn what_is_framed_is_read_back() {
        let mut bytes = frame(&json!({"a": "é\r\n\r\n"}));
        bytes.extend(frame(&json!(2)));

        assert_eq!(all(&bytes), [json!({"a": "é\r\n\r\n"}), json!(2)]);
    }

    #[test]
    fn stray_output_between_and_before_the_messages_is_skipped() {
        let mut bytes = b"warning: something\n\n".to_vec();
        bytes.extend(frame(&json!(1)));
        bytes.extend(b"no line break after this");
        bytes.extend(frame(&json!(2)));

        assert_eq!(all(&bytes), [json!(1), json!(2)]);
    }

    #[test]
    fn other_headers_are_allowed_and_a_body_that_is_not_json_is_skipped() {
        let mut bytes = b"Content-Length: 3\r\nContent-Type: x\r\n\r\nno!".to_vec();
        bytes.extend(frame(&json!(1)));

        assert_eq!(all(&bytes), [json!(1)]);
    }

    #[test]
    fn a_cut_message_or_an_absurd_length_ends_without_a_message() {
        assert_eq!(all(b"Content-Length: 9\r\n\r\n12"), Vec::<Value>::new());
        assert_eq!(
            all(b"Content-Length: 99999999999\r\n\r\n12"),
            Vec::<Value>::new()
        );
    }

    #[test]
    fn lowercase_content_length_header_is_accepted() {
        assert_eq!(all(b"content-length: 1\r\n\r\n2"), [json!(2)]);
    }

    proptest! {
        #[test]
        fn framing_round_trips_and_arbitrary_bytes_never_panic(
            payloads in collection::vec(".*", 0..6),
            noise in collection::vec(
                prop_oneof![
                    any::<u8>(),
                    sample::select(b"Content-Length: 0123456789\r\n{}".to_vec()),
                ],
                0..256,
            ),
        ) {
            let expected: Vec<Value> = payloads.into_iter().map(Value::String).collect();
            let mut wire = Vec::new();
            for value in &expected {
                wire.extend(frame(value));
            }
            prop_assert_eq!(all(&wire), expected);

            // Arbitrary malformed input must terminate without panicking
            drop(all(&noise));
        }
    }
}
