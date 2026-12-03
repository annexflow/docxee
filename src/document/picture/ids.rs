//! The names a new picture takes: the number of its media part, the id of its relationship
//! and the id of its drawing, each the first one free. A batch reads what it needs to find
//! them once, keeps it in its journal and follows what its later edits change, so that each
//! picture of the batch costs about the same. See ADR 0013.

use std::collections::{HashMap, HashSet};
use std::io::{BufRead, BufReader};

use quick_xml::events::Event;

use super::drawing_id;
use crate::document::content_types::{self, ContentTypes};
use crate::document::edit::{Journal, Overwritten};
use crate::document::image_size::Format;
use crate::document::relationships::{self, Relationships};
use crate::document::{Document, resolve_target};
use crate::xml::{ScanError, Scanned, Scanner, skip_byte_order_mark};
use crate::{EditError, Limits};

/// Last segments of the relationship types of the parts besides the main part whose
/// drawings share its drawing ids.
const STORIES: [&str; 5] = ["header", "footer", "footnotes", "endnotes", "comments"];

/// What a batch keeps to name its pictures. Each kind of name is read from the document the
/// first time a picture of the batch needs it; before every later use, it follows the
/// records the journal gained and the relationships and content types the batch added
/// since. A record that could free a name drops what it affects, which the next use reads
/// again, so that a name is always the one a reading of the whole document would give.
#[derive(Default)]
pub(in crate::document) struct PictureIds {
    /// How many records of the journal are followed.
    records: usize,
    /// How many relationships of the main part, as the batch keeps them, are followed.
    relationships: usize,
    /// How many `Override` elements the batch spliced into the content types part it keeps
    /// are followed.
    overrides: usize,
    /// The numbers `N` of `media/image<N>` that parts, `Override` elements and
    /// relationships of the main part use, from 1.
    media: Option<Free>,
    /// The numbers `N` of the ids `rId<N>` of the main part's relationships, from one past
    /// the largest that a reference of the main part names.
    relationship_ids: Option<Free>,
    /// The largest drawing id of the document.
    drawings: Option<Drawings>,
}

/// Where the journal recorded the first addition of the batch to each part it keeps read,
/// which wrote the part whole: the main part's relationships and the content types. What
/// such a write added is followed through the part the batch keeps, so the record itself
/// frees nothing.
struct FirstWrites {
    relationships: Option<usize>,
    types: Option<usize>,
}

impl PictureIds {
    /// Follows `records`, what the batch recorded since the last use, the first of them
    /// the journal's record number `start`.
    fn follow_records(
        &mut self,
        document: &Document,
        (start, records): (usize, &[Overwritten]),
        first_writes: &FirstWrites,
        relationships_part: &str,
        prefix: &str,
    ) {
        for (index, record) in (start..).zip(records) {
            match record {
                Overwritten::Paragraph { id, .. } => self.follow_paragraph(document, *id),
                Overwritten::Part { name, .. } => {
                    self.follow_part(
                        document,
                        name,
                        index,
                        first_writes,
                        relationships_part,
                        prefix,
                    );
                }
                Overwritten::Block(deleted) => self.follow_deletion(deleted.edited()),
                Overwritten::RowDeleted(deleted) => self.follow_deletion(deleted.edited()),
                // A new row's paragraphs are followed below, as inserted blocks' are.
                Overwritten::RowInserted(_) => {}
                // Inserted paragraphs are followed below.
                #[cfg(feature = "markdown")]
                Overwritten::Inserted(_) => {}
            }
        }
        // Blocks and rows inserted since add paragraphs after those the index had, and they
        // count as edited paragraphs do.
        if let Some(drawings) = &self.drawings {
            let (known, now) = (drawings.known, document.index.paragraphs.len());
            for id in known..now {
                self.follow_paragraph(document, id);
            }
            if let Some(drawings) = &mut self.drawings {
                drawings.known = now;
            }
        }
    }

