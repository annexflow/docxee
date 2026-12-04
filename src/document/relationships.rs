//! The relationships of a part: read, added to and retargeted by splicing the
//! relationships part, so that the relationships already there keep their bytes. A batch
//! reads the part once and splices each later addition into the bytes the document holds,
//! so that it copies the part once rather than once for each edit.

use std::borrow::Cow;
use std::mem;
use std::ops::Range;

use super::edit::Journal;
use super::part_xml::PartXml;
use super::{Document, content_types, resolve_target};
use crate::xml::escape_attribute;
use crate::{EditError, Limits};

/// Namespace of a relationships part, transitional and strict alike.
const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// Content type of a relationships part.
pub(super) const CONTENT_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// The relationship type of a picture, transitional and strict.
pub(super) const IMAGE: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/image",
];

/// The relationships part of part `source`, and the folder that the targets of its
/// relationships are relative to, with its trailing `/` (empty at the package root).
pub(super) fn part_of(source: &str) -> (String, String) {
    let (directory, file) = match source.rsplit_once('/') {
        Some((directory, file)) => (format!("{directory}/"), file),
        None => (String::new(), source),
    };
    (format!("{directory}_rels/{file}.rels"), directory)
}

/// The folder that the targets in relationships part `name` are relative to, with its
/// trailing `/`, or `None` when `name` is not a relationships part.
fn source_directory(name: &str) -> Option<&str> {
    let (folder, file) = name.rsplit_once('/')?;
    let is_relationships = file
        .len()
        .checked_sub(5)
        .and_then(|at| file.get(at..))
        .is_some_and(|extension| extension.eq_ignore_ascii_case(".rels"));
    let directory = folder
        .len()
        .checked_sub(5)
        .filter(|&at| {
            folder
                .get(at..)
                .is_some_and(|last| last.eq_ignore_ascii_case("_rels"))
        })
        .map(|at| &folder[..at])?;
    (is_relationships && (directory.is_empty() || directory.ends_with('/'))).then_some(directory)
}

/// Last segments of the relationship types of the parts besides the main part that hold
/// stories of their own: their drawings share the main part's drawing ids, and their
/// annotations its ids of tracked changes.
const STORIES: [&str; 5] = ["header", "footer", "footnotes", "endnotes", "comments"];

/// Whether a relationship of type `kind` names a part that holds a story of its own, as
/// [`STORIES`] lists them.
pub(super) fn is_story(kind: &str) -> bool {
    [
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
        "http://purl.oclc.org/ooxml/officeDocument/relationships/",
    ]
    .iter()
    .filter_map(|base| kind.strip_prefix(base))
    .any(|kind| STORIES.contains(&kind))
}

/// One relationship of a part.
#[cfg_attr(test, derive(Debug, PartialEq))]
pub(super) struct Relationship {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
    /// Whether the target is outside the package (`TargetMode="External"`).
    pub(super) external: bool,
    /// Where the value of `Target` is written in the part.
    target_at: Option<Range<usize>>,
}

/// The relationships part of one part, read: the relationships it holds and where a new
/// one goes. The bytes stay with the caller, and a method that writes them takes them. A
/// part without relationships has none, and adding one creates the part.
pub(super) struct Relationships {
    /// The part's root and where a new relationship goes, or `None` when the document
    /// lacks the part. Its children are in `list`.
    xml: Option<PartXml>,
    list: Vec<Relationship>,
    /// The number `n` of the largest id `rId<n>`, ignoring ASCII case, or zero.
    largest: u64,
}

impl Relationships {
    /// Reads a relationships part, refusing it as [`PartXml::read`] does.
    pub(super) fn read(bytes: &[u8], limits: &Limits) -> Result<Self, String> {
        let mut xml = PartXml::read(bytes, NAMESPACE, "Relationships", limits)?;
        let list: Vec<Relationship> = mem::take(&mut xml.children)
            .into_iter()
            .filter(|child| child.local == "Relationship")
            .map(|child| {
                let value = |name| child.attribute(name).unwrap_or_default().to_owned();
                Relationship {
                    id: value("Id"),
                    kind: value("Type"),
                    target: value("Target"),
                    external: child.attribute("TargetMode") == Some("External"),
                    target_at: child.value_range("Target"),
                }
            })
            .collect();
        Ok(Self {
            largest: largest_number(&list),
            xml: Some(xml),
            list,
        })
    }

