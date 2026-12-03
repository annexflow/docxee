//! Arbitrary bytes opened as a document. When they open, every reading of the document
//! agrees, the saved document opens again and reads the same, and so does it after each
//! of a few edits of its first paragraphs; an edit that is refused changes nothing.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| docxee_fuzz::open_and_edit(bytes));
