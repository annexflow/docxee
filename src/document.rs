//! A WordprocessingML document: the main part indexed for reading, edited one paragraph
//! at a time.

mod address;
mod batch;
mod block_style;
mod blocks;
mod builtin_styles;
mod changes;
mod content_types;
mod delete;
mod edit;
mod extract;
mod fill;
mod format;
mod grid;
mod image_size;
mod index;
#[cfg(feature = "markdown")]
mod insert;
mod inserted;
mod names;
mod paragraph;
mod paragraph_style;
mod part_xml;
mod parts;
mod picture;
mod relationships;
mod replace;
mod row;
mod search;
mod styles;
mod tracking;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::io::{self, BufReader, Read, Write};
use std::sync::OnceLock;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use self::block_style::StyleNames;
use self::edit::ReadAhead;
use self::index::{Index, IndexError};
use self::parts::Held;
use self::styles::{FirstReading, Hiding, StylesError};
use crate::error::ArchiveError;
use crate::package::{Archive, Content};
use crate::xml::{ScanError, Scanned, Scanner, Space, skip_byte_order_mark};
use crate::{Limits, OpenError, Package, SaveError, XmlError};

pub use self::address::{Address, ParseAddressError};
pub use self::batch::{Edit, Revision};
pub use self::block_style::BlockStyle;
pub use self::blocks::{Block, BlockKind, Blocks, Match, Matches};
pub use self::builtin_styles::ParagraphStyle;
pub use self::changes::MarkChange;
pub use self::extract::{Extracted, extract_text, extract_text_to_string};
pub use self::format::Format;
pub use self::grid::GridPlace;
pub use self::inserted::Position;
pub use self::picture::Picture;
pub use self::tracking::{Tracking, TrackingError};

/// Package relationships part, where the main document is named.
const PACKAGE_RELATIONSHIPS: &str = "_rels/.rels";

/// Size of the buffer a streaming pass reads the main part through.
const MAIN_BUFFER: usize = 64 * 1024;

/// A DOCX document opened for lossless editing.
///
/// Opening indexes the main document part (usually `word/document.xml`) in one streaming
/// pass: its block structure, and the text and byte range of every block. Neither a tree
/// of the document nor the decompressed part is kept; an edit streams out and parses only
/// the paragraph it changes. [`Document::save`] writes the main part anew only if an edit
/// changed it, as the original bytes with the edited paragraphs and the inserted blocks
/// spliced in and the deleted blocks cut out, and copies every part no edit changed from
/// the source archive.
///
/// ```
/// # fn run(bytes: Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
/// let mut document = docxee::Document::open(bytes)?;
/// for block in document.blocks() {
///     println!("{} {}", block.address(), block.text());
/// }
/// document.replace_text(&"p1".parse()?, "Draft", "Final")?;
/// let edited: Vec<u8> = document.save()?;
/// # Ok(()) }
/// ```
pub struct Document {
    package: Package,
    /// Name of the main part, as the archive spells it.
    main: String,
    index: Index,
    /// XML of edited paragraphs by paragraph index: those the part had, in document order,
    /// then the inserted ones.
    edits: BTreeMap<usize, String>,
    /// Byte ranges of the original main part that deleted blocks took up, by start. They
    /// neither overlap one another nor an edited paragraph: deleting a block drops the
    /// edits and deletions inside it.
    removed: BTreeMap<usize, usize>,
    /// Offsets of the original main part where blocks were inserted; see `inserted.rs`.
    inserted: BTreeSet<usize>,
    /// The serial number the next inserted table or row takes.
    serials: u64,
    /// Bytes of parts other than the main part that edits replaced or added, and `None`
    /// for a part an edit removed, by the name the archive spells them with, or the name
    /// they were added under.
    parts: BTreeMap<String, Option<Vec<u8>>>,
    /// What `parts` changes of the archive's totals; see `parts.rs`.
    held: Held,
    /// The names in `parts` of the parts the archive lacks, by their names in lower case.
    added_names: HashMap<String, String>,
    /// Number of applied edits and batches; see [`Revision`].
    revision: u64,
    /// Which styles hide text.
    hiding: Hiding,
    /// The names of the paragraph styles that paragraphs name and of the default one, for
    /// the outline.
    style_names: StyleNames,
    /// Name of the styles part the main part's relationships name, as the archive spells
    /// it.
    styles: Option<String>,
    /// Style ids, in lower case, that the parts of the package as opened name; read when a
    /// style is first added (see `paragraph_style.rs`).
    referenced_styles: OnceLock<HashSet<String>>,
    /// The limits the document was opened with, which an edit keeps it within.
    limits: Limits,
    /// Size of the main part with the edited paragraphs in place of the old ones.
    main_size: u64,
    /// The properties of the original row a row was last copied from, which copying it
    /// again reuses instead of streaming the part up to it.
    row_template: Option<row::TemplateCache>,
    /// What a batch reads ahead for its fills while it is applied; empty otherwise. See
    /// `edit/read.rs`.
    read_ahead: ReadAhead,
    /// Who edits are recorded under as tracked changes, while tracking is on.
    tracking: Option<Tracking>,
    /// Where the ids of new tracked changes start and go on; see `tracking.rs`.
    change_ids: tracking::ChangeIds,
    /// Name of the settings part the main part's relationships name, as the archive spells
    /// it.
    settings_part: Option<String>,
    /// What the settings part asks about tracked changes, read on the first question.
    settings: OnceLock<tracking::Settings>,
}

