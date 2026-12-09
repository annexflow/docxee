//! Public error types.
//!
//! Every error a call returns has a [`code`](OpenError::code) and a message that is
//! complete on its own: an error that wraps another includes that error's message in its
//! own and returns no [`source`](std::error::Error::source), so a reporter that walks the
//! chain prints each message once.

use std::{fmt, io};

use crate::{Address, Revision};

/// Why a package or a document could not be opened.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum OpenError {
    /// The bytes are not a ZIP archive this crate can read.
    #[error("not a readable ZIP archive: {0}")]
    Archive(ArchiveError),
    /// The archive lists more entries than [`Limits::max_parts`](crate::Limits::max_parts).
    #[error("the archive lists {count} entries, more than the limit of {limit}")]
    #[non_exhaustive]
    TooManyParts {
        /// Entries listed in the archive directory.
        count: usize,
        /// The limit in force.
        limit: usize,
    },
    /// One part declares more bytes than [`Limits::max_part_bytes`](crate::Limits::max_part_bytes).
    ///
    /// A styles part that names more distinct style ids than fit in 32 bits, or a main part
    /// whose paragraphs do, is refused the same way, with the bytes read before the refusal
    /// as the limit. That takes a part of tens of gigabytes, which only a limit far above
    /// the default lets through. Extraction keeps no ids of the main part, so it reads such
    /// a main part.
    #[error("part {name} declares {size} bytes, more than the limit of {limit}")]
    #[non_exhaustive]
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
    #[non_exhaustive]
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
    #[error("part {name} is corrupt: {error}")]
    #[non_exhaustive]
    CorruptPart {
        /// Name of the part.
        name: String,
        /// What the archive reader reported.
        error: ArchiveError,
    },
    /// Two entries have names that differ at most in ASCII case: OPC part names are
    /// case-insensitive, so readers disagree on which one is the part.
    #[error("part name {name} occurs more than once")]
    #[non_exhaustive]
    DuplicatePart {
        /// The repeated name, as the second entry spells it.
        name: String,
    },
    /// The archive directory lists more entries than there are distinct names: some
    /// names repeat exactly.
    #[error("the archive lists {listed} entries but only {distinct} distinct names")]
    #[non_exhaustive]
    DuplicateEntries {
        /// Entries the end-of-directory record declares.
        listed: usize,
        /// Distinct names among them.
        distinct: usize,
    },
    /// A part the document needs is absent, or its relationship target names no part.
    #[error("part {name} is missing")]
    #[non_exhaustive]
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
    #[non_exhaustive]
    AmbiguousRelationship {
        /// The relationships part.
        part: String,
        /// The relationship type, as its last path segment (`officeDocument`, `styles`).
        kind: String,
    },
    /// The main part is not a WordprocessingML document with a body.
    #[error("part {name} is not a WordprocessingML document with a body")]
    #[non_exhaustive]
    NotWordDocument {
        /// Name of the main part.
        name: String,
    },
    /// The main part holds a paragraph, table, content control, row or cell inside a
    /// tracked change between blocks, rows or cells (`w:ins`, `w:del`, `w:moveFrom` or
    /// `w:moveTo`). The schema lets such a change hold runs only; Word shows a paragraph
    /// inside one, and docxee would leave it out of the text and the outline.
    #[error(
        "part {name} holds a {element} inside a tracked change between blocks, which Word shows and docxee would leave out"
    )]
    #[non_exhaustive]
    BlockInsideChange {
        /// Name of the main part.
        name: String,
        /// The element inside the change, such as `w:p`.
        element: String,
    },
    /// A Markdown text to write a new document from is longer than
    /// [`Limits::max_markdown_bytes`](crate::Limits::max_markdown_bytes). It is refused
    /// before it is parsed.
    #[error("the Markdown text is {size} bytes, more than the limit of {limit}")]
    #[non_exhaustive]
    MarkdownTooLarge {
        /// Length of the text.
        size: u64,
        /// The limit in force.
        limit: u64,
    },
    /// The tables of a Markdown text could make the parser pad their short rows with more
    /// empty cells than the text has bytes, or than 65,536 for a shorter text. The parser
    /// holds every such cell before the first is written, so the text is refused before
    /// it is parsed.
    #[error(
        "the tables of the Markdown text could add {cells} empty cells, more than the limit of {limit}"
    )]
    #[non_exhaustive]
    MarkdownTablesTooSparse {
        /// The most empty cells the tables could take.
        cells: u64,
        /// The limit for this text.
        limit: u64,
    },
    /// An XML part could not be parsed safely.
    #[error("part {name}: {error}")]
    #[non_exhaustive]
    Xml {
        /// Name of the part.
        name: String,
        /// What is wrong with it.
        error: XmlError,
    },
}

/// What is wrong with an XML part.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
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
    #[non_exhaustive]
    TooDeep {
        /// The limit in force.
        limit: usize,
    },
    /// An element has more attributes than
    /// [`Limits::max_attributes`](crate::Limits::max_attributes).
    #[error("an XML element has more attributes than the limit of {limit}")]
    #[non_exhaustive]
    TooManyAttributes {
        /// The limit in force.
        limit: usize,
    },
    /// The part is not well-formed XML.
    #[error("XML is malformed: {message}")]
    #[non_exhaustive]
    Malformed {
        /// What the parser reported.
        message: String,
    },
}

