//! Archives whose directory two ZIP readers could read differently, or that would make the
//! ZIP reader parse more than the limits allow.

use docxee::{Document, Limits, OpenError};

use crate::archive::{Ending, Entry, docx_parts, zip_with};
use crate::{alone, bounded, document, open_bounded};

const SHOWN: &[u8] = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>shown</w:t></w:r></w:p></w:body></w:document>"#;
const HIDDEN: &[u8] = br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>hidden</w:t></w:r></w:p></w:body></w:document>"#;

/// A minimal DOCX with a second main part of the same name after the first.
fn with_repeated_main() -> Vec<Entry> {
    let mut entries = docx_parts(document(SHOWN));
    entries.push(Entry::stored("word/document.xml", HIDDEN));
    entries
}

/// The ZIP reader keys entries by name, so of two with one name only one is seen; which
/// one is up to the reader. The repeat is found however the archive ends: with bytes after
/// the end record, with a comment, or with a ZIP64 end record, none of which a count taken
/// from a plain end record at the very end of the file sees.
#[test]
fn a_repeated_name_is_refused_however_the_archive_ends() {
    let _alone = alone();
    let endings = [
        (
            "a byte after the end record",
            Ending {
                trailing: b"\0",
                ..Ending::default()
            },
        ),
        (
            "a comment",
            Ending {
                comment: b"comment",
                ..Ending::default()
            },
        ),
        (
            "a ZIP64 end record",
            Ending {
                zip64: true,
                ..Ending::default()
            },
        ),
    ];
    for (case, ending) in endings {
        let honest = zip_with(&docx_parts(document(SHOWN)), &ending);
        let opened = open_bounded(&honest).unwrap_or_else(|error| panic!("{case}: {error}"));
        assert_eq!(opened.text(), "shown", "{case}");

        let error = open_bounded(&zip_with(&with_repeated_main(), &ending)).expect_err(case);
        assert!(
            matches!(
                error,
                OpenError::DuplicateEntries {
                    listed: 4,
                    distinct: 3,
                    ..
                }
            ),
            "{case}: {error:?}"
        );
    }
}

/// An end record that declares fewer entries than the directory holds: the ZIP reader
/// stops at the declared count, and a reader that walks the directory to its end sees the
/// entries after it, here a second main part.
#[test]
fn directory_records_past_the_declared_count_are_refused() {
    let _alone = alone();
    let ending = Ending {
        declared: Some(3),
        ..Ending::default()
    };
    let error = open_bounded(&zip_with(&with_repeated_main(), &ending)).expect_err("refused");
    assert!(
        matches!(
            error,
            OpenError::DuplicateEntries {
                listed: 4,
                distinct: 3,
                ..
            }
        ),
        "{error:?}"
    );
}

/// The entry count of an archive that ends in a ZIP64 record is read from that record
/// before the ZIP reader parses the directory, which takes a few hundred bytes for each
/// entry: twenty thousand entries took several megabytes before they were counted.
#[test]
fn too_many_entries_behind_a_zip64_end_record_are_refused_before_they_are_parsed() {
    let _alone = alone();
    let mut entries = docx_parts(document(SHOWN));
    for index in 0..20_000 {
        entries.push(Entry::stored(&format!("customXml/item{index}.xml"), b""));
    }
    let bytes = zip_with(
        &entries,
        &Ending {
            zip64: true,
            ..Ending::default()
        },
    );
    drop(entries);
    let error = bounded(1 << 20, move || Document::open(bytes)).expect_err("refused");
    assert!(
        matches!(error, OpenError::TooManyParts { count: 20_003, limit, .. } if limit == Limits::DEFAULT_MAX_PARTS),
        "{error:?}"
    );
}