impl Document {
    /// Opens a document with the default [`Limits`].
    ///
    /// The document keeps the bytes it is given: pass a `Vec<u8>` to hand them over
    /// without a copy.
    pub fn open(bytes: impl Into<Vec<u8>>) -> Result<Self, OpenError> {
        Self::open_with_limits(bytes, &Limits::default())
    }

    /// Opens a document, refusing it as soon as it breaks one of `limits`.
    ///
    /// Besides the package checks of [`Package::open_with_limits`], the package
    /// relationships and the main part are read by a streaming pass that enforces the
    /// nesting depth limit and refuses DTDs. Only these two parts are decompressed.
    pub fn open_with_limits(bytes: impl Into<Vec<u8>>, limits: &Limits) -> Result<Self, OpenError> {
        let package = Package::open_with_limits(bytes, limits)?;
        let archive = package.archive();
        let main = main_part_name(archive, limits)?;
        let (hiding, styles) = read_hiding(archive, &main, limits)?;
        let settings_part = tracking::settings_part(archive, &main, limits)?;
        let index = archive
            .stream_part(&main, |input| {
                let input = BufReader::with_capacity(MAIN_BUFFER, input);
                Ok(Index::build(input, limits, &hiding))
            })
            .map_err(|error| corrupt_part(&main, error))?
            .map_err(|error| index_failure(archive, &main, error))?;
        check_length(archive, &main, index.length)?;
        let style_names = match &styles {
            Some(name) => stream_styles(archive, name, |input| {
                styles::read_names(input, limits, |id| index.styles.contains(id))
            })?,
            None => StyleNames::default(),
        };
        Ok(Self {
            main_size: index.length,
            package,
            main,
            index,
            edits: BTreeMap::new(),
            removed: BTreeMap::new(),
            inserted: BTreeSet::new(),
            serials: 0,
            parts: BTreeMap::new(),
            held: Held::default(),
            added_names: HashMap::new(),
            revision: 0,
            hiding,
            style_names,
            styles,
            referenced_styles: OnceLock::new(),
            limits: *limits,
            row_template: None,
            read_ahead: ReadAhead::default(),
            tracking: None,
            change_ids: tracking::ChangeIds::default(),
            settings_part,
            settings: OnceLock::new(),
        })
    }

    /// The package the document was opened from, with every part as it was read.
    ///
    /// Edits live in the document; every part here keeps its original bytes until
    /// [`Document::save`] writes a new package.
    pub fn package(&self) -> &Package {
        &self.package
    }

    /// Name of the main document part, such as `word/document.xml`.
    pub fn main_part_name(&self) -> &str {
        &self.main
    }

    /// Whether an edit has changed the document since it was opened.
    pub fn is_edited(&self) -> bool {
        self.main_is_edited() || !self.parts.is_empty()
    }

    /// Whether an edit has changed the main part. An inserted block has paragraphs, which
    /// are kept as edited ones are.
    fn main_is_edited(&self) -> bool {
        !self.edits.is_empty() || !self.removed.is_empty()
    }