/// Why the text of a document could not be extracted; see
/// [`extract_text`](crate::extract_text).
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ExtractError {
    /// The document is refused, as opening it would be refused.
    #[error("{0}")]
    Open(OpenError),
    /// The writer the text goes to failed. The error is the writer's own, so a writer that
    /// stops at a length of its choosing can tell its refusal apart.
    #[error("could not write the text: {0}")]
    Write(io::Error),
}

/// Why a package or a document could not be saved.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum SaveError {
    /// Writing the ZIP archive failed.
    #[error("could not write the archive: {0}")]
    Archive(ArchiveError),
    /// An edited XML part could not be serialized.
    #[error("could not serialize part {name}: {message}")]
    #[non_exhaustive]
    Xml {
        /// Name of the part.
        name: String,
        /// What went wrong.
        message: String,
    },
}

/// Why a part could not be read from an open package.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum ReadError {
    /// The package has no part of that name.
    #[error("part {name} is missing")]
    #[non_exhaustive]
    MissingPart {
        /// The name that was asked for.
        name: String,
    },
    /// The part does not decompress as its header declares; see [`OpenError::CorruptPart`].
    #[error("part {name} is corrupt: {error}")]
    #[non_exhaustive]
    CorruptPart {
        /// Name of the part.
        name: String,
        /// What the archive reader reported.
        error: ArchiveError,
    },
}

impl From<ReadError> for OpenError {
    fn from(error: ReadError) -> Self {
        match error {
            ReadError::MissingPart { name } => Self::MissingPart { name },
            ReadError::CorruptPart { name, error } => Self::CorruptPart { name, error },
        }
    }
}

