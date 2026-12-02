use std::fmt;

use crate::{Address, Revision};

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
    /// A part the document needs is absent, or its relationship target names no part.
    #[error("part {name} is missing")]
    MissingPart {
        /// Name of the missing part, or the relationship target as written when it cannot
        /// name a part.
        name: String,
    },
    /// The package relationships name no main document.
    #[error("the package relationships name no main document")]
    NoMainDocument,
    /// A relationships part names more than one target of a kind that must be unique,
    /// such as two main documents: readers could disagree on which one is meant.
    #[error("part {part} names more than one {kind} relationship")]
    AmbiguousRelationship {
        /// The relationships part.
        part: String,
        /// The relationship type, as its last path segment (`officeDocument`, `styles`).
        kind: String,
    },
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
    /// An element has more attributes than
    /// [`Limits::max_attributes`](crate::Limits::max_attributes).
    #[error("an XML element has more attributes than the limit of {limit}")]
    TooManyAttributes {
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
    /// The paragraph that holds the fragment passed the checks on open but cannot be
    /// edited: it does not parse as a tree, for example because it holds characters XML
    /// does not allow, or the edit would change its text outside the fragment, which
    /// markup out of its schema place can cause.
    #[error("block {address} cannot be edited: {message}")]
    MalformedBlock {
        /// The block that was searched.
        address: Address,
        /// What the tree parser reported.
        message: String,
    },
}

/// Why a batch of edits was refused. A refused batch leaves the document unchanged.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum BatchError {
    /// The document changed since the revision the batch was planned against.
    #[error("the batch was planned against revision {base}, the document is at {current}")]
    StaleRevision {
        /// The revision the caller passed.
        base: Revision,
        /// The revision the document is at.
        current: Revision,
    },
    /// One edit of the batch was refused; the edits before it were undone.
    #[error("edit {index} of the batch was refused: {error}")]
    Refused {
        /// Position of the refused edit in the batch, from zero.
        index: usize,
        /// Why it was refused.
        error: EditError,
    },
}

impl BatchError {
    /// A stable machine-readable name of the refusal: `stale_revision`, or the code of the
    /// refused edit; see [`OpenError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::StaleRevision { .. } => "stale_revision",
            Self::Refused { error, .. } => error.code(),
        }
    }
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
    /// A run of hidden text between the ends of the fragment: the visible text around it
    /// would move while the hidden text stayed in place.
    HiddenText,
    /// A hyperlink (`w:hyperlink`): replacing across its edge would stretch the link over
    /// other text or delete it.
    Hyperlink,
    /// Inline markup around text: a smart tag (`w:smartTag`), custom XML (`w:customXml`),
    /// or a bidirectional embedding or override (`w:dir`, `w:bdo`).
    Markup,
    /// Ruby (`w:ruby`): its guide text (`w:rt`) and base text (`w:rubyBase`) are edited
    /// one at a time.
    Ruby,
    /// The start or end of a range where editing is permitted (`w:permStart`,
    /// `w:permEnd`).
    Permission,
    /// A page or column break, or a line break that clears floating objects (`w:br` with
    /// `w:type` or `w:clear`): written anew it would be a plain line break.
    Break,
    /// Alternate content (`mc:AlternateContent`): only the branch the text comes from could
    /// change, and readers that take another branch would show the old text.
    AlternateContent,
    /// Content between the ends of the fragment that is not text, such as a symbol
    /// (`w:sym`), a picture, a formula, a note reference or an element docxee does not
    /// know: it would end up after the new text.
    InlineContent,
}

impl fmt::Display for Boundary {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Field => "a field",
            Self::Bookmark => "a bookmark",
            Self::Comment => "a comment range",
            Self::ContentControl => "a content control",
            Self::TrackedChange => "a tracked change",
            Self::HiddenText => "hidden text",
            Self::Hyperlink => "a hyperlink",
            Self::Markup => "inline markup",
            Self::Ruby => "ruby text",
            Self::Permission => "a permission range",
            Self::Break => "a page or column break",
            Self::AlternateContent => "alternate content",
            Self::InlineContent => "inline content that is not text",
        })
    }
}

impl OpenError {
    /// A stable machine-readable name of the failure, such as `part_too_large`.
    ///
    /// Codes never change once released, and new variants get new codes, so a caller can
    /// branch on them or show them to a program that decides what to do next.
    pub fn code(&self) -> &'static str {
        match self {
            Self::Archive(_) => "archive_unreadable",
            Self::TooManyParts { .. } => "too_many_parts",
            Self::PartTooLarge { .. } => "part_too_large",
            Self::PackageTooLarge { .. } => "package_too_large",
            Self::CorruptPart { .. } => "corrupt_part",
            Self::DuplicatePart { .. } => "duplicate_part",
            Self::DuplicateEntries { .. } => "duplicate_entries",
            Self::MissingPart { .. } => "missing_part",
            Self::NoMainDocument => "no_main_document",
            Self::AmbiguousRelationship { .. } => "ambiguous_relationship",
            Self::NotWordDocument { .. } => "not_word_document",
            Self::Xml { error, .. } => error.code(),
        }
    }
}

impl XmlError {
    /// A stable machine-readable name of the failure; see [`OpenError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::NotUtf8 => "xml_not_utf8",
            Self::Dtd => "xml_dtd",
            Self::TooDeep { .. } => "xml_too_deep",
            Self::TooManyAttributes { .. } => "xml_too_many_attributes",
            Self::Malformed { .. } => "xml_malformed",
        }
    }
}