    /// Follows paragraph `id`, which an edit rewrote or inserted: its drawing ids now
    /// count. When they reached the largest and no longer do, the largest is read again,
    /// since nothing else may reach it.
    fn follow_paragraph(&mut self, document: &Document, id: usize) {
        let Some(drawings) = &mut self.drawings else {
            return;
        };
        let Some(now) = document.edits.get(&id) else {
            self.drawings = None;
            return;
        };
        let now = fragment_drawing_ids(now);
        // A paragraph no edit had changed counts through the index, which keeps its ids.
        if let Some(before) = drawings.paragraphs.insert(id, now)
            && now < before
            && before >= drawings.largest
        {
            self.drawings = None;
            return;
        }
        drawings.largest = drawings.largest.max(now);
    }

    /// Follows a deletion that dropped the edits of paragraphs `edited` with its block:
    /// they no longer count, and when one of them held the largest drawing id, the largest
    /// is read again.
    fn follow_deletion(&mut self, edited: impl Iterator<Item = usize>) {
        let Some(drawings) = &mut self.drawings else {
            return;
        };
        for id in edited {
            if drawings
                .paragraphs
                .remove(&id)
                .is_some_and(|ids| ids >= drawings.largest)
            {
                self.drawings = None;
                return;
            }
        }
    }

    /// Follows part `name`, which the journal's record number `index` says an edit wrote
    /// or removed.
    fn follow_part(
        &mut self,
        document: &Document,
        name: &str,
        index: usize,
        first_writes: &FirstWrites,
        relationships_part: &str,
        prefix: &str,
    ) {
        if name.eq_ignore_ascii_case(relationships_part) {
            if first_writes.relationships != Some(index) {
                // Written whole, the part may have lost relationships: everything is read
                // again.
                *self = Self {
                    records: self.records,
                    ..Self::default()
                };
            }
            return;
        }
        if self.drawings.as_ref().is_some_and(|drawings| {
            drawings
                .stories
                .iter()
                .any(|story| story.eq_ignore_ascii_case(name))
        }) {
            self.drawings = None;
        }
        let Some(media) = &mut self.media else {
            return;
        };
        if name.eq_ignore_ascii_case(content_types::PART) {
            // An `Override` removed, or written by another edit, may free a number.
            if first_writes.types != Some(index) {
                self.media = None;
            }
        } else if matches!(document.parts.get(name), Some(Some(_))) {
            media.note(media_number(prefix, name));
        } else {
            // A removed part may free a number.
            self.media = None;
        }
    }

    /// Follows the relationships of the main part that the batch added since the last use,
    /// the last of `relationships`.
    fn follow_relationships(
        &mut self,
        relationships: &Relationships,
        directory: &str,
        prefix: &str,
    ) {
        for relationship in relationships.iter().skip(self.relationships) {
            self.relationships += 1;
            if let Some(ids) = &mut self.relationship_ids {
                ids.note(relationship_number(&relationship.id));
            }
            if relationship.external {
                continue;
            }
            if let Some(media) = &mut self.media {
                let name = resolve_target(directory, &relationship.target);
                media.note(name.and_then(|name| media_number(prefix, &name)));
            }
            if is_story(&relationship.kind) {
                self.drawings = None;
            }
        }
    }

    /// Follows the `Override` elements that the batch spliced into `types`, the content
    /// types part it keeps, since the last use.
    fn follow_content_types(&mut self, types: &ContentTypes, prefix: &str) {
        let added = types.added_overrides();
        if let Some(media) = &mut self.media {
            for name in added.get(self.overrides..).unwrap_or_default() {
                media.note(media_number(prefix, name));
            }
        }
        self.overrides = added.len();
    }
}

/// Numbers in use, and where the search for a free one goes on: every number from where
/// it started up to `next` is in use.
struct Free {
    used: HashSet<u64>,
    /// The first number not known to be in use, `None` past `u64::MAX`.
    next: Option<u64>,
}