    /// The relationships of a part the document lacks: none.
    fn missing() -> Self {
        Self {
            xml: None,
            list: Vec::new(),
            largest: 0,
        }
    }

    /// Whether the package has the part.
    pub(super) fn exists(&self) -> bool {
        self.xml.is_some()
    }

    /// The relationships, in the order the part lists them.
    pub(super) fn iter(&self) -> impl Iterator<Item = &Relationship> {
        self.list.iter()
    }

    /// The relationship with `Id` `id`.
    pub(super) fn get(&self, id: &str) -> Option<&Relationship> {
        self.list.iter().find(|relationship| relationship.id == id)
    }

    /// The number `n` of the largest id `rId<n>` of the part, ignoring ASCII case, or zero.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn largest_number(&self) -> u64 {
        self.largest
    }

    /// New relationships of type `kind`, one for each id and target, outside the package
    /// when `external`, written as elements of the part.
    pub(super) fn elements(
        &self,
        kind: &str,
        targets: &[(String, String)],
        external: bool,
    ) -> Added {
        let name = self.element_name();
        let mut added = Added {
            markup: String::new(),
            list: Vec::with_capacity(targets.len()),
        };
        for (id, target) in targets {
            let (element, value) = element(&name, id, kind, target, external);
            let at = added.markup.len();
            added.markup.push_str(&element);
            added.list.push(Relationship {
                id: id.clone(),
                kind: kind.to_owned(),
                target: target.clone(),
                external,
                target_at: Some(at + value.start..at + value.end),
            });
        }
        added
    }

    /// What reading the part would refuse it with under `limits` once `added` is added to
    /// it, as [`Relationships::read`] refuses a part.
    pub(super) fn refusal(&self, added: &Added, limits: &Limits) -> Option<String> {
        match &self.xml {
            Some(xml) => xml.refusal(NAMESPACE, &added.markup, limits),
            None => Self::read(new_part(&added.markup).as_bytes(), limits).err(),
        }
    }

    /// The size of the part's bytes, now `size`, once `added` is added to them.
    pub(super) fn size_with(&self, size: usize, added: &Added) -> usize {
        match &self.xml {
            Some(xml) => size + xml.growth(&added.markup),
            None => new_part(&added.markup).len(),
        }
    }

    /// Adds `added`, written for this part, after the last relationship: its elements are
    /// spliced into `bytes`, the part as this read it or as earlier additions left it, and
    /// its relationships join the list. When the document lacks the part, `bytes` becomes
    /// a new part holding only them.
    pub(super) fn add(&mut self, bytes: &mut Vec<u8>, added: Added) {
        let xml = self.xml.get_or_insert_with(|| {
            *bytes = new_part("").into_bytes();
            PartXml::read(bytes, NAMESPACE, "Relationships", &Limits::default())
                .expect("a new relationships part reads")
        });
        let at = xml.append(bytes, &added.markup);
        self.largest = self.largest.max(largest_number(&added.list));
        self.list.extend(added.list.into_iter().map(|relationship| {
            Relationship {
                target_at: relationship
                    .target_at
                    .map(|range| at + range.start..at + range.end),
                ..relationship
            }
        }));
    }

    /// The name a `Relationship` element of the part takes, with the prefix the part
    /// binds its namespace to.
    fn element_name(&self) -> String {
        self.xml.as_ref().map_or_else(
            || "Relationship".to_owned(),
            |xml| xml.qualified("Relationship"),
        )
    }

    /// `bytes`, the part this was read from, with the relationship `id` pointing at
    /// `target`, or `None` when it has no such relationship or its target cannot be
    /// located.
    pub(super) fn retargeted(&self, bytes: &[u8], id: &str, target: &str) -> Option<Vec<u8>> {
        let range = self.get(id)?.target_at.clone()?;
        Some(
            [
                &bytes[..range.start],
                quoted(target).as_bytes(),
                &bytes[range.end..],
            ]
            .concat(),
        )
    }
}

