use std::fmt;

use crate::Address;

/// Why a package or a document could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The bytes are not a ZIP archive this crate can read.
    #[error("not a readable ZIP archive: {0}")]
    Archive(#[from] ArchiveError),
    /// The archive lists more entries than [`Limits::max_parts`](crate::Limits::max_parts).
    #[error("the archive lists {count} entries, more than the limit of {limit}")]
    TooManyParts {
        /// Entries listed in the archive directory.
        count: usize,
        /// The limit in force.
        limit: usize,
    },
    /// One part declares more bytes than [`Limits::max_part_bytes`](crate::Limits::max_part_bytes).
    #[error("part {name} declares {size} bytes, more than the limit of {limit}")]
    PartTooLarge {
        /// Name of the part.
        name: String,
        /// Decompressed size the archive declares for it.
        size: u64,
        /// The limit in force.
        limit: u64,
    },
    /// All parts together declare more bytes than
    /// [`Limits::max_total_bytes`](crate::Limits::max_total_bytes).
    #[error("parts declare {size} bytes together, more than the limit of {limit}")]
    PackageTooLarge {
        /// Sum of the declared decompressed sizes.
        size: u64,
        /// The limit in force.
        limit: u64,
    },
    /// A part does not decompress as its header declares: to another size, with another
    /// CRC, or not at all.
    ///
    /// Reading stops one byte past the declared size, so a header that understates the
    /// size cannot make the reader decompress more than the limit.
    #[error("part {name} is corrupt: {source}")]
    CorruptPart {
        /// Name of the part.
        name: String,
        /// What the archive reader reported.
        source: ArchiveError,
    },
    /// Two entries have names that differ at most in ASCII case: OPC part names are
    /// case-insensitive, so readers disagree on which one is the part.
    #[error("part name {name} occurs more than once")]
    DuplicatePart {
        /// The repeated name, as the second entry spells it.
        name: String,
    },
    /// The archive directory lists more entries than there are distinct names: some
    /// names repeat exactly.
    #[error("the archive lists {listed} entries but only {distinct} distinct names")]
    DuplicateEntries {
        /// Entries the end-of-directory record declares.
        listed: usize,
        /// Distinct names among them.
        distinct: usize,
    },
    /// A part the document needs is absent.
    #[error("part {name} is missing")]
    MissingPart {
        /// Name of the missing part.
        name: String,
    },
    /// The package relationships name no main document.
    #[error("the package relationships name no main document")]
    NoMainDocument,
    /// The main part is not a WordprocessingML document with a body.
    #[error("part {name} is not a WordprocessingML document with a body")]
    NotWordDocument {
        /// Name of the main part.
        name: String,
    },
    /// An XML part could not be parsed safely.
    #[error("part {name}: {error}")]
    Xml {
        /// Name of the part.
        name: String,
        /// What is wrong with it.
        error: XmlError,
    },
}

/// What is wrong with an XML part.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum XmlError {
    /// The part is not UTF-8.
    #[error("XML is not UTF-8")]
    NotUtf8,
    /// The part has a document type declaration. DTDs are refused outright: they carry
    /// entity expansion and external references, and WordprocessingML never needs them.
    #[error("XML has a document type declaration")]
    Dtd,
    /// Elements nest deeper than [`Limits::max_xml_depth`](crate::Limits::max_xml_depth).
    #[error("XML nests elements deeper than the limit of {limit}")]
    TooDeep {
        /// The limit in force.
        limit: usize,
    },
    /// The part is not well-formed XML.
    #[error("XML is malformed: {message}")]
    Malformed {
        /// What the parser reported.
        message: String,
    },
}

/// Why a package or a document could not be saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// Writing the ZIP archive failed.
    #[error("could not write the archive: {0}")]
    Archive(#[from] ArchiveError),
    /// An edited XML part could not be serialized.
    #[error("could not serialize part {name}: {message}")]
    Xml {
        /// Name of the part.
        name: String,
        /// What went wrong.
        message: String,
    },
}

/// Why an edit was refused. A refused edit leaves the document unchanged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum EditError {
    /// The address names no block in the current version of the document.
    #[error("no block at address {address}")]
    NoSuchBlock {
        /// The address that was asked for.
        address: Address,
    },
    /// The fragment to find is empty.
    #[error("the fragment to replace is empty")]
    EmptyFragment,
    /// The text holds a character that XML 1.0 does not allow, such as most control
    /// characters.
    #[error("the text contains {character:?}, which XML does not allow")]
    InvalidCharacter {
        /// The first offending character.
        character: char,
    },
    /// The fragment does not occur in the block.
    #[error("the fragment does not occur in block {address}")]
    FragmentNotFound {
        /// The block that was searched.
        address: Address,
    },
    /// The fragment occurs more than once in the block, so the edit is ambiguous.
    #[error("the fragment occurs {occurrences} times in block {address}; it must occur once")]
    FragmentAmbiguous {
        /// The block that was searched.
        address: Address,
        /// Occurrences found, overlapping ones included.
        occurrences: usize,
    },
    /// The fragment starts on one side of a structural boundary and ends on the other.
    #[error("the fragment cuts {boundary} in block {address}")]
    CutsBoundary {
        /// The block that was searched.
        address: Address,
        /// The boundary the fragment crosses.
        boundary: Boundary,
    },
    /// The paragraph that holds the fragment passed the checks on open but does not
    /// parse as a tree, for example because it holds characters XML does not allow.
    #[error("block {address} cannot be edited: {message}")]
    MalformedBlock {
        /// The block that was searched.
        address: Address,
        /// What the tree parser reported.
        message: String,
    },
}

/// A structure inside a paragraph that a text replacement must not cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Boundary {
    /// A simple field (`w:fldSimple`) or a complex field (`w:fldChar`): replacing across it
    /// would merge field result text with ordinary text.
    Field,
    /// The start or end of a bookmark (`w:bookmarkStart`, `w:bookmarkEnd`).
    Bookmark,
    /// The start or end of a comment range (`w:commentRangeStart`, `w:commentRangeEnd`).
    Comment,
    /// An inline content control (`w:sdt`).
    ContentControl,
    /// A tracked insertion, deletion or move (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`).
    TrackedChange,
}

impl fmt::Display for Boundary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Field => "a field",
            Self::Bookmark => "a bookmark",
            Self::Comment => "a comment range",
            Self::ContentControl => "a content control",
            Self::TrackedChange => "a tracked change",
        })
    }
}

/// A failure of the ZIP layer, kept opaque so that the archive library stays an
/// implementation detail.
#[derive(Debug, thiserror::Error)]
#[error(transparent)]
pub struct ArchiveError(#[from] zip::result::ZipError);

impl From<std::io::Error> for ArchiveError {
    fn from(error: std::io::Error) -> Self {
        Self(zip::result::ZipError::Io(error))
    }
}