impl SaveError {
    /// A stable machine-readable name of the failure; see [`OpenError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::Archive(_) => "archive_unwritable",
            Self::Xml { .. } => "serialization_failed",
        }
    }
}

impl EditError {
    /// A stable machine-readable name of the refusal; see [`OpenError::code`]. A cut
    /// boundary names its kind, as in `cuts_bookmark`.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NoSuchBlock { .. } => "no_such_block",
            Self::EmptyFragment => "empty_fragment",
            Self::InvalidCharacter { .. } => "invalid_character",
            Self::FragmentNotFound { .. } => "fragment_not_found",
            Self::FragmentAmbiguous { .. } => "fragment_ambiguous",
            Self::CutsBoundary { boundary, .. } => match boundary {
                Boundary::Field => "cuts_field",
                Boundary::Bookmark => "cuts_bookmark",
                Boundary::Comment => "cuts_comment",
                Boundary::ContentControl => "cuts_content_control",
                Boundary::TrackedChange => "cuts_tracked_change",
                Boundary::HiddenText => "cuts_hidden_text",
                Boundary::Hyperlink => "cuts_hyperlink",
                Boundary::Markup => "cuts_markup",
                Boundary::Ruby => "cuts_ruby",
                Boundary::Permission => "cuts_permission_range",
                Boundary::Break => "cuts_break",
                Boundary::AlternateContent => "cuts_alternate_content",
                Boundary::InlineContent => "cuts_inline_content",
            },
            Self::MalformedBlock { .. } => "malformed_block",
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    /// Codes are a public contract: renaming one breaks callers that branch on it without
    /// breaking their build. Every code is listed here, and none repeats.
    #[test]
    fn codes_are_fixed_and_distinct() {
        let address: Address = "p1".parse().expect("an address");
        let archive = || ArchiveError(zip::result::ZipError::FileNotFound);
        let open = [
            OpenError::Archive(archive()).code(),
            OpenError::TooManyParts { count: 0, limit: 0 }.code(),
            OpenError::PartTooLarge {
                name: String::new(),
                size: 0,
                limit: 0,
            }
            .code(),
            OpenError::PackageTooLarge { size: 0, limit: 0 }.code(),
            OpenError::CorruptPart {
                name: String::new(),
                source: archive(),
            }
            .code(),
            OpenError::DuplicatePart {
                name: String::new(),
            }
            .code(),
            OpenError::DuplicateEntries {
                listed: 0,
                distinct: 0,
            }
            .code(),
            OpenError::MissingPart {
                name: String::new(),
            }
            .code(),
            OpenError::NoMainDocument.code(),
            OpenError::AmbiguousRelationship {
                part: String::new(),
                kind: String::new(),
            }
            .code(),
            OpenError::NotWordDocument {
                name: String::new(),
            }
            .code(),
            XmlError::NotUtf8.code(),
            XmlError::Dtd.code(),
            XmlError::TooDeep { limit: 0 }.code(),
            XmlError::TooManyAttributes { limit: 0 }.code(),
            XmlError::Malformed {
                message: String::new(),
            }
            .code(),
            SaveError::Archive(archive()).code(),
            SaveError::Xml {
                name: String::new(),
                message: String::new(),
            }
            .code(),
        ];
        let cut = |boundary| {
            EditError::CutsBoundary {
                address: address.clone(),
                boundary,
            }
            .code()
        };
        let edit = [
            EditError::NoSuchBlock {
                address: address.clone(),
            }
            .code(),
            EditError::EmptyFragment.code(),
            EditError::InvalidCharacter { character: '\u{1}' }.code(),
            EditError::FragmentNotFound {
                address: address.clone(),
            }
            .code(),
            EditError::FragmentAmbiguous {
                address: address.clone(),
                occurrences: 2,
            }
            .code(),
            cut(Boundary::Field),
            cut(Boundary::Bookmark),
            cut(Boundary::Comment),
            cut(Boundary::ContentControl),
            cut(Boundary::TrackedChange),
            cut(Boundary::HiddenText),
            cut(Boundary::Hyperlink),
            cut(Boundary::Markup),
            cut(Boundary::Ruby),
            cut(Boundary::Permission),
            cut(Boundary::Break),
            cut(Boundary::AlternateContent),
            cut(Boundary::InlineContent),
            EditError::MalformedBlock {
                address: address.clone(),
                message: String::new(),
            }
            .code(),
            BatchError::StaleRevision {
                base: Revision::from(0),
                current: Revision::from(1),
            }
            .code(),
        ];
        let all: Vec<&str> = open.iter().chain(&edit).copied().collect();
        assert_eq!(
            all,
            [
                "archive_unreadable",
                "too_many_parts",
                "part_too_large",
                "package_too_large",
                "corrupt_part",
                "duplicate_part",
                "duplicate_entries",
                "missing_part",
                "no_main_document",
                "ambiguous_relationship",
                "not_word_document",
                "xml_not_utf8",
                "xml_dtd",
                "xml_too_deep",
                "xml_too_many_attributes",
                "xml_malformed",
                "archive_unwritable",
                "serialization_failed",
                "no_such_block",
                "empty_fragment",
                "invalid_character",
                "fragment_not_found",
                "fragment_ambiguous",
                "cuts_field",
                "cuts_bookmark",
                "cuts_comment",
                "cuts_content_control",
                "cuts_tracked_change",
                "cuts_hidden_text",
                "cuts_hyperlink",
                "cuts_markup",
                "cuts_ruby",
                "cuts_permission_range",
                "cuts_break",
                "cuts_alternate_content",
                "cuts_inline_content",
                "malformed_block",
                "stale_revision",
            ]
        );
        let mut distinct = all.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), all.len());
    }
}
