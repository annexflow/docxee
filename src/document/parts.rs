//! Parts other than the main part, edited whole: styles, relationships, content types and
//! media are small enough to hold. See ADR 0004.

use std::borrow::Cow;

use super::Document;
use super::edit::{Journal, Overwritten};
use crate::{EditError, ReadError};

impl Document {
    /// The current bytes of a part other than the main part: as an edit left them, or as
    /// the package holds them.
    ///
    /// The name is matched ignoring ASCII case and may start with `/`. The main part is
    /// refused, since it is never held whole, and so is a part the package lacks or an edit
    /// removed, or one that does not decompress.
    pub(super) fn part(&self, name: &str) -> Result<Cow<'_, [u8]>, EditError> {
        let name = self.part_name(name)?;
        match self.parts.get(name) {
            Some(Some(bytes)) => return Ok(Cow::Borrowed(bytes)),
            Some(None) => {
                return Err(EditError::UnusablePart {
                    name: name.to_owned(),
                    message: "an earlier edit removed it".to_owned(),
                });
            }
            None => {}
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

    /// Whether the document has a part of this name now: the package has it and no edit
    /// removed it, or an edit added it. The name is matched as [`Document::part`] matches it.
    pub(super) fn has_part(&self, name: &str) -> bool {
        let name = self.kept_name(name);
        match self.parts.get(name) {
            Some(held) => held.is_some(),
            None => self.package.canonical_name(name).is_some(),
        }
    }

    /// Names of the parts the document has now: the package's in archive order without
    /// those an edit removed, then those edits added.
    pub(super) fn part_names_now(&self) -> Vec<&str> {
        let removed = |name: &str| matches!(self.parts.get(name), Some(None));
        let mut names: Vec<&str> = self
            .package
            .part_names()
            .filter(|name| !removed(name))
            .collect();
        names.extend(
            self.parts
                .iter()
                .filter(|(name, held)| {
                    held.is_some() && self.package.canonical_name(name).is_none()
                })
                .map(|(name, _)| name.as_str()),
        );
        names
    }

    /// Replaces the bytes of a part other than the main part, or adds a part the package
    /// lacks, recording in `journal` what it overwrote.
    ///
    /// The name is matched ignoring ASCII case and may start with `/`; a new part's name
    /// must be a valid part name, which the edit that adds the part makes. The main part
    /// is refused, and so are bytes that would make the package break the limits it was
    /// opened with.
    pub(super) fn set_part(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let name = self.part_name(name)?.to_owned();
        let size = bytes.len() as u64;
        let total = self.total_size(self.main_size, Some((&name, size)));
        self.check_size(&name, size, total)?;
        // The count once this part is there: every part edits hold counts as they hold
        // it, every other part as the archive has it.
        let declared = self.package.declared_size(&name);
        let mut held = self.held;
        if let Some(now) = self.parts.get(&name) {
            held.subtract(Held::of(declared, now.as_deref()));
        }
        held.add(Held::of(declared, Some(&bytes)));
        let count = self.package.entry_count() + held.added - held.removed;
        if count > self.limits.max_parts() {
            return Err(EditError::UnusablePart {
                name,
                message: format!(
                    "the package would have {count} parts, more than the limit of {}",
                    self.limits.max_parts()
                ),
            });
        }
        let previous = self.hold(name.clone(), Some(bytes));
        journal.forget(&name);
        journal.push(Overwritten::Part {
            name,
            held: previous,
        });
        Ok(())
    }

    /// Sum of the part sizes once the main part has `main_size` bytes and part `set`, if
    /// given, holds that many: an edited part counts at its edited size, a removed one at
    /// nothing, every other part at the size the archive declares.
    pub(super) fn total_size(&self, main_size: u64, set: Option<(&str, u64)>) -> u64 {
        let declared = |part: &str| i128::from(self.package.declared_size(part).unwrap_or(0));
        let mut total = i128::from(self.package.declared_total()) + self.held.growth
            - declared(&self.main)
            + i128::from(main_size);
        if let Some((name, size)) = set {
            let now = match self.parts.get(name) {
                Some(held) => held.as_ref().map_or(0, |bytes| bytes.len() as i128),
                None => declared(name),
            };
            total += i128::from(size) - now;
        }
        u64::try_from(total.max(0)).unwrap_or(u64::MAX)
    }

    /// Holds `held` for part `name`, its bytes or `None` for a removed part, keeping the
    /// sums of [`Held`], and returns what was held before, as
    /// [`BTreeMap::insert`](std::collections::BTreeMap::insert) does.
    pub(super) fn hold(&mut self, name: String, held: Option<Vec<u8>>) -> Option<Option<Vec<u8>>> {
        let declared = self.package.declared_size(&name);
        self.held.add(Held::of(declared, held.as_deref()));
        if declared.is_none() && !self.parts.contains_key(&name) {
            self.added_names
                .insert(name.to_ascii_lowercase(), name.clone());
        }
        let previous = self.parts.insert(name, held);
        if let Some(previous) = &previous {
            self.held.subtract(Held::of(declared, previous.as_deref()));
        }
        previous
    }

    /// Holds nothing for part `name` any more, which then counts as the archive has it,
    /// keeping the sums of [`Held`], and returns what was held, as
    /// [`BTreeMap::remove`](std::collections::BTreeMap::remove) does.
    pub(super) fn unhold(&mut self, name: &str) -> Option<Option<Vec<u8>>> {
        let previous = self.parts.remove(name);
        if let Some(previous) = &previous {
            let declared = self.package.declared_size(name);
            self.held.subtract(Held::of(declared, previous.as_deref()));
            if declared.is_none() {
                self.added_names.remove(&name.to_ascii_lowercase());
            }
        }
        previous
    }

    /// Splices into the bytes held for part `name` with `splice`, keeping the sums of
    /// [`Held`]. The part must be held.
    pub(super) fn splice_held<T>(
        &mut self,
        name: &str,
        splice: impl FnOnce(&mut Vec<u8>) -> T,
    ) -> T {
        let bytes = self
            .parts
            .get_mut(name)
            .and_then(Option::as_mut)
            .expect("a part spliced into is held");
        let before = bytes.len();
        let result = splice(bytes);
        self.held.growth += bytes.len() as i128 - before as i128;
        result
    }

    /// Refuses an edit that would leave part `name` with `size` bytes and the package with
    /// `total`, when either breaks the limits the document was opened with.
    pub(super) fn check_size(&self, name: &str, size: u64, total: u64) -> Result<(), EditError> {
        let limits = &self.limits;
        let message = if size > limits.max_part_bytes() {
            format!(
                "the edit would make it {size} bytes, more than the limit of {} for a part",
                limits.max_part_bytes()
            )
        } else if total > limits.max_total_bytes() {
            format!(
                "the parts would hold {total} bytes, more than the limit of {}",
                limits.max_total_bytes()
            )
        } else {
            return Ok(());
        };
        Err(EditError::UnusablePart {
            name: name.to_owned(),
            message,
        })
    }

    /// Removes a part other than the main part, recording in `journal` what it
    /// overwrote. Saving then leaves the part out of the archive.
    ///
    /// The name is matched as [`Document::set_part`] matches it. The main part is refused,
    /// and so is a part the document does not have now.
    pub(super) fn remove_part(
        &mut self,
        name: &str,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let name = self.part_name(name)?.to_owned();
        if !self.has_part(&name) {
            return Err(EditError::UnusablePart {
                name,
                message: "the document has no such part to remove".to_owned(),
            });
        }
        let previous = self.hold(name.clone(), None);
        journal.forget(&name);
        journal.push(Overwritten::Part {
            name,
            held: previous,
        });
        Ok(())
    }

    /// The name a part is kept under, as [`Document::kept_name`] gives it. The main part is
    /// refused.
    fn part_name<'a>(&'a self, name: &'a str) -> Result<&'a str, EditError> {
        let kept = self.kept_name(name);
        if kept == self.main {
            return Err(EditError::UnusablePart {
                name: kept.to_owned(),
                message: "it is the main part, which is edited by paragraph and never whole"
                    .to_owned(),
            });
        }
        Ok(kept)
    }

    /// The name a part is kept under: the archive's spelling, then an added part's, then
    /// the name as given, without a leading `/`.
    pub(super) fn kept_name<'a>(&'a self, name: &'a str) -> &'a str {
        let name = name.trim_start_matches('/');
        self.package.canonical_name(name).unwrap_or_else(|| {
            self.added_names
                .get(&name.to_ascii_lowercase())
                .map_or(name, String::as_str)
        })
    }
}

/// What the parts that edits hold change of the archive's totals, summed as they change, so
/// that an edit checks the limits without going over every part held.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Held {
    /// The bytes held, a removed part holding none, less what the archive declares for
    /// the parts it has among them.
    growth: i128,
    /// Parts held that the archive lacks.
    added: usize,
    /// Parts of the archive that edits removed.
    removed: usize,
}