impl Free {
    fn new(next: Option<u64>) -> Self {
        Self {
            used: HashSet::new(),
            next,
        }
    }

    fn note(&mut self, number: Option<u64>) {
        self.used.extend(number);
    }

    /// The first number from where the search started that is not in use, `None` when
    /// the numbers run out. The search goes on from it, since a free number is taken only
    /// once its use is noted.
    fn first(&mut self) -> Option<u64> {
        loop {
            let number = self.next?;
            if !self.used.contains(&number) {
                return Some(number);
            }
            self.next = number.checked_add(1);
        }
    }
}

/// The largest drawing id of the document, and what it was found from: the largest of each
/// edited paragraph, how many paragraphs the index had, and the names of the parts besides
/// the main part whose drawings share its ids, in lower case, whether the document has
/// them or not.
struct Drawings {
    largest: u64,
    paragraphs: HashMap<usize, u64>,
    known: usize,
    stories: Vec<String>,
}

impl Document {
    /// A name for a new media part in `format` beside the main part, and the target that
    /// names it from the main part: `media/image<N>.<extension>` with the smallest `N`
    /// that no part, `Override` of the content types part, or relationship of the main
    /// part uses with any extension, compared ignoring ASCII case.
    pub(in crate::document) fn media_name(
        &self,
        format: Format,
        journal: &mut Journal,
    ) -> Result<(String, String), EditError> {
        self.batch_content_types(journal)?;
        let (mut kept, directory) = self.picture_ids(journal)?;
        let media = kept.media.get_or_insert_with(|| {
            let prefix = media_prefix(&directory);
            let types = journal.kept_types().expect("the read above keeps the part");
            let mut media = Free::new(Some(1));
            for name in self.part_names_now() {
                media.note(media_number(&prefix, name));
            }
            for name in types.overridden() {
                media.note(media_number(&prefix, &name));
            }
            let relationships = journal.kept_relationships();
            for relationship in relationships.iter().filter(|candidate| !candidate.external) {
                let name = resolve_target(&directory, &relationship.target);
                media.note(name.and_then(|name| media_number(&prefix, &name)));
            }
            kept.overrides = types.added_overrides().len();
            media
        });
        let number = media
            .first()
            .expect("a package has fewer parts than there are numbers");
        journal.pictures = Some(kept);
        let target = format!("media/image{number}.{}", format.extension());
        Ok((format!("{directory}{target}"), target))
    }

    /// An `Id` for a new relationship of the main part: `rId` and the smallest number that
    /// makes an id that no relationship of the part has, compared ignoring ASCII case, and
    /// that no reference in the main part names.
    pub(in crate::document) fn new_relationship_id(
        &self,
        journal: &mut Journal,
    ) -> Result<String, EditError> {
        let above = self.index.relationship_ids;
        let (mut kept, _) = self.picture_ids(journal)?;
        let ids = kept.relationship_ids.get_or_insert_with(|| {
            let mut ids = Free::new(above.checked_add(1));
            for relationship in journal.kept_relationships().iter() {
                ids.note(relationship_number(&relationship.id));
            }
            ids
        });
        let number = ids.first();
        journal.pictures = Some(kept);
        number
            .map(|number| format!("rId{number}"))
            .ok_or_else(|| EditError::UnusablePart {
                name: self.main.clone(),
                message: format!(
                    "its relationship ids reach rId{above}, leaving none for a new one"
                ),
            })
    }

