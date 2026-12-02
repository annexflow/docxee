//! What survives opening, editing and saving.

use std::io::Cursor;

use docxee::{Address, BlockKind, Document};

use crate::compare::{self, Status};
use crate::fixture;

#[test]
fn saving_without_edits_copies_every_entry_without_recompression() {
    for (name, bytes) in fixture::all() {
        let document =
            Document::open(bytes.as_slice()).unwrap_or_else(|error| panic!("{name}: {error}"));
        let saved = document.save().expect("saves");
        assert_eq!(
            compare::raw_entries(&saved),
            compare::raw_entries(&bytes),
            "{name}"
        );
    }
}

/// Every paragraph goes through the tree and the serializer once: replacing a character
/// of its own with itself must give the same XML, part for part. On the fixtures that is
/// every paragraph with text, among them `p9` of the Word-like fixture with its alternate
/// content, drawings and references in attribute values.
#[test]
fn rewriting_every_paragraph_keeps_every_element_attribute_declaration_and_text() {
    let documents = fixture::bundled()
        .into_iter()
        .map(|document| (document, true));
    let corpus = fixture::corpus()
        .into_iter()
        .map(|document| (document, false));
    for ((name, bytes), bundled) in documents.chain(corpus) {
        let mut document =
            Document::open(bytes.as_slice()).unwrap_or_else(|error| panic!("{name}: {error}"));
        let paragraphs: Vec<(Address, String)> = document
            .blocks()
            .filter(|block| block.kind() == BlockKind::Paragraph)
            .map(|block| (block.address().clone(), block.text().into_owned()))
            .filter(|(_, text)| !text.trim().is_empty())
            .collect();
        let mut skipped = Vec::new();
        for (address, text) in &paragraphs {
            let Some(character) = unique_character(text) else {
                skipped.push(format!("{address}: no character of its own"));
                continue;
            };
            match document.replace_text(address, &character, &character) {
                Ok(()) => {}
                // An edit in alternate content is refused wherever it lies.
                Err(error) if error.code() == "cuts_alternate_content" => {
                    skipped.push(format!("{address}: {error}"));
                }
                Err(error) => panic!("{name}: {address}: {error}"),
            }
        }
        assert!(!bundled || skipped.is_empty(), "{name}: {skipped:?}");
        assert!(document.is_edited(), "{name}");
        let saved = document.save().expect("saves");
        let main = document.main_part_name().to_owned();
        for (part, status) in compare::compare(&bytes, &saved) {
            if part == main {
                assert!(
                    matches!(status, Status::XmlEqual | Status::Same),
                    "{name}: {part}: {status:?}"
                );
            } else {
                assert_eq!(status, Status::Same, "{name}: {part}");
            }
        }
    }
}

#[test]
fn an_edit_rewrites_the_main_part_and_copies_every_other_entry_as_it_was() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .replace_text(&address("p2"), "15 days", "30 days")
        .expect("replaces");
    let saved = document.save().expect("saves");

    let before = compare::raw_entries(&bytes);
    let after = compare::raw_entries(&saved);
    assert!(
        before.iter().all(|entry| entry.extra.is_some()),
        "the fixture's entries carry extra fields to keep"
    );
    assert_eq!(
        before.iter().map(|entry| &entry.name).collect::<Vec<_>>(),
        after.iter().map(|entry| &entry.name).collect::<Vec<_>>(),
        "entries keep their order"
    );
    for (before, after) in before.iter().zip(&after) {
        if before.name == "word/document.xml" {
            assert_ne!(
                after.compressed, before.compressed,
                "the edited part is written anew"
            );
            assert_eq!(after.modified, before.modified, "it keeps its time");
        } else {
            assert_eq!(after, before, "{} is copied as it was", before.name);
        }
    }

    let reopened = Document::open(saved.as_slice()).expect("the edited package opens");
    assert_eq!(
        reopened.block_text(&address("p2")).as_deref(),
        Some("Delivery is due within 30 days of signing.")
    );
}

/// The archive comment belongs to the archive, and a save keeps it, with and without edits.
#[test]
fn saving_keeps_the_archive_comment() {
    let comment = b"Prepared for review";
    let bytes = with_comment(fixture::word_like(), comment);
    let comment_of = |bytes: &[u8]| {
        zip::ZipArchive::new(Cursor::new(bytes))
            .expect("a saved package is an archive")
            .comment()
            .to_vec()
    };
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    assert_eq!(comment_of(&document.save().expect("saves")), comment);
    document
        .replace_text(&address("p2"), "15 days", "30 days")
        .expect("replaces");
    assert_eq!(comment_of(&document.save().expect("saves")), comment);
}

/// `bytes` with `comment` as the archive comment. The fixture archive has none, so it ends
/// in a plain end record whose last two bytes are the comment length.
fn with_comment(mut bytes: Vec<u8>, comment: &[u8]) -> Vec<u8> {
    let end = bytes.len();
    assert_eq!(
        bytes[end - 22..end - 18],
        [0x50, 0x4b, 0x05, 0x06],
        "the fixture archive ends in an end record without a comment"
    );
    let length = u16::try_from(comment.len()).expect("a short comment");
    bytes[end - 2..].copy_from_slice(&length.to_le_bytes());
    bytes.extend_from_slice(comment);
    bytes
}

/// A non-whitespace character that occurs once in `text`: replacing it with itself
/// touches a single text element.
fn unique_character(text: &str) -> Option<String> {
    text.chars()
        .find(|&c| !c.is_whitespace() && text.matches(c).count() == 1)
        .map(String::from)
}

fn address(text: &str) -> Address {
    text.parse().expect("a valid address")
}

#[test]
fn an_edit_leaves_every_byte_outside_the_edited_paragraph_as_it_was() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .replace_text(&address("p2"), "15 days", "30 days")
        .expect("replaces");
    let saved = document.save().expect("saves");

    let before = String::from_utf8(
        compare::parts(&bytes)
            .remove("word/document.xml")
            .expect("main"),
    )
    .expect("UTF-8");
    let after = String::from_utf8(
        compare::parts(&saved)
            .remove("word/document.xml")
            .expect("main"),
    )
    .expect("UTF-8");
    let start = before
        .find(r#"<w:p w14:paraId="1A2B3C02""#)
        .expect("p2 starts");
    let end = start + before[start..].find("</w:p>").expect("p2 ends") + "</w:p>".len();
    let tail = before.len() - end;
    assert_eq!(after[..start], before[..start]);
    assert_eq!(after[after.len() - tail..], before[end..]);
    assert_eq!(
        &after[start..after.len() - tail],
        before[start..end].replace("15 days", "30 days")
    );
}