    /// Writes the document as DOCX bytes.
    ///
    /// Without edits every part, the main part included, is copied from the source
    /// archive. After an edit the main part is written as its original bytes with the
    /// edited paragraphs in place of the old ones, the inserted blocks in their places and
    /// the deleted blocks left out, a part
    /// an edit changed is written in its place, a part an edit added comes after the last
    /// one, and a part an edit removed is left out. The rest is copied without
    /// recompression.
    pub fn save(&self) -> Result<Vec<u8>, SaveError> {
        let mut parts = Vec::with_capacity(self.parts.len() + 1);
        if self.main_is_edited() {
            let main = Box::new(|out: &mut dyn Write| {
                self.package
                    .stream_part(&self.main, |input| self.splice(input, out))
                    .map_err(io::Error::other)
            });
            parts.push((self.main.as_str(), Content::Stream(main)));
        }
        parts.extend(self.parts.iter().map(|(name, held)| {
            let content = match held {
                Some(bytes) => Content::Bytes(bytes),
                None => Content::Removed,
            };
            (name.as_str(), content)
        }));
        self.package.save_with(parts)
    }

    /// Copies the original main part from `input` to `out`, writing each edited paragraph
    /// in place of its original bytes and the inserted blocks where they stand, and
    /// leaving out the bytes of deleted blocks.
    fn splice(&self, input: &mut dyn Read, out: &mut dyn Write) -> io::Result<()> {
        // Inserted paragraphs are written with the blocks inserted around them.
        let mut edits = self
            .edits
            .range(..self.index.opened)
            .map(|(&id, xml)| (self.index.paragraphs[id].range.clone(), xml.as_str()))
            .peekable();
        let mut removed = self
            .removed
            .iter()
            .map(|(&start, &end)| (start..end, ""))
            .peekable();
        let mut points = self.inserted.iter().copied().peekable();
        let mut position = 0;
        loop {
            // Each is in document order, and no two ranges overlap: take the earliest. An
            // insertion point comes before a range that starts there, as blocks inserted
            // before a block do.
            let next = [
                points.peek().copied(),
                edits.peek().map(|(range, _)| range.start),
                removed.peek().map(|(range, _)| range.start),
            ]
            .into_iter()
            .enumerate()
            .filter_map(|(source, start)| Some((start?, source)))
            .min();
            let (range, xml) = match next {
                None => break,
                Some((point, 0)) => {
                    points.next();
                    // A point inside a deleted block went with it.
                    if point >= position {
                        copy_exact(input, out, (point - position) as u64)?;
                        position = point;
                        self.write_inserted(point, out)?;
                    }
                    continue;
                }
                Some((_, 1)) => edits.next(),
                Some(_) => removed.next(),
            }
            .expect("the source peeked has an item");
            copy_exact(input, out, (range.start - position) as u64)?;
            edit::skip(input, range.len() as u64)?;
            out.write_all(xml.as_bytes())?;
            position = range.end;
        }
        io::copy(input, out)?;
        Ok(())
    }
}

impl fmt::Debug for Document {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Document")
            .field("main", &self.main)
            .field("paragraphs", &self.index.paragraphs.len())
            .field("edited_paragraphs", &self.edits.len())
            .field("deleted_blocks", &self.removed.len())
            .field("insertion_points", &self.inserted.len())
            .field("edited_parts", &self.parts.len())
            .finish_non_exhaustive()
    }
}

/// `text` with its `%XX` escapes decoded, or as it is when they do not decode to UTF-8.
fn percent_decode(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.contains('%') {
        return text.into();
    }
    let bytes = text.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let escaped = (bytes[index] == b'%')
            .then(|| bytes.get(index + 1..index + 3))
            .flatten()
            .and_then(|hex| std::str::from_utf8(hex).ok())
            .and_then(|hex| u8::from_str_radix(hex, 16).ok());
        match escaped {
            Some(byte) => {
                decoded.push(byte);
                index += 3;
            }
            None => {
                decoded.push(bytes[index]);
                index += 1;
            }
        }
    }
    String::from_utf8(decoded).map_or(text.into(), Into::into)
}

