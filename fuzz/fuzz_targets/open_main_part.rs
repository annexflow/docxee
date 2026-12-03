//! Arbitrary bytes as the main part of the Word-style fixture, whose other parts, the
//! styles that hide text among them, stay valid: the input reaches the index, hidden text,
//! namespaces and the paragraph trees of edits rather than stopping at the archive. The
//! checks and edits are those of `open_bytes`.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|main: &[u8]| {
    docxee_fuzz::open_and_edit(&docxee_fuzz::word_like_with_main(main));
});