/// Why an edit was refused. A refused edit leaves the document unchanged.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum EditError {
    /// The address names no block in the current version of the document.
    #[error("no block at address {address}")]
    #[non_exhaustive]
    NoSuchBlock {
        /// The address that was asked for.
        address: Address,
    },
    /// The fragment to find is empty.
    #[error("the fragment to find is empty")]
    EmptyFragment,
    /// The [`Format`](crate::Format) of a formatting edit sets no property, so the edit
    /// would change nothing.
    #[error("the format sets no property")]
    EmptyFormat,
    /// The text holds a character that XML 1.0 does not allow, such as most control
    /// characters.
    #[error("the text contains {character:?}, which XML does not allow")]
    #[non_exhaustive]
    InvalidCharacter {
        /// The first offending character.
        character: char,
    },
    /// The fragment does not occur in the block.
    #[error("the fragment does not occur in block {address}")]
    #[non_exhaustive]
    FragmentNotFound {
        /// The block that was searched.
        address: Address,
    },
    /// The fragment occurs more than once in the block, so the edit is ambiguous.
    #[error("the fragment occurs {occurrences} times in block {address}; it must occur once")]
    #[non_exhaustive]
    FragmentAmbiguous {
        /// The block that was searched.
        address: Address,
        /// Occurrences found, overlapping ones included.
        occurrences: usize,
    },
    /// The fragment starts on one side of a structural boundary and ends on the other, the
    /// block to delete holds one end of a structure whose other end lies outside it, the
    /// properties an edit would change are a tracked change of formatting, or the block to
    /// fill holds a structure or content that the new text would stand next to.
    #[error("the edit cuts {boundary} in block {address}")]
    #[non_exhaustive]
    CutsBoundary {
        /// The block that was searched, or is to be deleted or filled.
        address: Address,
        /// The boundary the fragment crosses.
        boundary: Boundary,
    },
    /// The paragraph that holds the fragment passed the checks on open but cannot be
    /// edited: it does not parse as a tree, for example because it holds characters XML
    /// does not allow, or the edit would change its text outside the fragment, which
    /// markup out of its schema place can cause. A row to copy is refused the same way
    /// when a copy could not keep what its markup means, as
    /// [`Document::insert_row`](crate::Document::insert_row) lists, and so is a cell to fill
    /// that has no paragraph, where Word expects one at the end of every cell.
    #[error("block {address} cannot be edited: {message}")]
    #[non_exhaustive]
    MalformedBlock {
        /// The block that was searched.
        address: Address,
        /// What the tree parser reported.
        message: String,
    },
    /// A part the edit has to read or write cannot be used: the package lacks it or it
    /// does not decompress, it is the main part, which is edited by paragraph and never
    /// whole, or writing it would break one of the [`Limits`](crate::Limits) the document was opened
    /// with, so that the saved file would not open again.
    #[error("part {name} cannot be used by the edit: {message}")]
    #[non_exhaustive]
    UnusablePart {
        /// Name of the part.
        name: String,
        /// Why it cannot be used.
        message: String,
    },
    /// The document has no styles part, so a style can be neither found nor added: the
    /// main part's relationships name none.
    #[error("the document has no styles part to find or add a style in")]
    NoStylesPart,
    /// The styles part has no single paragraph style of the built-in name: several styles
    /// carry the name, ignoring ASCII case and spaces around it, the one that does is not
    /// a paragraph style, or it carries the name only with spaces around it, under a
    /// second name, without an id, or with an id another style shares. Readers could take
    /// different styles for it, so docxee picks none and adds none.
    #[error("part {part} has no single paragraph style named {name}: {message}")]
    #[non_exhaustive]
    StyleConflict {
        /// Name of the styles part.
        part: String,
        /// The built-in name looked for, such as `heading 1`.
        name: String,
        /// What makes the style unclear.
        message: String,
    },
    /// The block is a table, or holds one, and the edit applies to paragraphs outside
    /// tables: a table's paragraphs are reached through its cells. A fill refuses a table
    /// and a cell that holds one alike: the text goes into a paragraph or a cell the
    /// caller names.
    #[error("block {address} is or holds a table; address its cells or paragraphs instead")]
    #[non_exhaustive]
    TableBlock {
        /// The block that was addressed.
        address: Address,
    },
    /// The edit would change which text of the block Word hides: the style it sets hides
    /// text, the block's present style hides text that the new one would show, or the
    /// paragraph mark's properties or the styles would hide the text a fill writes. Hidden
    /// text stays hidden, and shown text shown.
    #[error("the edit would change which text of block {address} is hidden")]
    #[non_exhaustive]
    ChangesHiddenText {
        /// The block that was edited.
        address: Address,
    },
    /// The bytes of a picture are not a PNG, JPEG or GIF file, the formats whose size
    /// docxee reads.
    #[error("the picture is not a PNG, JPEG or GIF file")]
    UnsupportedPicture,
    /// The picture starts as a PNG, JPEG or GIF file does, but its header does not give its
    /// size: it is cut short, out of order, or names a size of zero.
    #[error("the picture cannot be read: {message}")]
    #[non_exhaustive]
    MalformedPicture {
        /// What is wrong with the header.
        message: String,
    },
    /// The picture cannot be shown at the size asked for or that its file gives: the width
    /// is not a positive number, or the size is not one DrawingML can hold.
    #[error("the picture cannot be sized: {message}")]
    #[non_exhaustive]
    InvalidPictureSize {
        /// What size it would get and why that is refused.
        message: String,
    },
    /// The place where an edit would put new content lies inside a structure the content
    /// must not join: a picture inserted inside a hyperlink, a tracked change or the
    /// result of a field, blocks inserted inside a complex field, or text written into a
    /// paragraph inside one.
    #[error("the insertion point in block {address} lies inside {boundary}")]
    #[non_exhaustive]
    InsideBoundary {
        /// The block that was searched.
        address: Address,
        /// The structure around the insertion point.
        boundary: Boundary,
    },
    /// The block has fewer pictures than the index asks for.
    #[error("block {address} has {count} pictures, so there is no picture {index}")]
    #[non_exhaustive]
    NoSuchPicture {
        /// The block that was searched.
        address: Address,
        /// The index that was asked for, from zero.
        index: usize,
        /// Pictures the block has.
        count: usize,
    },
    /// The picture exists, but its file cannot be replaced: it is a VML or linked picture,
    /// or its relationship does not lead to an image part inside the package.
    #[error("picture {index} of block {address} cannot be replaced: {message}")]
    #[non_exhaustive]
    UnreplaceablePicture {
        /// The block that holds the picture.
        address: Address,
        /// The picture's index in the block, from zero.
        index: usize,
        /// Why its file cannot be replaced.
        message: String,
    },
    /// The edit takes or adds whole blocks, and the address names a table cell, which
    /// holds blocks but is not one of a container's blocks: a cell is not deleted on its
    /// own, and blocks are not inserted next to it. A block inside the cell can be
    /// addressed instead.
    #[error(
        "block {address} is a table cell; a cell cannot be deleted or have blocks inserted next to it, but a block inside it can be addressed"
    )]
    #[non_exhaustive]
    CellBlock {
        /// The cell that was addressed.
        address: Address,
    },
    /// The edit fills a table row or inserts blocks next to one, which holds cells rather
    /// than blocks: a block goes next to a table or next to a block inside one of the row's
    /// cells, a row is added with [`Document::insert_row`](crate::Document::insert_row), and
    /// a cell of the row is filled instead.
    #[error(
        "block {address} is a table row; a row cannot be filled or have blocks inserted next to it, but a block inside one of its cells can be addressed"
    )]
    #[non_exhaustive]
    RowBlock {
        /// The row that was addressed.
        address: Address,
    },
    /// The block ends its container, which cannot do without it: deleting it would leave
    /// the body, a table cell or a content control empty, or the body or a cell ending with
    /// a table, where Word keeps a paragraph. The only row of a table is refused too: the
    /// table is deleted instead.
    #[error("block {address} cannot be deleted: its container needs it")]
    #[non_exhaustive]
    RequiredBlock {
        /// The block that was to be deleted.
        address: Address,
    },
    /// The block holds a section break (`w:sectPr` in a paragraph's properties): deleting
    /// it would merge the section the break ends into the next one and drop that section's
    /// page setup, headers and footers.
    #[error("block {address} holds a section break; deleting it would merge two sections")]
    #[non_exhaustive]
    SectionBreak {
        /// The block that was to be deleted.
        address: Address,
    },
    /// The Markdown text to insert writes no block: it is empty, or holds only blank
    /// lines or link reference definitions.
    #[error("the Markdown text writes no block to insert")]
    EmptyMarkdown,
    /// The Markdown text to insert is longer than
    /// [`Limits::max_markdown_bytes`](crate::Limits::max_markdown_bytes) of the document's
    /// limits. It is refused before it is parsed, as
    /// [`OpenError::MarkdownTooLarge`] refuses a text to write a new document from.
    #[error("the Markdown text is {size} bytes, more than the limit of {limit}")]
    #[non_exhaustive]
    MarkdownTooLarge {
        /// Length of the text.
        size: u64,
        /// The limit in force.
        limit: u64,
    },
    /// The tables of the Markdown text to insert could make the parser pad their short
    /// rows with more empty cells than the text has bytes, or than 65,536 for a shorter
    /// text. It is refused before it is parsed, as
    /// [`OpenError::MarkdownTablesTooSparse`] refuses a text to write a new document from.
    #[error(
        "the tables of the Markdown text could add {cells} empty cells, more than the limit of {limit}"
    )]
    #[non_exhaustive]
    MarkdownTablesTooSparse {
        /// The most empty cells the tables could take.
        cells: u64,
        /// The limit for this text.
        limit: u64,
    },
    /// A row was to be inserted next to the block at the address, which is not a table row:
    /// a new row takes an existing one as its template.
    #[error("block {address} is not a table row; a row is inserted next to a row")]
    #[non_exhaustive]
    NotARow {
        /// The block that was addressed.
        address: Address,
    },
    /// The row is held by a row-level content control or custom XML element, which would
    /// be cut: deleting the row alone, or copying it without its wrapper, would change what
    /// the wrapper holds, and a data-bound repeating section would be out of step with its
    /// data.
    #[error("row {address} is held by a content control or custom XML element")]
    #[non_exhaustive]
    WrappedRow {
        /// The row that was deleted or copied.
        address: Address,
    },
    /// Deleting or inserting the row would change a vertical merge of the table's cells: it
    /// would take out the cell a merge starts at while the row below continues it, cut a
    /// merge in two, or make a cell join a cell above it that it did not join before.
    #[error("the edit of row {address} would change a vertical merge of cells")]
    #[non_exhaustive]
    VerticalMerge {
        /// The row that was deleted, or next to which a row was inserted.
        address: Address,
    },
    /// The block to fill is not empty: its text holds a character, a tab or a break, such
    /// as a page break. [`Document::fill_text`](crate::Document::fill_text) writes only
    /// into a paragraph or a cell whose text is empty, and overwrites nothing.
    #[error(
        "block {address} is not empty: its text holds a character, a tab or a break, and a fill writes only into an empty block"
    )]
    #[non_exhaustive]
    BlockNotEmpty {
        /// The block that was to be filled.
        address: Address,
    },
    /// The text to fill a block with is empty, so the edit would write nothing.
    #[error("the text to fill the block with is empty")]
    EmptyText,
    /// The block to fill is, or lies in, a table cell that continues a merge: its
    /// `w:vMerge` continues the cell above it
    /// ([`GridPlace::continues_above`](crate::GridPlace::continues_above)), or its
    /// `w:hMerge` has no value or one other than `restart`, and continues the cell before
    /// it. Word shows the cell where the merge starts across the space of such a cell, and
    /// not what the cell holds, so the text would not show. The cell where the merge
    /// starts can be filled instead.
    #[error(
        "block {address} is or lies in a table cell that continues a merge, whose content Word does not show"
    )]
    #[non_exhaustive]
    MergedCell {
        /// The block that was to be filled.
        address: Address,
    },
    /// Tracking is on ([`Document::set_tracking`](crate::Document::set_tracking)) and the
    /// edit cannot be recorded as a tracked change yet. It is not applied untracked either;
    /// turning tracking off applies it untracked.
    #[error("the edit cannot be recorded as a tracked change yet, and tracking is on")]
    TrackingUnsupported,
}

