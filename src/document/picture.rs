//! Pictures: an inline picture inserted after a fragment of text, and the file behind an
//! existing picture replaced.
//!
//! A picture's file is a media part beside the main part, named by a relationship of the
//! main part and given its content type by the content types part. Those two parts are
//! changed by splicing one element in or one value over, never reserialized.

mod drawing;
mod locate;
mod replace;

use std::collections::HashSet;
use std::io::{BufRead, BufReader};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use self::drawing::Drawing;
use super::address::Address;
use super::content_types::{self, ContentTypes};
use super::edit::Journal;
use super::image_size::{Format, Header};
use super::relationships::{self, IMAGE, Relationships};
use super::{Document, resolve_target, search};
use crate::xml::{ScanError, Scanned, Scanner, Space, skip_byte_order_mark};
use crate::{EditError, Limits};

/// A picture to insert with [`Document::insert_picture`]: the bytes of a PNG, JPEG or GIF
/// file, the text that describes it to a reader who cannot see it, and the width to show
/// it at.
///
/// ```
/// # fn run() -> Result<(), Box<dyn std::error::Error>> {
/// let picture = docxee::Picture::new(std::fs::read("chart.png")?)
///     .with_description("Revenue by quarter, rising from 4 to 7 million")
///     .with_width(360.0);
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Picture {
    bytes: Vec<u8>,
    description: String,
    width: Option<f64>,
}

impl Picture {
    /// A picture of the file `bytes`, without a description, shown at the size its header
    /// gives: its pixels at its resolution, or at 96 DPI when it names none.
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self {
            bytes: bytes.into(),
            description: String::new(),
            width: None,
        }
    }

    /// The picture with `description` as its alternative text (`wp:docPr/@descr`), which
    /// screen readers read out in its place.
    #[must_use]
    pub fn with_description(mut self, description: impl Into<String>) -> Self {
        self.description = description.into();
        self
    }

    /// The picture shown `points` wide, its height following its aspect ratio. A width
    /// that is not a positive number refuses the insertion.
    #[must_use]
    pub fn with_width(mut self, points: f64) -> Self {
        self.width = Some(points);
        self
    }

    /// The bytes of the picture's file.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The alternative text, empty when there is none.
    pub fn description(&self) -> &str {
        &self.description
    }

    /// The width to show the picture at, in points, if one was given.
    pub fn width(&self) -> Option<f64> {
        self.width
    }
}

/// Pictures are equal when their files, descriptions and widths are; widths compare by
/// their bits, so that equality stays an equivalence.
impl PartialEq for Picture {
    fn eq(&self, other: &Self) -> bool {
        self.bytes == other.bytes
            && self.description == other.description
            && self.width.map(f64::to_bits) == other.width.map(f64::to_bits)
    }
}

impl Eq for Picture {}

/// The namespaces and relationship type a picture is written with, by conformance class.
struct Vocabulary {
    wp: &'static str,
    a: &'static str,
    pic: &'static str,
    r: &'static str,
    image: &'static str,
}

impl Vocabulary {
    const TRANSITIONAL: Self = Self {
        wp: "http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing",
        a: "http://schemas.openxmlformats.org/drawingml/2006/main",
        pic: "http://schemas.openxmlformats.org/drawingml/2006/picture",
        r: "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
        image: IMAGE[0],
    };
    const STRICT: Self = Self {
        wp: "http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing",
        a: "http://purl.oclc.org/ooxml/drawingml/main",
        pic: "http://purl.oclc.org/ooxml/drawingml/picture",
        r: "http://purl.oclc.org/ooxml/officeDocument/relationships",
        image: IMAGE[1],
    };

    /// The vocabulary of a document whose WordprocessingML namespace is `word`.
    fn of(word: &str) -> &'static Self {
        if Space::WordStrict.word_uri() == Some(word) {
            &Self::STRICT
        } else {
            &Self::TRANSITIONAL
        }
    }
}

/// Last segments of the relationship types of the parts besides the main part whose
/// drawings share its drawing ids.
const STORIES: [&str; 5] = ["header", "footer", "footnotes", "endnotes", "comments"];

/// The id of a drawing element that must be unique in the document: `docPr` or `cNvPr` in
/// any namespace, which takes in `wp:docPr`, `pic:cNvPr` and their kin in shapes. `None`
/// for any other element, or an id that is not a number; one too large for `u64` reads
/// as `u64::MAX`.
pub(super) fn drawing_id(element: &BytesStart<'_>) -> Option<u64> {
    if !matches!(element.local_name().as_ref(), "docPr" | "cNvPr") {
        return None;
    }
    let attribute = element.try_get_attribute("id").ok()??;
    let value = attribute.normalized_value(XmlVersion::Implicit1_0).ok()?;
    let value = value.trim_matches(|c: char| c.is_ascii_whitespace());
    let digits = value.strip_prefix('+').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(digits.parse().unwrap_or(u64::MAX))
}