/// Relationships written as elements of a part, to add to it with
/// [`Relationships::add`].
pub(super) struct Added {
    markup: String,
    /// The relationships, with where each target is written in `markup`.
    list: Vec<Relationship>,
}

/// A new relationships part holding `elements`.
fn new_part(elements: &str) -> String {
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Relationships xmlns=\"{NAMESPACE}\">{elements}</Relationships>"
    )
}

/// The number `n` of the largest id `rId<n>` in `list`, ignoring ASCII case, or zero.
fn largest_number(list: &[Relationship]) -> u64 {
    list.iter()
        .filter_map(|relationship| {
            let (prefix, number) = relationship.id.split_at_checked(3)?;
            prefix
                .eq_ignore_ascii_case("rId")
                .then(|| number.parse().ok())?
        })
        .max()
        .unwrap_or(0)
}

/// A `Relationship` element named `name`, outside the package when `external`, and where
/// the value of its `Target` is written in it.
fn element(
    name: &str,
    id: &str,
    kind: &str,
    target: &str,
    external: bool,
) -> (String, Range<usize>) {
    let mut element = format!(
        r#"<{name} Id="{}" Type="{}" Target=""#,
        quoted(id),
        quoted(kind)
    );
    let start = element.len();
    element.push_str(&quoted(target));
    let value = start..element.len();
    element.push_str(if external {
        r#"" TargetMode="External"/>"#
    } else {
        r#""/>"#
    });
    (element, value)
}

/// An attribute value escaped for either quote.
fn quoted(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    escape_attribute(value, &mut escaped);
    escaped.replace('\'', "&apos;")
}

/// A relationships part as the edits of one batch left it, read once for the batch and
/// kept in its journal: see [`Document::add_relationships`].
pub(super) struct Cached {
    /// The name the document keeps the part under.
    name: String,
    relationships: Relationships,
    /// The part's bytes, decompressed from the package to read it, while the document
    /// does not hold them, so that the first addition need not decompress them again: it
    /// gives them to the document. A batch that reads the part and adds nothing keeps them
    /// to its end.
    read: Option<Vec<u8>>,
    /// Where in the journal the batch recorded the bytes the part had before its first
    /// addition, which wrote the part whole. Later additions are spliced into the bytes the
    /// document holds, and record nothing: undoing the batch restores those bytes.
    written_at: Option<usize>,
    /// What reading the part would refuse it with, once an addition made it break the
    /// limits on XML: the next edit that reads it here is refused with it, as one reading
    /// the bytes is.
    refused: Option<String>,
}

impl Cached {
    /// The relationships kept, unless reading the part, here named `name` as the caller
    /// names it, would refuse it.
    fn relationships(&self, name: &str) -> Result<&Relationships, EditError> {
        match &self.refused {
            Some(message) => Err(EditError::UnusablePart {
                name: name.to_owned(),
                message: message.clone(),
            }),
            None => Ok(&self.relationships),
        }
    }
}

impl Journal {
    /// Drops the relationships or content types kept for the batch when an edit writes or
    /// removes their part whole, part `name`.
    pub(super) fn forget(&mut self, name: &str) {
        if self
            .relationships
            .as_ref()
            .is_some_and(|cached| cached.name.eq_ignore_ascii_case(name))
        {
            self.relationships = None;
        }
        if name.eq_ignore_ascii_case(content_types::PART) {
            self.content_types = None;
        }
    }

    /// The relationships kept for the batch, which the caller has read through
    /// [`Document::batch_relationships`].
    pub(super) fn kept_relationships(&self) -> &Relationships {
        &self
            .relationships
            .as_ref()
            .expect("the caller read the relationships")
            .relationships
    }

    /// Where the batch recorded the relationships part it keeps when its first addition
    /// wrote the part whole, if it did.
    pub(super) fn relationships_written_at(&self) -> Option<usize> {
        self.relationships
            .as_ref()
            .and_then(|cached| cached.written_at)
    }
}