    /// An id for a new drawing: one more than the largest drawing id of the main part as
    /// edits left it and of the headers, footers, notes and comments that its
    /// relationships name.
    pub(super) fn next_drawing_id(&self, journal: &mut Journal) -> Result<u64, EditError> {
        let (mut kept, directory) = self.picture_ids(journal)?;
        let largest = match &kept.drawings {
            Some(drawings) => drawings.largest,
            None => {
                let drawings = self.drawings(journal.kept_relationships(), &directory)?;
                let largest = drawings.largest;
                kept.drawings = Some(drawings);
                largest
            }
        };
        journal.pictures = Some(kept);
        // Drawing ids are `xsd:unsignedInt`, but a new one stays a signed 32-bit number,
        // in case a reader takes them as signed.
        if largest >= i32::MAX as u64 {
            return Err(EditError::UnusablePart {
                name: self.main.clone(),
                message: format!("its drawing ids reach {largest}, leaving none for a new one"),
            });
        }
        Ok(largest + 1)
    }

    /// What the batch that `journal` records keeps to name pictures, taken out of the
    /// journal and brought up to date, and the folder the targets of the main part's
    /// relationships are relative to. The journal keeps the relationships as the batch
    /// left them, read; the caller puts the ids back.
    fn picture_ids(&self, journal: &mut Journal) -> Result<(PictureIds, String), EditError> {
        let (relationships_part, directory) = relationships::part_of(&self.main);
        let prefix = media_prefix(&directory);
        let mut kept = journal.pictures.take().unwrap_or_default();
        let records = journal.since(kept.records);
        let first_writes = FirstWrites {
            relationships: journal.relationships_written_at(),
            types: journal.types_written_at(),
        };
        let followed = kept.records + records.len();
        kept.follow_records(
            self,
            (kept.records, records),
            &first_writes,
            &relationships_part,
            &prefix,
        );
        kept.records = followed;
        if let Some(types) = journal.kept_types() {
            kept.follow_content_types(types, &prefix);
        }
        let relationships = self.batch_relationships(&relationships_part, journal)?;
        kept.follow_relationships(relationships, &directory, &prefix);
        Ok((kept, directory))
    }

    /// The largest drawing id of the main part as edits left it and of the stories that
    /// `relationships`, the main part's, name, and what it was found from.
    fn drawings(
        &self,
        relationships: &Relationships,
        directory: &str,
    ) -> Result<Drawings, EditError> {
        let mut largest = self.index.drawing_ids;
        let mut paragraphs = HashMap::with_capacity(self.edits.len());
        for (&id, xml) in &self.edits {
            let ids = fragment_drawing_ids(xml);
            paragraphs.insert(id, ids);
            largest = largest.max(ids);
        }
        let mut stories = Vec::new();
        let mut seen = HashSet::new();
        for relationship in relationships.iter() {
            if !is_story(&relationship.kind) || relationship.external {
                continue;
            }
            let Some(name) = resolve_target(directory, &relationship.target) else {
                continue;
            };
            stories.push(name.to_ascii_lowercase());
            if name.eq_ignore_ascii_case(&self.main)
                || !self.has_part(&name)
                || !seen.insert(name.to_ascii_lowercase())
            {
                continue;
            }
            largest = largest.max(self.part_drawing_ids(&name)?);
        }
        Ok(Drawings {
            largest,
            paragraphs,
            known: self.index.paragraphs.len(),
            stories,
        })
    }

    /// The largest drawing id of a part other than the main part, streamed out of the
    /// package unless an edit holds its bytes.
    fn part_drawing_ids(&self, name: &str) -> Result<u64, EditError> {
        let refused = |message: String| EditError::UnusablePart {
            name: name.to_owned(),
            message,
        };
        let scanned = match self.package.canonical_name(name) {
            Some(canonical) if !self.parts.contains_key(canonical) => self
                .package
                .stream_part(canonical, |input| {
                    Ok(largest_drawing_id(BufReader::new(input), &self.limits))
                })
                .map_err(|error| refused(format!("it does not decompress: {error}")))?,
            _ => largest_drawing_id(&*self.part(name)?, &self.limits),
        };
        scanned.map_err(refused)
    }
}

