//! Finds the name a tree-sitter grammar goes by inside its wasm, which is not always what a
//! language is called: tree-sitter looks a grammar up by the `tree_sitter_<name>` function it
//! exports, and one grammar can serve several languages.

/// The prefix of the function a grammar exports, and of the ones of its scanner.
const PREFIX: &str = "tree_sitter_";

/// The id of the section of a wasm module that lists what it exports.
const EXPORT_SECTION: u8 = 7;

/// Returns `<name>` of the `tree_sitter_<name>` function the wasm in `wasm` exports, none when it
/// exports none or isn't a wasm module. A grammar with an external scanner also exports
/// `tree_sitter_<name>_external_scanner_*`, so the shortest one is the grammar's own.
pub(super) fn grammar_name(wasm: &[u8]) -> Option<&str> {
    let mut reader = Reader(wasm.strip_prefix(b"\0asm\x01\0\0\0")?);
    while !reader.0.is_empty() {
        let id = reader.byte()?;
        let size = reader.leb()?;
        let mut section = Reader(reader.take(size)?);
        if id == EXPORT_SECTION {
            return shortest_grammar(&mut section);
        }
    }
    None
}

/// The shortest export of the section `exports` that is named like a grammar, without the prefix.
fn shortest_grammar<'a>(exports: &mut Reader<'a>) -> Option<&'a str> {
    let mut shortest: Option<&str> = None;
    for _ in 0..exports.leb()? {
        let length = exports.leb()?;
        let name = str::from_utf8(exports.take(length)?).ok()?;
        // The kind of export and its index, which say nothing about the name
        exports.byte()?;
        exports.leb()?;
        let Some(name) = name.strip_prefix(PREFIX) else {
            continue;
        };
        if shortest.is_none_or(|known| name.len() < known.len()) {
            shortest = Some(name);
        }
    }
    shortest.filter(|name| !name.is_empty())
}

/// Reads the pieces of a wasm module one after another.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn byte(&mut self) -> Option<u8> {
        let (&first, rest) = self.0.split_first()?;
        self.0 = rest;
        Some(first)
    }

    /// The next `length` bytes.
    fn take(&mut self, length: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(length)?;
        self.0 = rest;
        Some(taken)
    }

    /// An unsigned number in LEB128, the way wasm writes sizes and counts.
    fn leb(&mut self) -> Option<usize> {
        let mut value = 0_usize;
        let mut shift = 0_u32;
        loop {
            let byte = self.byte()?;
            value |= usize::from(byte & 0x7f).checked_shl(shift)?;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_grammar;

    /// A module with an export section that lists `names`, each a function.
    fn module(names: &[&str]) -> Vec<u8> {
        let mut section = vec![u8::try_from(names.len()).unwrap()];
        for name in names {
            section.push(u8::try_from(name.len()).unwrap());
            section.extend_from_slice(name.as_bytes());
            section.extend_from_slice(&[0, 0]);
        }
        let mut wasm = b"\0asm\x01\0\0\0".to_vec();
        // A custom section first, which is skipped
        wasm.extend_from_slice(&[0, 3, b'a', b'b', b'c']);
        wasm.push(EXPORT_SECTION);
        wasm.push(u8::try_from(section.len()).unwrap());
        wasm.extend_from_slice(&section);
        wasm
    }

    #[test]
    fn the_grammar_is_the_shortest_function_named_like_one() {
        let wasm = module(&[
            "memory",
            "tree_sitter_rust_external_scanner_create",
            "tree_sitter_rust",
            "tree_sitter_rust_external_scanner_scan",
        ]);

        assert_eq!(grammar_name(&wasm), Some("rust"));
    }

    #[test]
    fn a_module_that_exports_no_grammar_or_is_not_a_module_has_no_name() {
        assert_eq!(grammar_name(&module(&["memory", "run"])), None);
        assert_eq!(grammar_name(b"not wasm"), None);
        assert_eq!(grammar_name(b"\0asm\x01\0\0\0\x07\x7f"), None, "cut off");
        assert_eq!(
            grammar_name(&module(&["tree_sitter_"])),
            None,
            "no name after it"
        );
    }

    #[test]
    fn the_rust_grammar_that_is_built_says_rust() {
        let (wasm, _) = test_grammar::rust_grammar().expect("the grammar of the tests is built");

        assert_eq!(grammar_name(&wasm), Some("rust"));
    }
}