/// Copies exactly `count` bytes.
fn copy_exact(input: &mut dyn Read, out: &mut dyn Write, count: u64) -> io::Result<()> {
    let copied = io::copy(&mut input.take(count), out)?;
    if copied != count {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

/// Finds the main document part through the package relationships: the `officeDocument`
/// relationship, in transitional and strict conformance alike.
fn main_part_name(archive: Archive<'_>, limits: &Limits) -> Result<String, OpenError> {
    let target = relationship_target(archive, PACKAGE_RELATIONSHIPS, &OFFICE_DOCUMENT, limits)?
        .ok_or(OpenError::NoMainDocument)?;
    let name = resolve_target("", &target).ok_or_else(|| OpenError::MissingPart {
        name: target.clone(),
    })?;
    archive
        .canonical_name(&name)
        .map(str::to_owned)
        .ok_or(OpenError::MissingPart { name })
}

/// The refusal of main part `main` of `archive` whose index pass stopped with `error`.
/// Paragraphs that name more distinct style ids than docxee numbers refuse it as too
/// large, as a styles part naming too many is, with how far it was read as the limit.
fn index_failure(archive: Archive<'_>, main: &str, error: IndexError) -> OpenError {
    match error {
        IndexError::Xml(error) => OpenError::Xml {
            name: main.to_owned(),
            error,
        },
        IndexError::Io(error) => corrupt_part(main, ArchiveError::io(error)),
        IndexError::NotWordDocument => OpenError::NotWordDocument {
            name: main.to_owned(),
        },
        IndexError::TooManyStyleIds { read } => OpenError::PartTooLarge {
            name: main.to_owned(),
            size: archive.declared_size(main).unwrap_or(read),
            limit: read,
        },
        IndexError::BlockInsideChange { element } => OpenError::BlockInsideChange {
            name: main.to_owned(),
            element: format!("w:{element}"),
        },
    }
}

/// Refuses a part `name` that decompressed to `length` bytes when the archive declares
/// another size: the stream stops one byte past the declared size, so a longer part reads
/// as one byte longer.
fn check_length(archive: Archive<'_>, name: &str, length: u64) -> Result<(), OpenError> {
    let declared = archive.declared_size(name).unwrap_or(0);
    if length == declared {
        return Ok(());
    }
    Err(corrupt_part(
        name,
        ArchiveError::io(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("decompresses to {length} bytes, {declared} declared"),
        )),
    ))
}

fn corrupt_part(name: &str, error: ArchiveError) -> OpenError {
    OpenError::CorruptPart {
        name: name.to_owned(),
        error,
    }
}

/// The relationship type of the main document, transitional and strict.
const OFFICE_DOCUMENT: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument",
];

/// The relationship type of a styles part, transitional and strict.
const STYLES: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/styles",
];

/// Reads the styles part of the main part, if it has one, for what its styles hide, a
/// second time when the first reading asks for it, and returns it with the part's name.
fn read_hiding(
    archive: Archive<'_>,
    main: &str,
    limits: &Limits,
) -> Result<(Hiding, Option<String>), OpenError> {
    let (relationships, directory) = relationships::part_of(main);
    if archive.canonical_name(&relationships).is_none() {
        return Ok((Hiding::default(), None));
    }
    let Some(target) = relationship_target(archive, &relationships, &STYLES, limits)? else {
        return Ok((Hiding::default(), None));
    };
    // A styles part that is named but cannot be found refuses the document: reading on
    // without it would show text its styles hide.
    let name = resolve_target(&directory, &target).ok_or_else(|| OpenError::MissingPart {
        name: target.clone(),
    })?;
    let name = archive
        .canonical_name(&name)
        .ok_or(OpenError::MissingPart { name })?;
    let (first, length) = stream_styles(archive, name, |input| Hiding::read(input, limits))?;
    check_length(archive, name, length)?;
    let hiding = match first {
        FirstReading::Done(hiding) => *hiding,
        FirstReading::Again(second) => {
            stream_styles(archive, name, |input| second.read(input, limits))?
        }
    };
    Ok((hiding, Some(name.to_owned())))
}

