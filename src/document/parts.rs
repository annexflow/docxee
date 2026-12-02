//! Parts other than the main part, edited whole: styles, relationships, content types and
//! media are small enough to hold. See ADR 0004.

use std::borrow::Cow;
use std::collections::BTreeMap;

use super::Document;
use super::edit::{Journal, Overwritten};
use crate::{EditError, ReadError};

impl Document {
    /// The current bytes of a part other than the main part: as an edit left them, or as
    /// the package holds them.
    ///
    /// The name is matched ignoring ASCII case and may start with `/`. The main part is
    /// refused, since it is never held whole, and so is a part the package lacks or one
    /// that does not decompress.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "foundation for edits of other parts")
    )]
    pub(super) fn part(&self, name: &str) -> Result<Cow<'_, [u8]>, EditError> {
        let name = self.part_name(name)?;
        if let Some(bytes) = self.parts.get(name) {
            return Ok(Cow::Borrowed(bytes));
        }
        self.package
            .read_part(name)
            .map(Cow::Owned)
            .map_err(|error| EditError::UnusablePart {
                name: name.to_owned(),
                message: match error {
                    ReadError::MissingPart { .. } => "the package has no such part".to_owned(),
                    ReadError::CorruptPart { error, .. } => {
                        format!("it does not decompress: {error}")
                    }
                },
            })
    }

    /// Replaces the bytes of a part other than the main part, or adds a part the package
    /// lacks, recording in `journal` what it overwrote.
    ///
    /// The name is matched ignoring ASCII case and may start with `/`; a new part's name
    /// must be a valid part name, which the edit that adds the part makes. The main part
    /// is refused, and so are bytes that would make the package break the limits it was
    /// opened with. The main part counts at its original size: paragraph edits do not
    /// check the limits.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "foundation for edits of other parts")
    )]
    pub(super) fn set_part(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let name = self.part_name(name)?.to_owned();
        let limits = &self.limits;
        let size = bytes.len() as u64;
        let refused = |message: String| EditError::UnusablePart {
            name: name.clone(),
            message,
        };
        if size > limits.max_part_bytes() {
            return Err(refused(format!(
                "{size} bytes would exceed the limit of {} for a part",
                limits.max_part_bytes()
            )));
        }
        // Sizes of the parts edits hold once this one is set; every other part counts at
        // the size the archive declares.
        let mut held: BTreeMap<&str, u64> = self
            .parts
            .iter()
            .map(|(part, bytes)| (part.as_str(), bytes.len() as u64))
            .collect();
        held.insert(&name, size);
        let original = |part: &str| self.package.declared_size(part);
        let added = held.keys().filter(|part| original(part).is_none()).count();
        let count = self.package.entry_count() + added;
        if count > limits.max_parts() {
            return Err(refused(format!(
                "the package would have {count} parts, more than the limit of {}",
                limits.max_parts()
            )));
        }
        let total = held
            .iter()
            .fold(self.package.declared_total(), |total, (part, held)| {
                total
                    .saturating_sub(original(part).unwrap_or(0))
                    .saturating_add(*held)
            });
        if total > limits.max_total_bytes() {
            return Err(refused(format!(
                "the parts would hold {total} bytes, more than the limit of {}",
                limits.max_total_bytes()
            )));
        }
        let previous = self.parts.insert(name.clone(), bytes);
        journal.push(Overwritten::Part {
            name,
            bytes: previous,
        });
        Ok(())
    }

    /// The name a part is kept under: the archive's spelling, then an added part's, then
    /// the name as given, without a leading `/`. The main part is refused.
    #[cfg_attr(
        not(test),
        expect(dead_code, reason = "foundation for edits of other parts")
    )]
    fn part_name<'a>(&'a self, name: &'a str) -> Result<&'a str, EditError> {
        let name = name.trim_start_matches('/');
        let kept = self.package.canonical_name(name).unwrap_or_else(|| {
            self.parts
                .keys()
                .find(|added| added.eq_ignore_ascii_case(name))
                .map_or(name, String::as_str)
        });
        if kept == self.main {
            return Err(EditError::UnusablePart {
                name: kept.to_owned(),
                message: "it is the main part, which is edited by paragraph and never whole"
                    .to_owned(),
            });
        }
        Ok(kept)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Limits, Package};

    const REPORT: &[u8] = include_bytes!("../../tests/fixtures/textutil/report-en.docx");

    /// A batch that edits a paragraph, replaces a part and adds one, then is undone: what
    /// the batch reads back and saves in between, and that undoing brings back the
    /// document as it was opened.
    #[test]
    fn part_edits_are_read_back_saved_and_undone() {
        let mut document = Document::open(REPORT).expect("opens");
        let original_app = document
            .part("docProps/app.xml")
            .expect("reads")
            .into_owned();
        let p1 = "p1".parse().expect("an address");
        let mut journal = Journal::new();
        document
            .replace_recorded(&p1, "Quarterly", "Annual", &mut journal)
            .expect("replaces");
        for (name, bytes) in [
            ("/DOCPROPS/App.xml", "<app/>"),
            ("word/media/image1.png", "first"),
            ("word/MEDIA/image1.png", "second"),
        ] {
            document
                .set_part(name, bytes.into(), &mut journal)
                .expect("sets");
        }
        assert_eq!(
            &*document.part("docProps/app.xml").expect("reads"),
            b"<app/>"
        );
        assert_eq!(
            &*document.part("word/media/image1.png").expect("reads"),
            b"second"
        );

        let saved = Package::open(document.save().expect("saves")).expect("reopens");
        let names: Vec<&str> = saved.part_names().collect();
        let originals: Vec<&str> = document.package().part_names().collect();
        assert_eq!(names[..originals.len()], originals);
        assert_eq!(names[originals.len()..], ["word/media/image1.png"]);
        assert_eq!(
            saved.read_part("docProps/app.xml").expect("reads"),
            b"<app/>"
        );
        assert_eq!(
            saved.read_part("word/media/image1.png").expect("reads"),
            b"second"
        );
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(reopened.block_text(&p1).as_deref(), Some("Annual report"));

        document.undo(journal);
        assert!(!document.is_edited());
        assert_eq!(
            &*document.part("docProps/app.xml").expect("reads"),
            original_app
        );
        assert!(matches!(
            document.part("word/media/image1.png"),
            Err(EditError::UnusablePart { .. })
        ));
        assert_eq!(
            document.block_text(&p1).as_deref(),
            Some("Quarterly report")
        );
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }

    #[test]
    fn the_main_part_is_never_read_or_written_whole() {
        let mut document = Document::open(REPORT).expect("opens");
        let mut journal = Journal::new();
        for name in ["word/document.xml", "/WORD/Document.xml"] {
            assert!(matches!(
                document.part(name),
                Err(EditError::UnusablePart { .. })
            ));
            assert!(matches!(
                document.set_part(name, Vec::new(), &mut journal),
                Err(EditError::UnusablePart { .. })
            ));
        }
        assert!(journal.is_empty());
        assert!(!document.is_edited());
    }

    /// The fixture has eight parts of 16,077 bytes, the largest 9,111. Part edits keep
    /// the package within the limits it was opened with, so the saved file opens again:
    /// a replaced part counts at its new size, an added part once however often it is set.
    #[test]
    fn part_edits_keep_the_package_within_its_limits() {
        let limits = Limits::default()
            .with_max_parts(9)
            .with_max_part_bytes(10_000)
            .with_max_total_bytes(16_177);
        let mut document = Document::open_with_limits(REPORT, &limits).expect("opens");
        let mut journal = Journal::new();
        let mut set = |document: &mut Document, name: &str, size: usize| {
            document
                .set_part(name, vec![b'x'; size], &mut journal)
                .map_err(|error| error.to_string())
        };
        let refused = |result: Result<(), String>, why: &str| {
            let message = result.expect_err("refused");
            assert!(message.contains(why), "{message}");
        };
        refused(set(&mut document, "word/media/a.png", 10_001), "for a part");
        set(&mut document, "word/media/a.png", 50).expect("a ninth part");
        refused(
            set(&mut document, "word/media/b.png", 1),
            "10 parts, more than the limit of 9",
        );
        set(&mut document, "word/media/A.png", 100).expect("the same ninth part");
        refused(set(&mut document, "word/media/a.png", 101), "16178 bytes");
        set(&mut document, "docProps/app.xml", 0).expect("a smaller part");
        set(&mut document, "word/media/a.png", 343).expect("up to the limit");

        let saved = document.save().expect("saves");
        Document::open_with_limits(saved, &limits).expect("opens again within the limits");
    }
}