impl Document {
    /// Inserts `picture` inline, in a run of its own right after the only occurrence of
    /// `after` in the block at `address`.
    ///
    /// `after` is found as [`Document::replace_text`] finds a fragment. When it ends
    /// inside a run, the run is split there and both halves keep its properties; the
    /// picture's run takes them too, so that it shows where the text before it shows. The
    /// picture adds no text: [`Document::block_text`] reads the same before and after.
    ///
    /// The picture is shown `picture`'s width wide with the height following its aspect
    /// ratio, or at its pixels and the resolution its header names, 96 DPI when it names
    /// none. Its file becomes a new part `media/image<N>.png` (`.jpeg`, `.gif`) beside the
    /// main part, with the smallest `N` that no part uses, named by a new relationship of
    /// the main part. The relationships and content types parts gain one element each,
    /// every other byte of them kept; the relationships part is created when the main part
    /// has none, and a content type is added only when the package has none for the
    /// extension. The drawing's id is larger than any drawing id of the main part, its
    /// headers, footers, notes and comments, and the drawing declares the namespaces it
    /// uses that are not in scope.
    ///
    /// The edit is refused, and the document left unchanged, when the file is not PNG,
    /// JPEG or GIF ([`EditError::UnsupportedPicture`]), its header does not give its size
    /// ([`EditError::MalformedPicture`]), the size is not one DrawingML can hold
    /// ([`EditError::InvalidPictureSize`]), the description holds a character XML does
    /// not allow, `after` is empty, absent or occurs more than once, the insertion point
    /// lies inside a hyperlink, a tracked change, a content control, a field or other
    /// markup around runs ([`EditError::InsideBoundary`]), or the new parts would break
    /// the limits the document was opened with.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// let chart = docxee::Picture::new(std::fs::read("chart.png")?).with_width(360.0);
    /// document.insert_picture(&"p3".parse()?, "as shown below:", &chart)?;
    /// # Ok(()) }
    /// ```
    pub fn insert_picture(
        &mut self,
        address: &Address,
        after: &str,
        picture: &Picture,
    ) -> Result<(), EditError> {
        self.run_alone(|document, journal| {
            document.insert_picture_recorded(address, after, picture, journal)
        })
    }

    /// Inserts a picture as [`Document::insert_picture`] does, recording in `journal` what
    /// the edit overwrote so that a batch can undo it.
    pub(super) fn insert_picture_recorded(
        &mut self,
        address: &Address,
        after: &str,
        picture: &Picture,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let header = Header::read(&picture.bytes)?;
        let extent = header.extent(picture.width)?;
        check_characters(&picture.description, true)?;
        let after = search::line_feeds(after);
        if after.is_empty() {
            return Err(EditError::EmptyFragment);
        }
        check_characters(&after, false)?;
        let (id, end) = self.only_occurrence(address, &after)?;

        let (relationships_name, directory) = relationships::part_of(&self.main);
        let relationships = self.relationships(&relationships_name)?;
        let types = self.content_types()?;
        let (media, target) = self.media_name(&directory, header.format, &relationships, &types);
        let relationship = relationships.unused_id();
        let vocabulary = Vocabulary::of(self.index.word);
        let drawing = Drawing {
            vocabulary,
            id: self.next_drawing_id(&relationships, &directory)?,
            name: target.rsplit('/').next().unwrap_or(&target),
            description: &picture.description,
            relationship: &relationship,
            extent,
        };
        self.edit_paragraph(address, id, journal, |tree, text, visibility| {
            tree.insert_drawing(text, end, visibility, &drawing)
                .map_err(|boundary| EditError::InsideBoundary {
                    address: address.clone(),
                    boundary,
                })?;
            Ok(text.text.clone())
        })?;

        self.set_part(&media, picture.bytes.clone(), journal)?;
        let added = relationships.with_relationship(&relationship, vocabulary.image, &target);
        self.set_part(&relationships_name, added, journal)?;
        let mut typed = vec![(media.as_str(), header.format.content_type())];
        if !relationships.exists() {
            typed.push((relationships_name.as_str(), relationships::CONTENT_TYPE));
        }
        if let Some(bytes) = types.ensured(&typed) {
            self.set_part(content_types::PART, bytes, journal)?;
        }
        Ok(())
    }

    /// The paragraph that holds the only occurrence of `fragment` in the block at
    /// `address`, and the offset in its text where the occurrence ends.
    fn only_occurrence(
        &self,
        address: &Address,
        fragment: &str,
    ) -> Result<(usize, usize), EditError> {
        let paragraphs = self
            .block_paragraphs(address)
            .ok_or_else(|| EditError::NoSuchBlock {
                address: address.clone(),
            })?;
        let mut hits = Vec::new();
        for id in paragraphs {
            let text = search::line_feeds_in_text(&self.index.paragraphs[id].text);
            for start in search::occurrences(&text, fragment) {
                hits.push((id, start + fragment.len()));
            }
        }
        match hits[..] {
            [] => Err(EditError::FragmentNotFound {
                address: address.clone(),
            }),
            [hit] => Ok(hit),
            _ => Err(EditError::FragmentAmbiguous {
                address: address.clone(),
                occurrences: hits.len(),
            }),
        }
    }