/// Why a batch of edits was refused. A refused batch leaves the document unchanged.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum BatchError {
    /// The document changed since the revision the batch was planned against.
    #[error("the batch was planned against revision {base}, the document is at {current}")]
    #[non_exhaustive]
    StaleRevision {
        /// The revision the caller passed.
        base: Revision,
        /// The revision the document is at.
        current: Revision,
    },
    /// One edit of the batch was refused; the edits before it were undone.
    #[error("edit {index} of the batch was refused: {error}")]
    #[non_exhaustive]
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

/// A structure that an edit must not cut: inside a paragraph, for an edit of its text,
/// between blocks, for a deletion, or inside an empty block, for a fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Boundary {
    /// A simple field (`w:fldSimple`) or a complex field (`w:fldChar`): replacing across it
    /// would merge field result text with ordinary text.
    Field,
    /// The start or end of a bookmark (`w:bookmarkStart`, `w:bookmarkEnd`).
    Bookmark,
    /// The start or end of a comment range (`w:commentRangeStart`, `w:commentRangeEnd`),
    /// or, for a deletion, the mark a comment is anchored to (`w:commentReference`).
    Comment,
    /// An inline content control (`w:sdt`), or, for a fill, a block-level one that is
    /// the block to fill or one of the blocks of the cell to fill. A content control
    /// around a row or a cell is not one of its blocks.
    ContentControl,
    /// A tracked insertion, deletion or move (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`),
    /// or, for a formatting edit, a run whose formatting is a tracked change
    /// (`w:rPrChange`), and for a paragraph style, a paragraph whose properties are one
    /// (`w:pPrChange`). For a deletion: a tracked move, whose other half lies elsewhere, or
    /// one end of a tracked change to custom XML. For a fill: also a paragraph mark that is
    /// a tracked deletion or the source of a move, which would join the text to the next
    /// paragraph once accepted, and a cell or row whose insertion, deletion or change of
    /// merge is tracked, which a reviewer's decision would remove with the text or hide.
    TrackedChange,
    /// A run of hidden text between the ends of the fragment: the visible text around it
    /// would move or change while the hidden text stayed as it was. For a fill, hidden
    /// text in the paragraph to fill, which the new text would stand next to.
    HiddenText,
    /// A hyperlink (`w:hyperlink`): replacing across its edge would stretch the link over
    /// other text or delete it.
    Hyperlink,
    /// Inline markup around text: a smart tag (`w:smartTag`), custom XML (`w:customXml`),
    /// or a bidirectional embedding or override (`w:dir`, `w:bdo`). For a fill, also
    /// custom XML around blocks of the cell to fill.
    Markup,
    /// Ruby (`w:ruby`): its guide text (`w:rt`) and base text (`w:rubyBase`) are edited
    /// one at a time. While tracking, a replacement anywhere in ruby text is refused, until
    /// a document made in Word shows how Word tracks it.
    Ruby,
    /// The start or end of a range where editing is permitted (`w:permStart`,
    /// `w:permEnd`).
    Permission,
    /// A page or column break, or a line break that clears floating objects (`w:br` with
    /// `w:type` or `w:clear`): written anew it would be a plain line break.
    Break,
    /// Alternate content (`mc:AlternateContent`): only the branch the text comes from could
    /// change, and readers that take another branch would show the old text. For a fill,
    /// alternate content in the paragraph or the cell to fill, which may hold text, or a
    /// table, that the block's text does not show.
    AlternateContent,
    /// Content between the ends of the fragment that is not text, such as a symbol
    /// (`w:sym`), a picture, a formula, a note reference or an element docxee does not
    /// know: it would end up after the new text. So does a wrapper docxee does not know
    /// that holds one end of the fragment but not the other, and anything but text, such
    /// as an XML comment, inside a text element (`w:t`) that the edit writes anew: writing
    /// its text would drop it. For a fill, such content in the paragraph or the cell to
    /// fill, which the new text would stand next to: among a cell's blocks, an imported
    /// document (`w:altChunk`), an element docxee does not know, or the cell's properties
    /// out of their place. For a tracked replacement, also runs of the fragment that do not
    /// share a parent, a parent docxee does not know, or anything between the runs but runs
    /// and empty proofing marks, such as a run inside another: its text would stay live
    /// inside the deletion.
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
            Self::BlockInsideChange { .. } => "block_inside_change",
            Self::MarkdownTooLarge { .. } => "markdown_too_large",
            Self::MarkdownTablesTooSparse { .. } => "markdown_tables_too_sparse",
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

