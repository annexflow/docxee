//! A WordprocessingML document: the main part indexed for reading, edited one paragraph
//! at a time.

mod address;
mod batch;
mod blocks;
mod index;
mod names;
mod paragraph;
mod replace;
mod styles;

use std::collections::BTreeMap;
use std::fmt;
use std::io::{self, BufReader, Read, Write};

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use self::index::{Index, IndexError};
use self::styles::Hiding;
use crate::error::ArchiveError;
use crate::xml::{ScanError, Scanned, Scanner, Space};
use crate::{Limits, OpenError, Package, SaveError, XmlError};

pub use self::address::{Address, ParseAddressError};
pub use self::batch::{Edit, Revision};
pub use self::blocks::{Block, BlockKind, Blocks, Match, Matches};

/// Package relationships part, where the main document is named.
const PACKAGE_RELATIONSHIPS: &str = "_rels/.rels";

/// A DOCX document opened for lossless editing.
///
/// Opening indexes the main document part (usually `word/document.xml`) in one streaming
/// pass: its block structure, and the text and byte range of every paragraph. Neither a
/// tree of the document nor the decompressed part is kept; an edit streams out and parses
/// only the paragraph it changes. [`Document::save`] writes the main part anew only if an
/// edit changed it, as the original bytes with the edited paragraphs spliced in, and
/// copies every other part from the source archive.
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
    /// XML of edited paragraphs by paragraph index, in document order.
    edits: BTreeMap<usize, String>,
    /// Number of applied edits and batches; see [`Revision`].
    revision: u64,
    /// Which styles hide text.
    hiding: Hiding,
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
        let main = main_part_name(&package, limits)?;
        let hiding = read_hiding(&package, &main, limits)?;
        let corrupt = |source: ArchiveError| OpenError::CorruptPart {
            name: main.clone(),
            source,
        };
        let index = package
            .stream_part(&main, |input| {
                let input = BufReader::with_capacity(64 * 1024, input);
                Ok(Index::build(input, limits.max_xml_depth(), &hiding))
            })
            .map_err(corrupt)?
            .map_err(|error| match error {
                IndexError::Xml(error) => OpenError::Xml {
                    name: main.clone(),
                    error,
                },
                IndexError::Io(error) => corrupt(error.into()),
                IndexError::NotWordDocument => OpenError::NotWordDocument { name: main.clone() },
            })?;
        let declared = package.declared_size(&main).unwrap_or(0);
        if index.length != declared {
            return Err(corrupt(
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "decompresses to {} bytes, {declared} declared",
                        index.length
                    ),
                )
                .into(),
            ));
        }
        Ok(Self {
            package,
            main,
            index,
            edits: BTreeMap::new(),
            revision: 0,
            hiding,
        })
    }

    /// The package the document was opened from, with every part as it was read.
    ///
    /// Edits live in the document; the main part here keeps its original bytes until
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
        !self.edits.is_empty()
    }

    /// Writes the document as DOCX bytes.
    ///
    /// Without edits every part, the main part included, is copied from the source
    /// archive. After an edit the main part is written as its original bytes with the
    /// edited paragraphs in place of the old ones; the rest is copied without
    /// recompression.
    pub fn save(&self) -> Result<Vec<u8>, SaveError> {
        if self.edits.is_empty() {
            return self.package.save();
        }
        self.package
            .save_replacing(&self.main, |out: &mut dyn Write| {
                self.package
                    .stream_part(&self.main, |input| self.splice(input, out))
                    .map_err(io::Error::other)
            })
    }

    /// Copies the original main part from `input` to `out`, writing each edited paragraph
    /// in place of its original bytes.
    fn splice(&self, input: &mut dyn Read, out: &mut dyn Write) -> io::Result<()> {
        let mut position = 0;
        for (&id, xml) in &self.edits {
            let range = &self.index.paragraphs[id].range;
            copy_exact(input, out, (range.start - position) as u64)?;
            replace::skip(input, range.len() as u64)?;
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

/// Finds the main document part through the package relationships: the relationship whose
/// type ends in `/officeDocument`, in transitional and strict conformance alike.
fn main_part_name(package: &Package, limits: &Limits) -> Result<String, OpenError> {
    let target = relationship_target(package, PACKAGE_RELATIONSHIPS, "/officeDocument", limits)?
        .ok_or(OpenError::NoMainDocument)?;
    let target = resolve_target("", &target);
    package
        .canonical_name(&target)
        .map(str::to_owned)
        .ok_or(OpenError::MissingPart { name: target })
}

/// Reads the styles part of the main part, if it has one, for what its styles hide.
fn read_hiding(package: &Package, main: &str, limits: &Limits) -> Result<Hiding, OpenError> {
    let (directory, file) = main
        .rsplit_once('/')
        .map_or(("", main), |(directory, file)| {
            (&main[..directory.len() + 1], file)
        });
    let relationships = format!("{directory}_rels/{file}.rels");
    if package.canonical_name(&relationships).is_none() {
        return Ok(Hiding::default());
    }
    let Some(target) = relationship_target(package, &relationships, "/styles", limits)? else {
        return Ok(Hiding::default());
    };
    // A styles part that is named but cannot be found refuses the document: reading on
    // without it would show text its styles hide.
    let name = resolve_target(directory, &target);
    let name = package
        .canonical_name(&name)
        .ok_or(OpenError::MissingPart { name })?;
    let (hiding, length) = package
        .stream_part(name, |input| {
            let input = BufReader::with_capacity(64 * 1024, input);
            Ok(Hiding::read(input, limits.max_xml_depth()))
        })
        .map_err(|source| OpenError::CorruptPart {
            name: name.to_owned(),
            source,
        })?
        .map_err(|error| scan_failure(name, error))?;
    let declared = package.declared_size(name).unwrap_or(0);
    if length != declared {
        return Err(OpenError::CorruptPart {
            name: name.to_owned(),
            source: io::Error::new(
                io::ErrorKind::InvalidData,
                format!("decompresses to {length} bytes, {declared} declared"),
            )
            .into(),
        });
    }
    Ok(hiding)
}

/// The target of the first internal relationship in part `relationships` whose type ends
/// in `kind`.
fn relationship_target(
    package: &Package,
    relationships: &str,
    kind: &str,
    limits: &Limits,
) -> Result<Option<String>, OpenError> {
    let relationships_error = |error: XmlError| OpenError::Xml {
        name: relationships.to_owned(),
        error,
    };
    let bytes = package.read_part(relationships)?;
    let text = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&bytes);
    let mut scanner = Scanner::new(text, limits.max_xml_depth());
    let mut target = None;
    loop {
        let Scanned { space, event, .. } = scanner
            .next()
            .map_err(|error| scan_failure(relationships, error))?;
        match event {
            Event::Start(element) | Event::Empty(element)
                if target.is_none()
                    && space == Space::Relationships
                    && element.local_name().as_ref() == "Relationship" =>
            {
                let value = |name| attribute(&element, name).map_err(relationships_error);
                let matches = value("Type")?.is_some_and(|value| value.ends_with(kind));
                if matches && value("TargetMode")?.as_deref() != Some("External") {
                    target = value("Target")?;
                }
            }
            Event::Eof => return Ok(target),
            _ => {}
        }
    }
}

/// The part a relationship target names: relative to `directory` (the source part's
/// folder, with its trailing `/`), or to the package root when it starts with `/`.
///
/// The target is a URI: a fragment or query is dropped and `%XX` escapes are decoded, as a
/// reader that follows the relationship would.
fn resolve_target(directory: &str, target: &str) -> String {
    let target = target.split(['#', '?']).next().unwrap_or_default();
    let target = percent_decode(target);
    let joined = match target.strip_prefix('/') {
        Some(absolute) => absolute.to_owned(),
        None => format!("{directory}{target}"),
    };
    let mut segments: Vec<&str> = Vec::new();
    for segment in joined.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            segment => segments.push(segment),
        }
    }
    segments.join("/")
}

fn scan_failure(name: &str, error: ScanError) -> OpenError {
    match error {
        ScanError::Xml(error) => OpenError::Xml {
            name: name.to_owned(),
            error,
        },
        ScanError::Io(error) => OpenError::CorruptPart {
            name: name.to_owned(),
            source: error.into(),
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