impl Held {
    /// What one part adds to the sums: one the archive declares `declared` bytes for, or
    /// lacks, held as `held`, its bytes or `None` when it is removed.
    fn of(declared: Option<u64>, held: Option<&[u8]>) -> Self {
        Self {
            growth: held.map_or(0, |bytes| bytes.len() as i128) - i128::from(declared.unwrap_or(0)),
            added: usize::from(held.is_some() && declared.is_none()),
            removed: usize::from(held.is_none() && declared.is_some()),
        }
    }

    fn add(&mut self, part: Self) {
        self.growth += part.growth;
        self.added += part.added;
        self.removed += part.removed;
    }

    fn subtract(&mut self, part: Self) {
        self.growth -= part.growth;
        self.added -= part.added;
        self.removed -= part.removed;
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

    /// A removed part reads as gone and is left out of the saved archive, an added part
    /// removed again is not written at all, and a removed part frees its place under the
    /// limit on parts. Undoing brings every part back as it was.
    #[test]
    fn a_removed_part_is_left_out_until_undone() {
        let limits = Limits::default().with_max_parts(8);
        let mut document = Document::open_with_limits(REPORT, &limits).expect("opens");
        let mut journal = Journal::new();
        assert!(
            document
                .set_part("word/media/a.png", b"a".to_vec(), &mut journal)
                .is_err()
        );
        document
            .remove_part("/DOCPROPS/Meta.xml", &mut journal)
            .expect("removes");
        document
            .set_part("word/media/a.png", b"a".to_vec(), &mut journal)
            .expect("an eighth part again");
        document
            .remove_part("word/media/a.png", &mut journal)
            .expect("removes an added part");
        assert!(!document.has_part("docProps/meta.xml"));
        assert!(matches!(
            document.part("docProps/meta.xml"),
            Err(EditError::UnusablePart { ref message, .. }) if message.contains("removed")
        ));
        for name in ["docProps/meta.xml", "word/document.xml", "word/missing.xml"] {
            assert!(matches!(
                document.remove_part(name, &mut journal),
                Err(EditError::UnusablePart { .. })
            ));
        }

        let saved = Package::open(document.save().expect("saves")).expect("reopens");
        let names: Vec<&str> = saved.part_names().collect();
        let kept: Vec<&str> = document
            .package()
            .part_names()
            .filter(|&name| name != "docProps/meta.xml")
            .collect();
        assert_eq!(names, kept);

        document.undo(journal);
        assert!(!document.is_edited());
        assert!(document.has_part("docProps/meta.xml"));
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }

    /// The limits count parts as edits hold them however they came to be held: undoing a
    /// batch counts a part it removed again and one it added no more, and relationships
    /// spliced into a part count their bytes.
    #[test]
    fn parts_count_as_they_are_held() {
        let limits = Limits::default().with_max_parts(8);
        let mut document = Document::open_with_limits(REPORT, &limits).expect("opens");
        let mut journal = Journal::new();
        document
            .remove_part("docProps/meta.xml", &mut journal)
            .expect("removes");
        document.undo(journal);
        assert!(
            document
                .set_part("word/media/a.png", b"a".to_vec(), &mut Journal::new())
                .is_err(),
            "the removed part counts again"
        );
        let mut journal = Journal::new();
        document
            .remove_part("docProps/meta.xml", &mut journal)
            .expect("removes");
        document
            .set_part("word/media/a.png", b"a".to_vec(), &mut journal)
            .expect("an eighth part");
        document.undo(journal);
        let mut journal = Journal::new();
        document
            .remove_part("docProps/meta.xml", &mut journal)
            .expect("removes");
        document
            .set_part("word/media/b.png", b"b".to_vec(), &mut journal)
            .expect("the added part no longer counts");

        // The fixture's parts hold 16,077 bytes; a link takes about a hundred.
        let limits = Limits::default().with_max_total_bytes(16_077 + 300);
        let mut document = Document::open_with_limits(REPORT, &limits).expect("opens");
        let name = "word/_rels/document.xml.rels";
        let mut journal = Journal::new();
        let added = (90..100)
            .take_while(|number| {
                let link = [(format!("rId{number}"), "https://example.com/".to_owned())];
                document
                    .add_relationships(name, "urn:link", &link, true, &mut journal)
                    .is_ok()
            })
            .count();
        assert!((2..10).contains(&added), "{added} links added");
        let saved = document.save().expect("saves");
        Document::open_with_limits(saved, &limits).expect("opens again within the limits");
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