impl Document {
    /// The relationships in part `name` as edits left them, none when the document lacks
    /// the part, and the part's bytes when they were decompressed from the package rather
    /// than held by the document, for a caller that writes them.
    pub(super) fn relationships(
        &self,
        name: &str,
    ) -> Result<(Relationships, Option<Vec<u8>>), EditError> {
        if !self.has_part(name) {
            return Ok((Relationships::missing(), None));
        }
        let bytes = self.part(name)?;
        let relationships = Relationships::read(&bytes, &self.limits).map_err(|message| {
            EditError::UnusablePart {
                name: name.to_owned(),
                message,
            }
        })?;
        let read = match bytes {
            Cow::Owned(bytes) => Some(bytes),
            Cow::Borrowed(_) => None,
        };
        Ok((relationships, read))
    }

    /// The relationships in part `name` as the edits of the batch that `journal` records
    /// left them, read on the first call of the batch and kept in `journal`, so that a
    /// batch reads the part once however many edits add to it. A read is refused as
    /// [`Document::relationships`] refuses one, the additions of the batch included.
    pub(super) fn batch_relationships<'a>(
        &self,
        name: &str,
        journal: &'a mut Journal,
    ) -> Result<&'a Relationships, EditError> {
        let kept = self.kept_name(name);
        let cached = match journal.relationships.take() {
            Some(cached) if cached.name.eq_ignore_ascii_case(kept) => cached,
            _ => {
                let (relationships, read) = self.relationships(name)?;
                Cached {
                    name: kept.to_owned(),
                    relationships,
                    read,
                    written_at: None,
                    refused: None,
                }
            }
        };
        journal.relationships.insert(cached).relationships(name)
    }

    /// Adds relationships of type `kind` to part `name`, one for each id and target,
    /// outside the package when `external`, after the others, recording in `journal` what
    /// the addition overwrote. The part is created when the document lacks it, and
    /// refused as [`Document::set_part`] refuses bytes.
    ///
    /// The first addition of a batch writes the part whole, recording its bytes. Later ones
    /// splice their elements into the bytes the document holds and record nothing, since
    /// undoing the first restores the part ([`Document::batch_relationships`] reads it
    /// once). A batch of many additions so copies the part once, not once for each, though
    /// every addition moves the bytes after the root's end tag.
    pub(super) fn add_relationships(
        &mut self,
        name: &str,
        kind: &str,
        targets: &[(String, String)],
        external: bool,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        self.batch_relationships(name, journal)?;
        let name = self.kept_name(name).to_owned();
        let Cached {
            mut relationships,
            read,
            written_at,
            ..
        } = journal
            .relationships
            .take()
            .expect("the read above keeps the part's relationships");
        let added = relationships.elements(kind, targets, external);
        let refused = relationships.refusal(&added, &self.limits);
        let held = match self.parts.get(&name) {
            Some(Some(bytes)) if written_at.is_some() => Some(bytes.len()),
            _ => None,
        };
        let written_at = if let Some(size) = held {
            let size = relationships.size_with(size, &added) as u64;
            self.check_size(
                &name,
                size,
                self.total_size(self.main_size, Some((&name, size))),
            )?;
            self.splice_held(&name, |bytes| relationships.add(bytes, added));
            written_at
        } else {
            let mut bytes = match read {
                Some(bytes) => bytes,
                None if relationships.exists() => self.part(&name)?.into_owned(),
                None => Vec::new(),
            };
            relationships.add(&mut bytes, added);
            self.set_part(&name, bytes, journal)?;
            Some(journal.len() - 1)
        };
        journal.relationships = Some(Cached {
            name,
            relationships,
            read: None,
            written_at,
            refused,
        });
        Ok(())
    }

    /// The bytes of relationships part `name` as the batch that `journal` records left
    /// them, with the relationship `id` pointing at `target`, or `None` when the part has
    /// no such relationship or its target cannot be located.
    pub(super) fn retargeted(
        &self,
        name: &str,
        id: &str,
        target: &str,
        journal: &mut Journal,
    ) -> Result<Option<Vec<u8>>, EditError> {
        self.batch_relationships(name, journal)?;
        let cached = journal
            .relationships
            .as_ref()
            .expect("the read above keeps the part's relationships");
        let bytes = match &cached.read {
            Some(bytes) => Cow::Borrowed(bytes.as_slice()),
            None => self.part(name)?,
        };
        Ok(cached.relationships.retargeted(&bytes, id, target))
    }

    /// How many internal relationships, in every relationships part of the document, target
    /// part `name`, compared ignoring ASCII case. A relationships part that cannot be read
    /// counts as one, since it may.
    pub(super) fn relationships_targeting(&self, name: &str) -> Result<usize, EditError> {
        let mut count = 0;
        for part in self.part_names_now() {
            let Some(directory) = source_directory(part) else {
                continue;
            };
            let Ok(relationships) = Relationships::read(&self.part(part)?, &self.limits) else {
                count += 1;
                continue;
            };
            count += relationships
                .iter()
                .filter(|relationship| !relationship.external)
                .filter_map(|relationship| resolve_target(directory, &relationship.target))
                .filter(|target| target.eq_ignore_ascii_case(name))
                .count();
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &[u8] = include_bytes!("../../tests/fixtures/textutil/report-en.docx");

    #[test]
    fn relationships_parts_are_found_by_name() {
        assert_eq!(
            part_of("word/document.xml"),
            (
                "word/_rels/document.xml.rels".to_owned(),
                "word/".to_owned()
            )
        );
        assert_eq!(
            part_of("main.xml"),
            ("_rels/main.xml.rels".to_owned(), String::new())
        );
        assert_eq!(source_directory("_rels/.rels"), Some(""));
        assert_eq!(
            source_directory("word/_RELS/document.xml.Rels"),
            Some("word/")
        );
        for name in [
            "word/x_rels/a.rels",
            "word/_rels/a.xml",
            "_rels",
            "rels/a.rels",
            "word/document.xml",
        ] {
            assert_eq!(source_directory(name), None, "{name}");
        }
    }

    /// A retargeted relationship keeps every other byte of the part.
    #[test]
    fn retargeting_changes_one_value() {
        let xml = concat!(
            "<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'>",
            "<Relationship Id='RID1' Type='urn:t' Target='a.png'/>",
            "<Relationship Id='rId3' Type='urn:t' Target='b.png'/></Relationships>"
        );
        let relationships = Relationships::read(xml.as_bytes(), &Limits::default()).expect("reads");
        let retargeted = relationships
            .retargeted(xml.as_bytes(), "rId3", "media/c'd.png")
            .expect("found");
        assert_eq!(
            String::from_utf8(retargeted).expect("UTF-8"),
            xml.replace("'b.png'", "'media/c&apos;d.png'")
        );
        assert!(
            relationships
                .retargeted(xml.as_bytes(), "rId9", "x")
                .is_none()
        );
    }

    /// Relationships added in place read as the part they make, read anew: the same
    /// relationships with their targets where they are written, and the same largest id,
    /// whether the part has relationships behind a prefix, an empty root, or is missing.
    #[test]
    fn relationships_added_in_place_read_as_the_part_they_make() {
        let parts = [
            Some(concat!(
                "<r:Relationships xmlns:r='http://schemas.openxmlformats.org/package/2006/relationships'>",
                "<r:Relationship Id='rId9' Type='urn:t' Target='a.png'/><!-- c -->\n</r:Relationships>"
            )),
            Some(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships" />"#,
            ),
            None,
        ];
        for xml in parts {
            let (mut relationships, mut bytes) = match xml {
                Some(xml) => (
                    Relationships::read(xml.as_bytes(), &Limits::default()).expect("reads"),
                    xml.as_bytes().to_vec(),
                ),
                None => (Relationships::missing(), Vec::new()),
            };
            for (round, external) in [false, true, true].into_iter().enumerate() {
                let targets: Vec<(String, String)> = (0..2)
                    .map(|k| {
                        let id = format!("RID{}", 10 + 2 * round + k);
                        (id, format!("t{round}{k}&\"'<\t>.png"))
                    })
                    .collect();
                let added = relationships.elements("urn:k&", &targets, external);
                let size = relationships.size_with(bytes.len(), &added);
                relationships.add(&mut bytes, added);
                assert_eq!(bytes.len(), size, "{xml:?}");
                let read = Relationships::read(&bytes, &Limits::default()).expect("reads");
                assert_eq!(read.list, relationships.list, "{xml:?}");
                assert_eq!(read.largest, relationships.largest, "{xml:?}");
            }
            assert_eq!(relationships.largest, 15, "{xml:?}");
        }
        let mut relationships = Relationships::missing();
        let mut bytes = Vec::new();
        let added = relationships.elements("urn:k", &[("rId1".into(), "a".into())], false);
        relationships.add(&mut bytes, added);
        assert_eq!(
            String::from_utf8(bytes).expect("UTF-8"),
            concat!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                r#"<Relationship Id="rId1" Type="urn:k" Target="a"/></Relationships>"#
            )
        );
    }

    /// An addition is refused with what reading the part with it is refused with, under
    /// limits the part as it is reads within: too many attributes, too deep, or nothing.
    #[test]
    fn an_addition_is_refused_as_reading_the_part_with_it_is() {
        let parts = [
            Some(concat!(
                "<r:Relationships xmlns:r='http://schemas.openxmlformats.org/package/2006/relationships'>",
                "<r:Relationship Id='rId9' Type='urn:t' Target='a.png'/><!-- c -->\n</r:Relationships>"
            )),
            Some(
                r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships" />"#,
            ),
            None,
        ];
        let mut refusals = Vec::new();
        for limits in [
            Limits::default(),
            Limits::default().with_max_attributes(3),
            Limits::default().with_max_attributes(2),
            Limits::default().with_max_xml_depth(1),
        ] {
            for xml in parts {
                if xml.is_some_and(|xml| Relationships::read(xml.as_bytes(), &limits).is_err()) {
                    continue;
                }
                for external in [false, true] {
                    let (mut relationships, mut bytes) = match xml {
                        Some(xml) => (
                            Relationships::read(xml.as_bytes(), &Limits::default()).expect("reads"),
                            xml.as_bytes().to_vec(),
                        ),
                        None => (Relationships::missing(), Vec::new()),
                    };
                    let target = [("rId20".to_owned(), "b.png".to_owned())];
                    let added = relationships.elements("urn:k", &target, external);
                    let refusal = relationships.refusal(&added, &limits);
                    relationships.add(&mut bytes, added);
                    let read = Relationships::read(&bytes, &limits).err();
                    assert_eq!(refusal, read, "{xml:?} {limits:?} {external}");
                    refusals.extend(refusal);
                }
            }
        }
        refusals.sort();
        refusals.dedup();
        assert_eq!(
            refusals,
            [
                "XML nests elements deeper than the limit of 1",
                "an XML element has more attributes than the limit of 2",
                "an XML element has more attributes than the limit of 3",
            ]
        );
    }

    /// Reading the part during a batch sees the relationships the batch added in place,
    /// and an addition after an edit wrote the part whole reads it as that edit left it,
    /// not as the batch kept it. Undoing the batch restores the part.
    #[test]
    fn a_batch_reads_its_additions_and_a_part_written_whole_again() {
        let mut document = Document::open(REPORT).expect("opens");
        let (name, _) = part_of(document.main_part_name());
        let original = document.part(&name).expect("reads").into_owned();
        let mut journal = Journal::new();
        let link = |id: &str| [(id.to_owned(), format!("https://example.com/{id}"))];
        for id in ["rId90", "rId91"] {
            document
                .add_relationships(&name, "urn:link", &link(id), true, &mut journal)
                .expect("adds");
        }
        let ids: Vec<String> = document
            .relationships(&name)
            .expect("reads")
            .0
            .iter()
            .map(|relationship| relationship.id.clone())
            .collect();
        assert!(
            ids.ends_with(&["rId90".to_owned(), "rId91".to_owned()]),
            "{ids:?}"
        );

        document
            .set_part(&name, original.clone(), &mut journal)
            .expect("writes");
        document
            .add_relationships(&name, "urn:link", &link("rId92"), true, &mut journal)
            .expect("adds");
        let mut expected = original.clone();
        let mut read = Relationships::read(&original, &Limits::default()).expect("reads");
        let added = read.elements("urn:link", &link("rId92"), true);
        read.add(&mut expected, added);
        assert_eq!(*document.part(&name).expect("reads"), expected);

        document.undo(journal);
        assert!(!document.is_edited());
        assert_eq!(*document.part(&name).expect("reads"), original);
    }
}