/// Whether a relationship of type `kind` names a part whose drawings share the main part's
/// drawing ids.
fn is_story(kind: &str) -> bool {
    [
        "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
        "http://purl.oclc.org/ooxml/officeDocument/relationships/",
    ]
    .iter()
    .filter_map(|base| kind.strip_prefix(base))
    .any(|kind| STORIES.contains(&kind))
}

/// The start of the names of media parts beside the main part, whose folder is
/// `directory`, in lower case.
fn media_prefix(directory: &str) -> String {
    format!("{directory}media/image").to_ascii_lowercase()
}

/// The number `N` of a part named `<prefix><N>.<anything>`, `prefix` in lower case and
/// compared ignoring ASCII case, when `N` is written as a number is, with no sign and no
/// leading zero.
fn media_number(prefix: &str, name: &str) -> Option<u64> {
    let rest = name
        .get(..prefix.len())
        .filter(|head| head.eq_ignore_ascii_case(prefix))
        .map(|_| &name[prefix.len()..])?;
    let (number, _) = rest.split_once('.')?;
    decimal(number)
}

/// The number `N` of a relationship id `rId<N>`, compared ignoring ASCII case, when `N` is
/// written as a number is, with no sign and no leading zero.
fn relationship_number(id: &str) -> Option<u64> {
    id.get(..3)
        .filter(|prefix| prefix.eq_ignore_ascii_case("rId"))
        .and_then(|_| decimal(&id[3..]))
}

/// The number that `digits` writes, when it is the way a number is written: decimal
/// digits with no sign and no leading zero.
fn decimal(digits: &str) -> Option<u64> {
    let canonical = !digits.is_empty()
        && digits.bytes().all(|byte| byte.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    canonical.then(|| digits.parse().ok()).flatten()
}

/// The largest drawing id in a part read from `input`, zero when it has none, refusing
/// the part as the scanner does.
fn largest_drawing_id(mut input: impl BufRead, limits: &Limits) -> Result<u64, String> {
    let message = |error: ScanError| match error {
        ScanError::Xml(error) => error.to_string(),
        ScanError::Io(error) => error.to_string(),
    };
    skip_byte_order_mark(&mut input).map_err(message)?;
    let mut scanner = Scanner::new(input, limits);
    let mut largest = 0;
    loop {
        let Scanned { event, .. } = scanner.next().map_err(message)?;
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                if let Some(id) = drawing_id(element) {
                    largest = largest.max(id);
                }
            }
            Event::Eof => return Ok(largest),
            _ => {}
        }
    }
}

