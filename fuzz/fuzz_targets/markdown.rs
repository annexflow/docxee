//! Arbitrary text written as a new document from Markdown. When it is written, every
//! reading of the document agrees, and the saved document opens again and reads the same.

#![no_main]

use docxee::Document;
use docxee_fuzz::{Reading, check_saved, limits};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|markdown: &str| {
    if let Ok(document) = Document::from_markdown_with_limits(markdown, &limits()) {
        let reading = Reading::of(&document);
        check_saved(&document, &reading);
    }
});