impl ExtractError {
    /// A stable machine-readable name of the failure: the code of the refusal for a
    /// document that does not open, `text_unwritable` when the writer failed; see
    /// [`OpenError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::Open(error) => error.code(),
            Self::Write(_) => "text_unwritable",
        }
    }
}

impl From<OpenError> for ExtractError {
    fn from(error: OpenError) -> Self {
        Self::Open(error)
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

impl ReadError {
    /// A stable machine-readable name of the failure, the same as that of the
    /// [`OpenError`] variant of the same name; see [`OpenError::code`].
    pub fn code(&self) -> &'static str {
        match self {
            Self::MissingPart { .. } => "missing_part",
            Self::CorruptPart { .. } => "corrupt_part",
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
            Self::EmptyFormat => "empty_format",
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
            Self::UnusablePart { .. } => "unusable_part",
            Self::NoStylesPart => "no_styles_part",
            Self::StyleConflict { .. } => "style_conflict",
            Self::TableBlock { .. } => "table_block",
            Self::ChangesHiddenText { .. } => "changes_hidden_text",
            Self::UnsupportedPicture => "unsupported_picture",
            Self::MalformedPicture { .. } => "malformed_picture",
            Self::InvalidPictureSize { .. } => "invalid_picture_size",
            Self::InsideBoundary { .. } => "inside_boundary",
            Self::NoSuchPicture { .. } => "no_such_picture",
            Self::UnreplaceablePicture { .. } => "unreplaceable_picture",
            Self::CellBlock { .. } => "cell_block",
            Self::RowBlock { .. } => "row_block",
            Self::RequiredBlock { .. } => "required_block",
            Self::SectionBreak { .. } => "section_break",
            Self::EmptyMarkdown => "empty_markdown",
            Self::MarkdownTooLarge { .. } => "markdown_insert_too_large",
            Self::MarkdownTablesTooSparse { .. } => "markdown_insert_tables_too_sparse",
            Self::NotARow { .. } => "not_a_row",
            Self::WrappedRow { .. } => "wrapped_row",
            Self::VerticalMerge { .. } => "vertical_merge",
            Self::BlockNotEmpty { .. } => "block_not_empty",
            Self::EmptyText => "empty_text",
            Self::MergedCell { .. } => "merged_cell",
            Self::TrackingUnsupported => "tracking_unsupported",
        }
    }

    /// The block the refusal is about, for every refusal but those of the fragment, the
    /// replacement, the format or the picture themselves, those of the document's parts
    /// and that of an edit tracking cannot record.
    pub fn address(&self) -> Option<&Address> {
        match self {
            Self::NoSuchBlock { address }
            | Self::FragmentNotFound { address }
            | Self::FragmentAmbiguous { address, .. }
            | Self::CutsBoundary { address, .. }
            | Self::MalformedBlock { address, .. }
            | Self::TableBlock { address }
            | Self::ChangesHiddenText { address }
            | Self::InsideBoundary { address, .. }
            | Self::NoSuchPicture { address, .. }
            | Self::UnreplaceablePicture { address, .. }
            | Self::CellBlock { address }
            | Self::RowBlock { address }
            | Self::RequiredBlock { address }
            | Self::SectionBreak { address }
            | Self::NotARow { address }
            | Self::WrappedRow { address }
            | Self::VerticalMerge { address }
            | Self::BlockNotEmpty { address }
            | Self::MergedCell { address } => Some(address),
            Self::EmptyFragment
            | Self::EmptyFormat
            | Self::InvalidCharacter { .. }
            | Self::UnusablePart { .. }
            | Self::NoStylesPart
            | Self::StyleConflict { .. }
            | Self::UnsupportedPicture
            | Self::MalformedPicture { .. }
            | Self::InvalidPictureSize { .. }
            | Self::EmptyMarkdown
            | Self::MarkdownTooLarge { .. }
            | Self::MarkdownTablesTooSparse { .. }
            | Self::EmptyText
            | Self::TrackingUnsupported => None,
        }
    }

    /// The refusal of an edit that was made at another address than the caller gave: the
    /// address of a batch's base revision in place of the one the edit ran at.
    pub(crate) fn at(mut self, base: &Address) -> Self {
        match &mut self {
            Self::NoSuchBlock { address }
            | Self::FragmentNotFound { address }
            | Self::FragmentAmbiguous { address, .. }
            | Self::CutsBoundary { address, .. }
            | Self::MalformedBlock { address, .. }
            | Self::TableBlock { address }
            | Self::ChangesHiddenText { address }
            | Self::InsideBoundary { address, .. }
            | Self::NoSuchPicture { address, .. }
            | Self::UnreplaceablePicture { address, .. }
            | Self::CellBlock { address }
            | Self::RowBlock { address }
            | Self::RequiredBlock { address }
            | Self::SectionBreak { address }
            | Self::NotARow { address }
            | Self::WrappedRow { address }
            | Self::VerticalMerge { address }
            | Self::BlockNotEmpty { address }
            | Self::MergedCell { address } => base.clone_into(address),
            Self::EmptyFragment
            | Self::EmptyFormat
            | Self::InvalidCharacter { .. }
            | Self::UnusablePart { .. }
            | Self::NoStylesPart
            | Self::StyleConflict { .. }
            | Self::UnsupportedPicture
            | Self::MalformedPicture { .. }
            | Self::InvalidPictureSize { .. }
            | Self::EmptyMarkdown
            | Self::MarkdownTooLarge { .. }
            | Self::MarkdownTablesTooSparse { .. }
            | Self::EmptyText
            | Self::TrackingUnsupported => {}
        }
        self
    }
}

/// A failure of the ZIP layer. It is opaque, so that the archive library stays an
/// implementation detail, and it comes only inside another error, whose code names it.
#[derive(Debug)]
pub struct ArchiveError(ArchiveFailure);

#[derive(Debug)]
enum ArchiveFailure {
    Zip(zip::result::ZipError),
    /// A part that does not decompress as declared, or a failed read or write.
    Io(io::Error),
}

impl ArchiveError {
    pub(crate) fn zip(error: zip::result::ZipError) -> Self {
        Self(ArchiveFailure::Zip(error))
    }