/// The largest drawing id in the XML of an edited paragraph, which the crate wrote.
fn fragment_drawing_ids(xml: &str) -> u64 {
    let mut reader = quick_xml::Reader::from_str(xml);
    let mut largest = 0;
    loop {
        match reader.read_event() {
            Ok(Event::Start(element) | Event::Empty(element)) => {
                if let Some(id) = drawing_id(&element) {
                    largest = largest.max(id);
                }
            }
            Ok(Event::Eof) | Err(_) => return largest,
            Ok(_) => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::document::address::Address;
    use crate::document::picture::Picture;

    /// A number is in use only as a name would write it: `image7` and `rId7` take 7, but
    /// `image07`, `image+7` and `rId 7` take nothing, since `image7` and `rId7` differ
    /// from them. Prefixes compare ignoring ASCII case.
    #[test]
    fn numbers_are_read_as_names_write_them() {
        let prefix = media_prefix("Word/");
        assert_eq!(prefix, "word/media/image");
        assert_eq!(media_number(&prefix, "word/MEDIA/Image7.PNG"), Some(7));
        assert_eq!(media_number(&prefix, "word/media/image12.x.y"), Some(12));
        assert_eq!(media_number(&prefix, "word/media/image0.png"), Some(0));
        for name in [
            "word/media/image07.png",
            "word/media/image+7.png",
            "word/media/image7",
            "word/media/image.png",
            "word/media/image7/a.png",
            "word/media/imagé7.png",
            "media/image7.png",
            "word/media/image99999999999999999999.png",
        ] {
            assert_eq!(media_number(&prefix, name), None, "{name}");
        }
        assert_eq!(relationship_number("RID7"), Some(7));
        assert_eq!(
            relationship_number("rId18446744073709551615"),
            Some(u64::MAX)
        );
        for id in ["rId07", "rId+7", "rId 7", "rId", "rIdx", "rI", "", "éId7"] {
            assert_eq!(relationship_number(id), None, "{id}");
        }
    }

    /// The search for a free number goes past the numbers in use, stays where a free one
    /// is until it is noted, and ends past the last number.
    #[test]
    fn the_first_free_number_follows_the_numbers_noted() {
        let mut free = Free::new(Some(3));
        free.note(Some(3));
        free.note(Some(4));
        free.note(Some(6));
        free.note(None);
        assert_eq!(free.first(), Some(5));
        assert_eq!(free.first(), Some(5));
        free.note(Some(5));
        assert_eq!(free.first(), Some(7));
        let mut last = Free::new(Some(u64::MAX - 1));
        last.note(Some(u64::MAX - 1));
        assert_eq!(last.first(), Some(u64::MAX));
        last.note(Some(u64::MAX));
        assert_eq!(last.first(), None);
        assert_eq!(Free::new(u64::MAX.checked_add(1)).first(), None);
    }

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    const NAMESPACES: &str = concat!(
        r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
        r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
        r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" "#,
        r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#
    );
    const KINDS: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

    /// Four paragraphs of text and a header whose drawing has id 40; the main part has
    /// no relationship but the header's.
    fn document() -> Document {
        let body: String = (1..=4)
            .map(|index| format!("<w:p><w:r><w:t>Figure {index}.</w:t></w:r></w:p>"))
            .collect();
        with_body(&body)
    }

    /// A document whose main part holds `body`, beside the header of [`document`].
    fn with_body(body: &str) -> Document {
        let header = format!(
            r#"<w:hdr xmlns:w="{W}" {NAMESPACES}><w:p><w:r><w:drawing><wp:inline><wp:docPr id="40" name="Logo"/></wp:inline></w:drawing></w:r></w:p></w:hdr>"#
        );
        let parts = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_owned(),
            ),
            (
                "_rels/.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{KINDS}officeDocument" Target="word/document.xml"/></Relationships>"#
                ),
            ),
            (
                "word/document.xml",
                format!(r#"<w:document xmlns:w="{W}" {NAMESPACES}><w:body>{body}</w:body></w:document>"#),
            ),
            (
                "word/_rels/document.xml.rels",
                format!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{KINDS}header" Target="header1.xml"/></Relationships>"#
                ),
            ),
            ("word/header1.xml", header),
        ];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            zip.start_file(name, crate::package::deflated())
                .expect("an entry starts");
            zip.write_all(xml.as_bytes()).expect("an entry is written");
        }
        Document::open(zip.finish().expect("the archive is finished").into_inner()).expect("opens")
    }

    /// The media name, relationship id and drawing id the next picture of the batch that
    /// `journal` records would take, which asking does not change.
    fn names(document: &Document, journal: &mut Journal) -> (String, String, u64) {
        let (media, _) = document
            .media_name(Format::Png, journal)
            .expect("a media name");
        let relationship = document.new_relationship_id(journal).expect("an id");
        let drawing = document.next_drawing_id(journal).expect("an id");
        (media, relationship, drawing)
    }

    /// The names the batch keeps are those a batch reading the document afresh gives.
    #[track_caller]
    fn assert_followed(document: &Document, journal: &mut Journal) -> (String, String, u64) {
        let kept = names(document, journal);
        assert_eq!(kept, names(document, &mut Journal::new()));
        kept
    }

    /// Which of the media numbers, relationship ids and drawing ids the batch that
    /// `journal` records still keeps once it follows its edits, before anything is read
    /// again.
    fn kept(document: &Document, journal: &mut Journal) -> [bool; 3] {
        let (ids, _) = document.picture_ids(journal).expect("follows");
        let kept = [
            ids.media.is_some(),
            ids.relationship_ids.is_some(),
            ids.drawings.is_some(),
        ];
        journal.pictures = Some(ids);
        kept
    }

    fn at(text: &str) -> Address {
        text.parse().expect("an address")
    }

    fn insert(document: &mut Document, index: usize, journal: &mut Journal) {
        let picture = Picture::new(include_bytes!(
            "../../../tests/fixtures/word-like/word/media/image1.png"
        ));
        document
            .insert_picture_recorded(
                &at(&format!("p{index}")),
                &format!("Figure {index}."),
                &picture,
                journal,
            )
            .expect("inserts");
    }

    /// Every kind of record that changes what names a picture is followed, and only what
    /// could free a name drops it: after each step, the names the batch keeps are those a
    /// fresh reading gives, and those it should keep are still kept. The steps insert
    /// pictures, write a media part no relationship names and remove it, give numbers an
    /// `Override` by writing the content types part whole and by adding to it, add
    /// relationships that take the next id and number or name a story, write a story, take
    /// a drawing out of the paragraph with the largest id, delete a paragraph without it
    /// and one with it, and write the relationships part whole.
    #[test]
    fn the_names_a_batch_keeps_follow_its_edits() {
        let mut document = document();
        let mut journal = Journal::new();
        let free = |document: &Document, journal: &mut Journal| assert_followed(document, journal);
        assert_eq!(
            free(&document, &mut journal),
            ("word/media/image1.png".to_owned(), "rId2".to_owned(), 41)
        );
        // The first picture writes the relationships part whole with its relationship
        // added, which frees nothing.
        insert(&mut document, 1, &mut journal);
        assert_eq!(kept(&document, &mut journal), [true; 3]);
        insert(&mut document, 2, &mut journal);
        assert_eq!(
            free(&document, &mut journal),
            ("word/media/image3.png".to_owned(), "rId4".to_owned(), 43)
        );

        // A part no relationship names takes its number, and frees it when removed.
        document
            .set_part("word/media/image3.png", b"x".to_vec(), &mut journal)
            .expect("sets");
        assert_eq!(free(&document, &mut journal).0, "word/media/image4.png");
        document
            .remove_part("word/media/image3.png", &mut journal)
            .expect("removes");
        assert_eq!(free(&document, &mut journal).0, "word/media/image3.png");
        let types = document.content_types().expect("content types");
        let overridden = types
            .ensured(&[("word/media/image3.png", "image/x-png")])
            .expect("an override");
        document
            .set_part(content_types::PART, overridden, &mut journal)
            .expect("sets");
        assert_eq!(kept(&document, &mut journal), [false, true, true]);
        assert_eq!(free(&document, &mut journal).0, "word/media/image4.png");
        // An `Override` the batch adds, writing the part whole and then splicing, takes a
        // number and frees none.
        for number in [4, 5] {
            let name = format!("word/media/image{number}.png");
            document
                .ensure_content_types(&[(name.as_str(), "image/x-png")], &mut journal)
                .expect("adds");
            assert_eq!(kept(&document, &mut journal), [true; 3]);
        }
        assert_eq!(free(&document, &mut journal).0, "word/media/image6.png");

        // Relationships added in place take ids and numbers, and a new story counts.
        let (relationships_part, _) = relationships::part_of(&document.main);
        let header = format!(
            r#"<w:hdr xmlns:w="{W}" {NAMESPACES}><w:p><w:r><w:drawing><wp:inline><wp:docPr id="90" name="Seal"/></wp:inline></w:drawing></w:r></w:p></w:hdr>"#
        );
        document
            .set_part("word/header2.xml", header.into_bytes(), &mut journal)
            .expect("sets");
        let added = [
            ("rId4".to_owned(), "header2.xml".to_owned()),
            ("rId6".to_owned(), "media/image6.png".to_owned()),
        ];
        document
            .add_relationships(
                &relationships_part,
                &format!("{KINDS}header"),
                &added,
                false,
                &mut journal,
            )
            .expect("adds");
        assert_eq!(
            free(&document, &mut journal),
            ("word/media/image7.png".to_owned(), "rId5".to_owned(), 91)
        );
        // A story written anew counts with its new ids.
        let header = format!(
            r#"<w:hdr xmlns:w="{W}" {NAMESPACES}><w:p><w:r><w:t>Plain</w:t></w:r></w:p></w:hdr>"#
        );
        document
            .set_part("word/header2.xml", header.into_bytes(), &mut journal)
            .expect("sets");
        assert_eq!(free(&document, &mut journal).2, 43);

        // The paragraph with the largest drawing id loses its drawing, then the other
        // paragraph with a picture is deleted.
        let id = document.block_paragraphs(&at("p2")).expect("a block")[0];
        document
            .edit_paragraph(&at("p2"), id, &mut journal, |tree, text, _| {
                let drawing = tree
                    .walk(|_| false)
                    .into_iter()
                    .find(|&node| {
                        tree.name(node)
                            .is_some_and(|name| tree.xot.local_name_str(name) == "drawing")
                    })
                    .expect("the picture's drawing");
                tree.xot.remove(drawing).expect("a drawing can be removed");
                Ok(text.text.clone())
            })
            .expect("edits");
        assert_eq!(free(&document, &mut journal).2, 42);
        document
            .delete_recorded(&at("p2"), &mut journal)
            .expect("deletes");
        assert_eq!(kept(&document, &mut journal), [true; 3]);
        assert_eq!(free(&document, &mut journal).2, 42);
        document
            .delete_recorded(&at("p1"), &mut journal)
            .expect("deletes");
        assert_eq!(free(&document, &mut journal).2, 41);

        // The relationships part written whole, as the document has it, frees the ids its
        // relationships took; the media parts written and the `Override` elements stay,
        // and so do their numbers.
        let original = document
            .package
            .read_part(&relationships_part)
            .expect("the relationships part");
        document
            .set_part(&relationships_part, original, &mut journal)
            .expect("sets");
        assert_eq!(
            free(&document, &mut journal),
            ("word/media/image6.png".to_owned(), "rId2".to_owned(), 41)
        );
    }

    /// A row deleted whole drops the drawing ids of the paragraphs the batch edited in it,
    /// as a deleted block does: deleting the row whose paragraph holds the largest frees it.
    #[test]
    fn a_deleted_row_frees_the_drawing_ids_of_its_edited_paragraphs() {
        let row = |index: usize| {
            format!("<w:tr><w:tc><w:p><w:r><w:t>Figure {index}.</w:t></w:r></w:p></w:tc></w:tr>")
        };
        let mut document = with_body(&format!(
            "<w:tbl>{}{}</w:tbl><w:p><w:r><w:t>Figure 3.</w:t></w:r></w:p>",
            row(1),
            row(2)
        ));
        let mut journal = Journal::new();
        let picture = Picture::new(include_bytes!(
            "../../../tests/fixtures/word-like/word/media/image1.png"
        ));
        document
            .insert_picture_recorded(&at("t1.r2.c1.p1"), "Figure 2.", &picture, &mut journal)
            .expect("inserts");
        assert_eq!(assert_followed(&document, &mut journal).2, 42);
        document
            .delete_recorded(&at("t1.r2"), &mut journal)
            .expect("deletes the row");
        assert_eq!(kept(&document, &mut journal), [true, true, false]);
        assert_eq!(assert_followed(&document, &mut journal).2, 41);
    }
}