/// Streams styles part `name` to `read` through a buffer of 64 KiB. A part that names more
/// style ids than docxee numbers is refused as too large, with how far it was read as the
/// limit.
fn stream_styles<T>(
    archive: Archive<'_>,
    name: &str,
    read: impl FnOnce(BufReader<&mut dyn Read>) -> Result<T, StylesError>,
) -> Result<T, OpenError> {
    archive
        .stream_part(name, |input| {
            Ok(read(BufReader::with_capacity(64 * 1024, input)))
        })
        .map_err(|error| corrupt_part(name, error))?
        .map_err(|error| match error {
            StylesError::Scan(error) => scan_failure(name, error),
            StylesError::TooManyStyles { read } => OpenError::PartTooLarge {
                name: name.to_owned(),
                size: archive.declared_size(name).unwrap_or(read),
                limit: read,
            },
        })
}

/// The target of the internal relationship in part `relationships` whose type is one of
/// `kinds`, compared whole: a type that only ends like a known one names some other
/// relationship. More than one such relationship is refused, since readers could pick
/// different ones.
fn relationship_target(
    archive: Archive<'_>,
    relationships: &str,
    kinds: &[&str],
    limits: &Limits,
) -> Result<Option<String>, OpenError> {
    let relationships_error = |error: XmlError| OpenError::Xml {
        name: relationships.to_owned(),
        error,
    };
    let bytes = archive.read_part(relationships)?;
    let mut text = bytes.as_slice();
    skip_byte_order_mark(&mut text).map_err(|error| scan_failure(relationships, error))?;
    let mut scanner = Scanner::new(text, limits);
    let mut target = None;
    loop {
        let Scanned { space, event, .. } = scanner
            .next()
            .map_err(|error| scan_failure(relationships, error))?;
        match event {
            Event::Start(element) | Event::Empty(element)
                if space == Space::Relationships
                    && element.local_name().as_ref() == "Relationship" =>
            {
                let value = |name| attribute(&element, name).map_err(relationships_error);
                let Some(kind) = value("Type")? else {
                    continue;
                };
                if !kinds.contains(&kind.as_str())
                    || value("TargetMode")?.as_deref() == Some("External")
                {
                    continue;
                }
                if target.is_some() {
                    return Err(OpenError::AmbiguousRelationship {
                        part: relationships.to_owned(),
                        kind: kind.rsplit('/').next().unwrap_or_default().to_owned(),
                    });
                }
                target = Some(value("Target")?.unwrap_or_default());
            }
            Event::Eof => return Ok(target),
            _ => {}
        }
    }
}

/// The part a relationship target names: relative to `directory` (the source part's
/// folder, with its trailing `/`), or to the package root when it starts with `/`; `None`
/// when the target cannot name a part.
///
/// The target is a URI: a fragment or query is dropped and each segment's `%XX` escapes
/// are decoded, as a reader that follows the relationship would. A segment that decodes to
/// a separator, an empty segment, and `..` above the package root name no part.
fn resolve_target(directory: &str, target: &str) -> Option<String> {
    let target = target.split(['#', '?']).next().unwrap_or_default();
    let (base, relative) = match target.strip_prefix('/') {
        Some(absolute) => ("", absolute),
        None => (directory, target),
    };
    let mut segments: Vec<String> = base
        .split('/')
        .filter(|segment| !segment.is_empty())
        .map(str::to_owned)
        .collect();
    for segment in relative.split('/') {
        let segment = percent_decode(segment);
        match segment.as_ref() {
            "" => return None,
            "." => {}
            ".." => {
                segments.pop()?;
            }
            segment if segment.contains(['/', '\\']) => return None,
            segment => segments.push(segment.to_owned()),
        }
    }
    Some(segments.join("/"))
}

fn scan_failure(name: &str, error: ScanError) -> OpenError {
    match error {
        ScanError::Xml(error) => OpenError::Xml {
            name: name.to_owned(),
            error,
        },
        ScanError::Io(error) => OpenError::CorruptPart {
            name: name.to_owned(),
            error: ArchiveError::io(error),
        },
    }
}

/// Value of an unprefixed attribute.
fn attribute(element: &BytesStart<'_>, name: &str) -> Result<Option<String>, XmlError> {
    let malformed = |error: &dyn fmt::Display| XmlError::Malformed {
        message: error.to_string(),
    };
    let Some(attribute) = element.try_get_attribute(name).map_err(|e| malformed(&e))? else {
        return Ok(None);
    };
    let value = attribute
        .normalized_value(XmlVersion::Implicit1_0)
        .map_err(|e| malformed(&e))?;
    Ok(Some(value.into_owned()))
}