    pub(crate) fn io(error: io::Error) -> Self {
        Self(ArchiveFailure::Io(error))
    }
}

impl fmt::Display for ArchiveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.0 {
            ArchiveFailure::Zip(error) => error.fmt(f),
            ArchiveFailure::Io(error) => error.fmt(f),
        }
    }
}

impl std::error::Error for ArchiveError {}

impl From<ArchiveError> for OpenError {
    fn from(error: ArchiveError) -> Self {
        Self::Archive(error)
    }
}

impl From<ArchiveError> for SaveError {
    fn from(error: ArchiveError) -> Self {
        Self::Archive(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ParseAddressError, Tracking, TrackingError};

    fn archive() -> ArchiveError {
        ArchiveError::zip(zip::result::ZipError::FileNotFound)
    }

    fn address() -> Address {
        "p1".parse().expect("an address")
    }

    fn open_errors() -> Vec<OpenError> {
        let all = vec![
            OpenError::Archive(archive()),
            OpenError::TooManyParts { count: 0, limit: 0 },
            OpenError::PartTooLarge {
                name: String::new(),
                size: 0,
                limit: 0,
            },
            OpenError::PackageTooLarge { size: 0, limit: 0 },
            OpenError::CorruptPart {
                name: String::new(),
                error: archive(),
            },
            OpenError::DuplicatePart {
                name: String::new(),
            },
            OpenError::DuplicateEntries {
                listed: 0,
                distinct: 0,
            },
            OpenError::MissingPart {
                name: String::new(),
            },
            OpenError::NoMainDocument,
            OpenError::AmbiguousRelationship {
                part: String::new(),
                kind: String::new(),
            },
            OpenError::NotWordDocument {
                name: String::new(),
            },
            OpenError::BlockInsideChange {
                name: String::new(),
                element: String::new(),
            },
            OpenError::MarkdownTooLarge { size: 0, limit: 0 },
            OpenError::MarkdownTablesTooSparse { cells: 0, limit: 0 },
        ];
        // A new variant stops this match compiling: add it to the list above, then here.
        for error in &all {
            match error {
                OpenError::Archive(_)
                | OpenError::TooManyParts { .. }
                | OpenError::PartTooLarge { .. }
                | OpenError::PackageTooLarge { .. }
                | OpenError::CorruptPart { .. }
                | OpenError::DuplicatePart { .. }
                | OpenError::DuplicateEntries { .. }
                | OpenError::MissingPart { .. }
                | OpenError::NoMainDocument
                | OpenError::AmbiguousRelationship { .. }
                | OpenError::NotWordDocument { .. }
                | OpenError::BlockInsideChange { .. }
                | OpenError::MarkdownTooLarge { .. }
                | OpenError::MarkdownTablesTooSparse { .. }
                // Its codes are those of `XmlError`, listed on their own.
                | OpenError::Xml { .. } => {}
            }
        }
        all
    }

    fn xml_errors() -> Vec<XmlError> {
        let all = vec![
            XmlError::NotUtf8,
            XmlError::Dtd,
            XmlError::TooDeep { limit: 0 },
            XmlError::TooManyAttributes { limit: 0 },
            XmlError::Malformed {
                message: String::new(),
            },
        ];
        for error in &all {
            match error {
                XmlError::NotUtf8
                | XmlError::Dtd
                | XmlError::TooDeep { .. }
                | XmlError::TooManyAttributes { .. }
                | XmlError::Malformed { .. } => {}
            }
        }
        all
    }

    fn save_errors() -> Vec<SaveError> {
        let all = vec![
            SaveError::Archive(archive()),
            SaveError::Xml {
                name: String::new(),
                message: String::new(),
            },
        ];
        for error in &all {
            match error {
                SaveError::Archive(_) | SaveError::Xml { .. } => {}
            }
        }
        all
    }

    fn boundaries() -> Vec<Boundary> {
        let all = vec![
            Boundary::Field,
            Boundary::Bookmark,
            Boundary::Comment,
            Boundary::ContentControl,
            Boundary::TrackedChange,
            Boundary::HiddenText,
            Boundary::Hyperlink,
            Boundary::Markup,
            Boundary::Ruby,
            Boundary::Permission,
            Boundary::Break,
            Boundary::AlternateContent,
            Boundary::InlineContent,
        ];
        for boundary in &all {
            match boundary {
                Boundary::Field
                | Boundary::Bookmark
                | Boundary::Comment
                | Boundary::ContentControl
                | Boundary::TrackedChange
                | Boundary::HiddenText
                | Boundary::Hyperlink
                | Boundary::Markup
                | Boundary::Ruby
                | Boundary::Permission
                | Boundary::Break
                | Boundary::AlternateContent
                | Boundary::InlineContent => {}
            }
        }
        all
    }

    fn edit_errors() -> Vec<EditError> {
        let mut all = vec![
            EditError::NoSuchBlock { address: address() },
            EditError::EmptyFragment,
            EditError::EmptyFormat,
            EditError::InvalidCharacter { character: '\u{1}' },
            EditError::FragmentNotFound { address: address() },
            EditError::FragmentAmbiguous {
                address: address(),
                occurrences: 2,
            },
        ];
        all.extend(
            boundaries()
                .into_iter()
                .map(|boundary| EditError::CutsBoundary {
                    address: address(),
                    boundary,
                }),
        );
        all.push(EditError::MalformedBlock {
            address: address(),
            message: String::new(),
        });
        all.push(EditError::UnusablePart {
            name: String::new(),
            message: String::new(),
        });
        all.push(EditError::NoStylesPart);
        all.push(EditError::StyleConflict {
            part: String::new(),
            name: String::new(),
            message: String::new(),
        });
        all.push(EditError::TableBlock { address: address() });
        all.push(EditError::ChangesHiddenText { address: address() });
        all.extend([
            EditError::UnsupportedPicture,
            EditError::MalformedPicture {
                message: String::new(),
            },
            EditError::InvalidPictureSize {
                message: String::new(),
            },
            EditError::InsideBoundary {
                address: address(),
                boundary: Boundary::Hyperlink,
            },
            EditError::NoSuchPicture {
                address: address(),
                index: 1,
                count: 1,
            },
            EditError::UnreplaceablePicture {
                address: address(),
                index: 0,
                message: String::new(),
            },
            EditError::CellBlock { address: address() },
            EditError::RowBlock { address: address() },
            EditError::RequiredBlock { address: address() },
            EditError::SectionBreak { address: address() },
            EditError::EmptyMarkdown,
            EditError::MarkdownTooLarge { size: 0, limit: 0 },
            EditError::MarkdownTablesTooSparse { cells: 0, limit: 0 },
            EditError::NotARow { address: address() },
            EditError::WrappedRow { address: address() },
            EditError::VerticalMerge { address: address() },
            EditError::BlockNotEmpty { address: address() },
            EditError::EmptyText,
            EditError::MergedCell { address: address() },
            EditError::TrackingUnsupported,
        ]);
        for error in &all {
            match error {
                EditError::NoSuchBlock { .. }
                | EditError::EmptyFragment
                | EditError::EmptyFormat
                | EditError::InvalidCharacter { .. }
                | EditError::FragmentNotFound { .. }
                | EditError::FragmentAmbiguous { .. }
                | EditError::CutsBoundary { .. }
                | EditError::MalformedBlock { .. }
                | EditError::UnusablePart { .. }
                | EditError::NoStylesPart
                | EditError::StyleConflict { .. }
                | EditError::TableBlock { .. }
                | EditError::ChangesHiddenText { .. }
                | EditError::UnsupportedPicture
                | EditError::MalformedPicture { .. }
                | EditError::InvalidPictureSize { .. }
                | EditError::InsideBoundary { .. }
                | EditError::NoSuchPicture { .. }
                | EditError::UnreplaceablePicture { .. }
                | EditError::CellBlock { .. }
                | EditError::RowBlock { .. }
                | EditError::RequiredBlock { .. }
                | EditError::SectionBreak { .. }
                | EditError::EmptyMarkdown
                | EditError::MarkdownTooLarge { .. }
                | EditError::MarkdownTablesTooSparse { .. }
                | EditError::NotARow { .. }
                | EditError::WrappedRow { .. }
                | EditError::VerticalMerge { .. }
                | EditError::BlockNotEmpty { .. }
                | EditError::EmptyText
                | EditError::MergedCell { .. }
                | EditError::TrackingUnsupported => {}
            }
        }
        all
    }

    fn extract_errors() -> Vec<ExtractError> {
        let all = vec![ExtractError::Write(io::Error::other("full"))];
        for error in &all {
            match error {
                ExtractError::Write(_)
                // Its codes are those of `OpenError`.
                | ExtractError::Open(_) => {}
            }
        }
        all
    }

    fn batch_errors() -> Vec<BatchError> {
        let all = vec![BatchError::StaleRevision {
            base: Revision::from(0),
            current: Revision::from(1),
        }];
        for error in &all {
            match error {
                BatchError::StaleRevision { .. }
                // Its codes are those of `EditError`.
                | BatchError::Refused { .. } => {}
            }
        }
        all
    }

    /// Codes are a public contract: renaming one breaks callers that branch on it without
    /// breaking their build. Every code is listed here, and none names two failures.
    #[test]
    fn codes_are_fixed_and_distinct() {
        let invalid_address = "p0".parse::<Address>().expect_err("refused");
        let invalid_tracking = Tracking::new("").expect_err("refused");
        let all: Vec<&str> = open_errors()
            .iter()
            .map(OpenError::code)
            .chain(xml_errors().iter().map(XmlError::code))
            .chain(save_errors().iter().map(SaveError::code))
            .chain(extract_errors().iter().map(ExtractError::code))
            .chain(edit_errors().iter().map(EditError::code))
            .chain(batch_errors().iter().map(BatchError::code))
            .chain([ParseAddressError::code(&invalid_address)])
            .chain([TrackingError::code(&invalid_tracking)])
            .collect();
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
                "block_inside_change",
                "markdown_too_large",
                "markdown_tables_too_sparse",
                "xml_not_utf8",
                "xml_dtd",
                "xml_too_deep",
                "xml_too_many_attributes",
                "xml_malformed",
                "archive_unwritable",
                "serialization_failed",
                "text_unwritable",
                "no_such_block",
                "empty_fragment",
                "empty_format",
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
                "unusable_part",
                "no_styles_part",
                "style_conflict",
                "table_block",
                "changes_hidden_text",
                "unsupported_picture",
                "malformed_picture",
                "invalid_picture_size",
                "inside_boundary",
                "no_such_picture",
                "unreplaceable_picture",
                "cell_block",
                "row_block",
                "required_block",
                "section_break",
                "empty_markdown",
                "markdown_insert_too_large",
                "markdown_insert_tables_too_sparse",
                "not_a_row",
                "wrapped_row",
                "vertical_merge",
                "block_not_empty",
                "empty_text",
                "merged_cell",
                "tracking_unsupported",
                "stale_revision",
                "invalid_address",
                "invalid_tracking",
            ]
        );
        let mut distinct = all.clone();
        distinct.sort_unstable();
        distinct.dedup();
        assert_eq!(distinct.len(), all.len());
    }

    /// Errors that wrap another carry its code and its message, as the caller sees only
    /// the outer one.
    #[test]
    fn a_wrapping_error_carries_the_code_and_message_of_the_wrapped_one() {
        for error in xml_errors() {
            let wrapped = OpenError::Xml {
                name: "word/document.xml".to_owned(),
                error: error.clone(),
            };
            assert_eq!(wrapped.code(), error.code());
            assert!(
                wrapped.to_string().ends_with(&error.to_string()),
                "{wrapped}"
            );
            assert!(std::error::Error::source(&wrapped).is_none());
        }
        for error in open_errors() {
            let code = error.code();
            let message = error.to_string();
            let wrapped = ExtractError::from(error);
            assert_eq!(wrapped.code(), code);
            assert_eq!(wrapped.to_string(), message);
            assert!(std::error::Error::source(&wrapped).is_none());
        }
        for error in edit_errors() {
            let wrapped = BatchError::Refused {
                index: 1,
                error: error.clone(),
            };
            assert_eq!(wrapped.code(), error.code());
            assert!(
                wrapped.to_string().ends_with(&error.to_string()),
                "{wrapped}"
            );
            assert!(std::error::Error::source(&wrapped).is_none());
        }
        let read = [
            ReadError::MissingPart {
                name: String::new(),
            },
            ReadError::CorruptPart {
                name: String::new(),
                error: archive(),
            },
        ];
        for error in &read {
            match error {
                ReadError::MissingPart { .. } | ReadError::CorruptPart { .. } => {}
            }
        }
        for error in read {
            let code = error.code();
            assert_eq!(OpenError::from(error).code(), code);
        }
    }
}