    /// A name for a new media part in `format` beside the main part, and the target that
    /// names it from the main part: `media/image<N>.<extension>` with the smallest `N`
    /// that no part, `Override` or relationship of the main part uses with any extension,
    /// compared ignoring ASCII case.
    fn media_name(
        &self,
        directory: &str,
        format: Format,
        relationships: &Relationships,
        types: &ContentTypes,
    ) -> (String, String) {
        let prefix = format!("{directory}media/image").to_ascii_lowercase();
        let mut used = HashSet::new();
        let mut note = |name: &str| {
            let name = name.to_ascii_lowercase();
            if let Some((number, _)) = name
                .strip_prefix(&prefix)
                .and_then(|rest| rest.split_once('.'))
            {
                used.insert(number.to_owned());
            }
        };
        for name in self.part_names_now() {
            note(name);
        }
        for name in types.overridden() {
            note(&name);
        }
        for relationship in relationships.iter().filter(|candidate| !candidate.external) {
            if let Some(name) = resolve_target(directory, &relationship.target) {
                note(&name);
            }
        }
        let number = (1u64..)
            .find(|number| !used.contains(&number.to_string()))
            .expect("a package has fewer parts than there are numbers");
        let target = format!("media/image{number}.{}", format.extension());
        (format!("{directory}{target}"), target)
    }

    /// An id for a new drawing: one more than the largest drawing id of the main part as
    /// edits left it and of the headers, footers, notes and comments that `relationships`,
    /// the main part's, names.
    fn next_drawing_id(
        &self,
        relationships: &Relationships,
        directory: &str,
    ) -> Result<u64, EditError> {
        let mut largest = self.index.drawing_ids;
        for xml in self.edits.values() {
            largest = largest.max(fragment_drawing_ids(xml));
        }
        let mut seen = HashSet::new();
        for relationship in relationships.iter() {
            let is_story = [
                "http://schemas.openxmlformats.org/officeDocument/2006/relationships/",
                "http://purl.oclc.org/ooxml/officeDocument/relationships/",
            ]
            .iter()
            .filter_map(|base| relationship.kind.strip_prefix(base))
            .any(|kind| STORIES.contains(&kind));
            if !is_story || relationship.external {
                continue;
            }
            let Some(name) = resolve_target(directory, &relationship.target) else {
                continue;
            };
            if name.eq_ignore_ascii_case(&self.main)
                || !self.has_part(&name)
                || !seen.insert(name.to_ascii_lowercase())
            {
                continue;
            }
            largest = largest.max(self.part_drawing_ids(&name)?);
        }
        // Drawing ids are `xsd:unsignedInt`.
        if largest >= u64::from(u32::MAX) {
            return Err(EditError::UnusablePart {
                name: self.main.clone(),
                message: format!("its drawing ids reach {largest}, leaving none for a new one"),
            });
        }
        Ok(largest + 1)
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

/// Refuses characters outside the XML 1.0 `Char` production; a carriage return passes
/// only in an attribute value, where the serializer writes it as a reference.
fn check_characters(text: &str, attribute: bool) -> Result<(), EditError> {
    let allowed = |c: char| {
        matches!(c, '\t' | '\n' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
            || (attribute && c == '\r')
    };
    match text.chars().find(|&c| !allowed(c)) {
        Some(character) => Err(EditError::InvalidCharacter { character }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn id_of(xml: &str) -> Option<u64> {
        let mut reader = quick_xml::Reader::from_str(xml);
        match reader.read_event().expect("an element") {
            Event::Start(element) | Event::Empty(element) => drawing_id(&element),
            other => panic!("{other:?}"),
        }
    }

    /// Ids are read as `xsd:unsignedInt` reads them, in any namespace; anything else is no
    /// id, and an id past `u64` is the largest, so that no later id can equal it.
    #[test]
    fn drawing_ids_read_as_numbers() {
        assert_eq!(id_of(r#"<wp:docPr id="7" name="x"/>"#), Some(7));
        assert_eq!(id_of(r#"<pic:cNvPr id=" +12 "/>"#), Some(12));
        assert_eq!(id_of(r#"<wps:cNvPr id='0'/>"#), Some(0));
        assert_eq!(
            id_of(r#"<docPr id="99999999999999999999999"/>"#),
            Some(u64::MAX)
        );
        for xml in [
            r#"<wp:docPr id="-1"/>"#,
            r#"<wp:docPr id="1e3"/>"#,
            r#"<wp:docPr id=""/>"#,
            r#"<wp:docPr name="1"/>"#,
            r#"<wp:docPr x:id="5"/>"#,
            r#"<w:bookmarkStart w:id="5"/>"#,
        ] {
            assert_eq!(id_of(xml), None, "{xml}");
        }
    }
}
