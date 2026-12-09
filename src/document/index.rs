//! Index of the main part, built in one streaming pass: the block structure, and for every
//! paragraph its byte range, the namespace bindings in scope and its text.
//!
//! The pass reads the part straight from its decompressor; neither the part nor a tree of
//! it is ever in memory whole. An edit streams out and parses the one paragraph it
//! changes, and saving streams the original bytes with the edited paragraphs spliced in.

use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead};
use std::ops::Range;

use quick_xml::events::{BytesStart, Event};

use super::block_style::StyleIds;
use super::changes::{self, ChangeFlags};
use super::fill::CellMarkup;
use super::grid::{GridPlace, GridReader, Property};
use super::names::{self, FieldState, FieldStates, OpenFields};
use super::picture::{drawing_id, has_drawing_id};
use super::styles::{self, Hiding, RunFormat};
use crate::xml::{
    Binding, Namespaces, ScanError, Scanned, Scanner, Space, reference_char, skip_byte_order_mark,
};
use crate::{Limits, XmlError};

pub(super) struct Index {
    pub(super) body: Container,
    /// Every paragraph of the block structure, in document order.
    pub(super) paragraphs: Vec<Paragraph>,
    /// Distinct namespace scopes; most paragraphs share the one of the root.
    pub(super) scopes: Vec<Scope>,
    /// States of the complex fields open where a paragraph starts.
    pub(super) field_states: FieldStates,
    /// URI of the WordprocessingML namespace the document uses.
    pub(super) word: &'static str,
    /// Bytes of the part, byte order mark included.
    pub(super) length: u64,
    /// The largest drawing id in the part, zero when there is none; see
    /// [`drawing_id`]. A new picture takes a larger one.
    pub(super) drawing_ids: u64,
    /// The largest `<n>` of a reference `rId<n>` to a relationship in the part, zero when
    /// there is none. A new relationship takes a larger one, so that a reference that
    /// names no relationship never comes to name it.
    pub(super) relationship_ids: u64,
    /// The largest number a `w:id` in the part holds, zero when there is none; see
    /// [`Scanner::word_ids`]. A new tracked change takes a larger id.
    pub(super) word_ids: u64,
    /// Paragraphs the part had: the first ones of [`Index::paragraphs`], in document
    /// order. Paragraphs inserted later follow them in the order of their insertion.
    pub(super) opened: usize,
    /// The state in [`Index::field_states`] of the complex fields open at the end of the
    /// part.
    pub(super) end_fields: u32,
    /// The ids that the `w:pStyle` of paragraphs name, each once.
    pub(super) styles: StyleIds,
    /// Whether the part holds tracked changes that no block owns: between blocks of the
    /// body, as a range marker or a body-level `w:ins`, or in the body's section
    /// properties.
    pub(super) changes: bool,
}

/// The body, a table cell or the content of a block-level content control.
#[derive(Default)]
pub(super) struct Container {
    pub(super) blocks: Vec<BlockNode>,
}

/// A block of a container. Tables and content controls are boxed: every paragraph is a
/// node too, and stays as small as an index.
pub(super) enum BlockNode {
    /// Index into [`Index::paragraphs`].
    Paragraph(usize),
    Table(Box<Table>),
    ContentControl(Box<ContentControl>),
}

impl BlockNode {
    /// Whether an edit inserted the block. An inserted block has an empty range at the
    /// offset of the original main part where it is written, and none of its own bytes.
    pub(super) fn is_inserted(&self, paragraphs: &[Paragraph]) -> bool {
        self.range(paragraphs).is_empty()
    }

    /// Byte range of the block's element in the original main part.
    pub(super) fn range<'a>(&'a self, paragraphs: &'a [Paragraph]) -> &'a Range<usize> {
        match self {
            Self::Paragraph(id) => &paragraphs[*id].range,
            Self::Table(table) => &table.range,
            Self::ContentControl(control) => &control.range,
        }
    }

    /// Index into [`Index::scopes`]: the namespace scope the block's element sits in.
    pub(super) fn scope(&self, paragraphs: &[Paragraph]) -> usize {
        match self {
            Self::Paragraph(id) => paragraphs[*id].scope,
            Self::Table(table) => table.scope,
            Self::ContentControl(control) => control.scope,
        }
    }
}

#[derive(Default)]
pub(super) struct Table {
    /// Byte range of the `w:tbl` element in the original main part.
    pub(super) range: Range<usize>,
    /// Index into [`Index::scopes`]: the scope the element sits in.
    pub(super) scope: usize,
    pub(super) rows: Vec<Row>,
    /// What the table's style sets about hiding text, which its paragraphs take.
    pub(super) hiding: Option<bool>,
    /// Whether the table's own markup holds tracked changes, those of its rows aside: of
    /// its properties or grid, or range markers and wrappers between its rows.
    pub(super) changes: bool,
    /// The table's own markup, when an edit inserted it.
    pub(super) inserted: Option<Box<InsertedTable>>,
}

/// The markup of an inserted table around its rows, which are inserted rows.
pub(super) struct InsertedTable {
    /// A number no other inserted table or row of the document has, which names the table
    /// while its address changes.
    pub(super) serial: u64,
    /// The table's XML before its first row, and after its last.
    pub(super) head: Box<str>,
    pub(super) tail: Box<str>,
}

/// The markup of an inserted row around its cells' blocks.
pub(super) struct InsertedRow {
    /// A number no other inserted table or row of the document has, which names the row
    /// while its address changes.
    pub(super) serial: u64,
    /// The row it went in after, or `None` when it went in before its template: a row a
    /// batch inserts after a row goes after those the batch inserted after that same row,
    /// and before any other.
    pub(super) after: Option<RowKey>,
    /// The row's XML up to the first block of its first cell, between the last block of
    /// each cell and the first of the next, and after the last block of the last cell: one
    /// piece more than the row has cells.
    pub(super) pieces: Box<[Box<str>]>,
}

/// What names a row while its address changes: the offset where an original row's element
/// starts, or an inserted row's serial.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowKey {
    Original(usize),
    Inserted(u64),
}

impl RowKey {
    pub(super) fn of(row: &Row) -> Self {
        match &row.inserted {
            Some(inserted) => Self::Inserted(inserted.serial),
            None => Self::Original(row.range.start),
        }
    }
}

/// A block-level content control (`w:sdt`) and the blocks of its content.
pub(super) struct ContentControl {
    /// Byte range of the `w:sdt` element in the original main part.
    pub(super) range: Range<usize>,
    /// Index into [`Index::scopes`]: the scope the element sits in.
    pub(super) scope: usize,
    pub(super) content: Container,
    /// Whether the control's own markup holds tracked changes, those of its blocks aside:
    /// of its properties, or range markers between its blocks.
    pub(super) changes: bool,
}

/// A table row (`w:tr`) and its cells. A row that an edit inserted has an empty range at
/// the offset where it is written, or where its inserted table is.
#[derive(Default)]
pub(super) struct Row {
    /// Byte range of the `w:tr` element in the original main part.
    pub(super) range: Range<usize>,
    /// Index into [`Index::scopes`]: the scope the element sits in.
    pub(super) scope: usize,
    /// Whether a row-level content control or custom XML element holds the row, which an
    /// edit of the row alone would cut.
    pub(super) wrapped: bool,
    /// Whether the row's first `w:trPr` marks it as a header row (`w:tblHeader`), which
    /// Word repeats on every page when it is one of the table's first rows.
    pub(super) header: bool,
    /// Whether the row's own markup holds tracked changes, those of its cells aside: of
    /// its properties, its insertion or deletion included, or range markers and wrappers
    /// between its cells.
    pub(super) changes: bool,
    /// The row's own markup, when an edit inserted it.
    pub(super) inserted: Option<Box<InsertedRow>>,
    pub(super) cells: Vec<CellNode>,
}

/// A table cell (`w:tc`): its blocks, where it sits in the table's grid, and what a fill
/// needs to know of the rest of its markup and of its row's.
pub(super) struct CellNode {
    pub(super) content: Container,
    pub(super) grid: GridPlace,
    pub(super) markup: CellMarkup,
    /// Whether the cell's `w:vMerge` continues a merge, whether or not a cell above it
    /// starts at its grid column: a cell put above it would make it join that one.
    pub(super) continues: bool,
}

pub(super) struct Paragraph {
    /// Byte range of the `w:p` element in the original main part.
    pub(super) range: Range<usize>,
    /// Index into [`Index::scopes`].
    pub(super) scope: usize,
    /// Current text of the paragraph.
    pub(super) text: Box<str>,
    /// Whether the paragraph has hidden text, what the style of the table around it sets
    /// about hiding text, and the tracked changes it holds.
    pub(super) flags: Flags,
    /// The state in [`Index::field_states`] of the complex fields open where the
    /// paragraph starts. A field can begin in one paragraph and end in a later one.
    pub(super) fields: u32,
    /// The position in [`Index::styles`] of the id its `w:pStyle` names, as
    /// [`StyleIds::compact`] keeps it: in two bytes the paragraph had to spare.
    pub(super) style: u16,
}

impl Paragraph {
    /// Whether the paragraph has hidden text, which its text leaves out.
    pub(super) fn hidden(&self) -> bool {
        self.flags.hidden()
    }

    /// What the style of the table around the paragraph sets about hiding text.
    pub(super) fn table(&self) -> Option<bool> {
        self.flags.table()
    }

    /// The tracked changes the paragraph holds.
    pub(super) fn changes(&self) -> ChangeFlags {
        self.flags.changes()
    }
}

// The flags take the two bytes `hidden` and `table` took, and the entry stays 48 bytes.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(size_of::<Paragraph>() == 48);

/// What a paragraph's index entry tells besides its text and place, in two bytes: whether
/// it has hidden text, what the style of the table around it sets about hiding text, and
/// the tracked changes it holds, in the high byte.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Flags(u16);

impl Flags {
    const HIDDEN: u16 = 1;
    /// Whether the table's style sets anything about hiding text, and what.
    const TABLE_SETS: u16 = 1 << 1;
    const TABLE_HIDES: u16 = 1 << 2;
    const CHANGES: u32 = 8;

    pub(super) fn new(hidden: bool, table: Option<bool>, changes: ChangeFlags) -> Self {
        let mut bits = u16::from(changes.bits()) << Self::CHANGES;
        if hidden {
            bits |= Self::HIDDEN;
        }
        match table {
            Some(true) => bits |= Self::TABLE_SETS | Self::TABLE_HIDES,
            Some(false) => bits |= Self::TABLE_SETS,
            None => {}
        }
        Self(bits)
    }

    pub(super) fn hidden(self) -> bool {
        self.0 & Self::HIDDEN != 0
    }

    pub(super) fn table(self) -> Option<bool> {
        (self.0 & Self::TABLE_SETS != 0).then_some(self.0 & Self::TABLE_HIDES != 0)
    }

    pub(super) fn changes(self) -> ChangeFlags {
        ChangeFlags::from_bits((self.0 >> Self::CHANGES) as u8)
    }

    /// The flags with what the paragraph's text says, as an edit leaves it: whether it has
    /// hidden text, and its changes. The table around it stays.
    pub(super) fn with_text(self, hidden: bool, changes: ChangeFlags) -> Self {
        Self::new(hidden, self.table(), changes)
    }
}

/// Namespace declarations of one element on the way to a paragraph, linked to the scope
/// around it. Only declarations are stored, and equal ones are shared, so a thousand rows
/// that each declare the same namespace cost one entry, not a thousand copies of the
/// bindings in scope.
pub(super) struct Scope {
    parent: Option<usize>,
    /// Prefix (empty for the default namespace) and URI.
    declared: Vec<(Box<str>, Box<str>)>,
}

impl Index {
    /// The bindings in scope at `scope`: prefix and URI, each prefix once with its
    /// innermost declaration, in the order they were declared. Where two prefixes name one
    /// namespace, the serializer takes the one declared last, as the source's most recent
    /// declaration.
    pub(super) fn bindings(&self, scope: usize) -> Vec<(String, String)> {
        let mut seen = HashSet::new();
        let mut bindings: Vec<(String, String)> = Vec::new();
        let mut current = Some(scope);
        while let Some(id) = current {
            let scope = &self.scopes[id];
            for (prefix, uri) in scope.declared.iter().rev() {
                if seen.insert(&**prefix) {
                    bindings.push((prefix.to_string(), uri.to_string()));
                }
            }
            current = scope.parent;
        }
        bindings.reverse();
        bindings
    }

    /// The prefixes declared on the way from `outer`, a scope around `scope`, in to it, but
    /// in the `skipped` scopes next to `outer`; `None` when `outer` is not around `scope`.
    pub(super) fn declared_inside(
        &self,
        scope: usize,
        outer: usize,
        skipped: usize,
    ) -> Option<HashSet<&str>> {
        let mut chain = Vec::new();
        let mut current = scope;
        while current != outer {
            chain.push(current);
            current = self.scopes[current].parent?;
        }
        let inner = chain.len().checked_sub(skipped)?;
        Some(
            chain[..inner]
                .iter()
                .flat_map(|&id| self.scopes[id].declared.iter())
                .map(|(prefix, _)| &**prefix)
                .collect(),
        )
    }

    /// The complex fields open where paragraph `id` starts.
    pub(super) fn fields(&self, id: usize) -> FieldState<'_> {
        self.field_states.state(self.paragraphs[id].fields)
    }

    /// The complex fields open at `offset` of the original main part, between blocks:
    /// those open where the first paragraph at or after it starts, since only paragraphs
    /// hold field characters, or at the end of the part.
    pub(super) fn fields_at(&self, offset: usize) -> FieldState<'_> {
        let opened = &self.paragraphs[..self.opened];
        let next = opened.partition_point(|paragraph| paragraph.range.start < offset);
        let id = opened
            .get(next)
            .map_or(self.end_fields, |paragraph| paragraph.fields);
        self.field_states.state(id)
    }

    /// A new scope inside `parent` that declares `declared`, as an inserted block declares
    /// the namespaces its scope lacks.
    pub(super) fn add_scope(
        &mut self,
        parent: usize,
        declared: Vec<(Box<str>, Box<str>)>,
    ) -> usize {
        self.scopes.push(Scope {
            parent: Some(parent),
            declared,
        });
        self.scopes.len() - 1
    }
}

pub(super) enum IndexError {
    Xml(XmlError),
    Io(io::Error),
    NotWordDocument,
    /// The paragraphs name more distinct style ids than [`StyleIds`] numbers: the part was
    /// read up to `read`, the end of the paragraph that names one too many.
    TooManyStyleIds {
        read: u64,
    },
    /// A paragraph, table, content control, row or cell, named by its local name, lies
    /// inside a tracked change between blocks, rows or cells (see [`Context::Change`]).
    BlockInsideChange {
        element: &'static str,
    },
}

impl From<ScanError> for IndexError {
    fn from(error: ScanError) -> Self {
        match error {
            ScanError::Xml(error) => Self::Xml(error),
            ScanError::Io(error) => Self::Io(error),
        }
    }
}

impl From<XmlError> for IndexError {
    fn from(error: XmlError) -> Self {
        Self::Xml(error)
    }
}

impl Index {
    /// Indexes a main part read from `input`, refusing it as [`Scanner`] does. `hiding`
    /// tells which runs are hidden; their text is left out.
    pub(super) fn build(
        input: impl BufRead,
        limits: &Limits,
        hiding: &Hiding,
    ) -> Result<Self, IndexError> {
        Self::build_within(input, limits, hiding, &[])
    }

    /// Indexes XML read from `input` as [`Index::build`] does, with `bindings` (prefix and
    /// URI) in scope around it, as [`Scanner::within`] starts.
    pub(super) fn build_within(
        mut input: impl BufRead,
        limits: &Limits,
        hiding: &Hiding,
        bindings: &[(String, String)],
    ) -> Result<Self, IndexError> {
        let offset = skip_byte_order_mark(&mut input)? as usize;
        Builder {
            offset,
            scanner: Scanner::within(input, limits, bindings),
            frames: Vec::new(),
            partials: Vec::new(),
            body: None,
            paragraphs: Vec::new(),
            scopes: vec![Scope {
                parent: None,
                declared: Vec::new(),
            }],
            shared_scopes: HashMap::new(),
            fields: OpenFields::new(),
            word: None,
            text: String::new(),
            roles: Vec::new(),
            tables: Vec::new(),
            hiding,
            drawing_ids: 0,
            styles: StyleIds::default(),
            changes: false,
            controls: Vec::new(),
        }
        .run()
    }
}

/// What the children of an element mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Context {
    Document,
    Container,
    Table,
    /// `w:tblPr` of a table: its `w:tblStyle` names the table style.
    TableProperties,
    Row,
    /// `w:trPr` of a row, before its cells: its `w:gridBefore` places the first cell.
    RowProperties,
    /// `w:tcPr` of a cell, before its blocks: its `w:gridSpan` and `w:vMerge` place the
    /// cell.
    CellProperties,
    /// A content control; its `w:sdtContent` holds what the given context holds.
    ContentControl(Holds),
    /// A tracked change between blocks, rows or cells (`w:ins`, `w:del`, `w:moveFrom`,
    /// `w:moveTo`) and everything inside it. The schema lets it hold runs only, but Word
    /// shows a paragraph inside a `w:ins` of the body as inserted, and docxee would leave
    /// it out: a block, row or cell here refuses the part.
    Change,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Holds {
    Blocks,
    Rows,
    Cells,
}

/// A scope by the scope around it and its own declarations.
type ScopeKey = (usize, Vec<(Box<str>, Box<str>)>);

/// What closing an element completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Completes {
    Nothing,
    Body,
    Table,
    Row,
    Cell,
    ContentControl,
}

struct Frame {
    context: Context,
    completes: Completes,
    scope: usize,
    /// Offset of the element's start tag.
    start: usize,
}

/// A structure under construction, innermost last.
enum Partial {
    Container(Container),
    Table(Table),
    Row(Row),
}

/// Records a tracked change met outside paragraphs for the innermost structure whose own
/// markup holds it, so that it leaves with the block: the content control, cell, row or
/// table. Returns `false` when no block owns it, as between blocks of the body; the part
/// does then.
fn note_change(
    frames: &[Frame],
    partials: &mut [Partial],
    tables: &mut [OpenTable],
    controls: &mut [bool],
) -> bool {
    let owner = frames
        .iter()
        .rev()
        .map(|frame| frame.completes)
        .find(|&completes| completes != Completes::Nothing);
    match (
        owner,
        partials.last_mut(),
        tables.last_mut(),
        controls.last_mut(),
    ) {
        (Some(Completes::Table), Some(Partial::Table(table)), _, _) => table.changes = true,
        (Some(Completes::Row), Some(Partial::Row(row)), _, _) => row.changes = true,
        (Some(Completes::Cell), _, Some(table), _) => table.cell.change(),
        (Some(Completes::ContentControl), _, _, Some(control)) => *control = true,
        _ => return false,
    }
    true
}

/// The WordprocessingML elements that shape the block structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Name {
    Document,
    Body,
    P,
    Tbl,
    TblPr,
    TblStyle,
    TblGrid,
    GridCol,
    Tr,
    TrPr,
    TblHeader,
    Tc,
    TcPr,
    GridBefore,
    GridAfter,
    GridSpan,
    VMerge,
    Sdt,
    SdtContent,
    CustomXml,
    /// `w:ins`, `w:del`, `w:moveFrom` or `w:moveTo`.
    Change,
    Other,
}

impl Name {
    pub(super) fn of(local: &str) -> Self {
        match local {
            "document" => Self::Document,
            "body" => Self::Body,
            "p" => Self::P,
            "tbl" => Self::Tbl,
            "tblPr" => Self::TblPr,
            "tblStyle" => Self::TblStyle,
            "tblGrid" => Self::TblGrid,
            "gridCol" => Self::GridCol,
            "tr" => Self::Tr,
            "trPr" => Self::TrPr,
            "tblHeader" => Self::TblHeader,
            "tc" => Self::Tc,
            "tcPr" => Self::TcPr,
            "gridBefore" => Self::GridBefore,
            "gridAfter" => Self::GridAfter,
            "gridSpan" => Self::GridSpan,
            "vMerge" => Self::VMerge,
            "sdt" => Self::Sdt,
            "sdtContent" => Self::SdtContent,
            "customXml" => Self::CustomXml,
            "ins" | "del" | "moveFrom" | "moveTo" => Self::Change,
            _ => Self::Other,
        }
    }
}

/// What the builder needs from a start or empty tag, owned so that the scanner's buffer is
/// free for the next event.
struct Opened {
    space: Space,
    name: Name,
    empty: bool,
    /// Namespaces the element declares, when it declares any.
    declared: Option<Vec<Binding>>,
    /// `w:val` of a `w:tblStyle` or a `w:tblHeader`.
    value: Option<String>,
    /// What a property that places cells on the grid says.
    property: Option<Property>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Role {
    /// `w:pPr` as the first child of the paragraph: its `w:pStyle` names the paragraph
    /// style.
    ParagraphProperties,
    /// The first `w:rPr` of those properties: the paragraph's mark, whose children record
    /// the mark's own tracked changes.
    Mark,
    /// A run, with what its properties say and whether it has had a child yet.
    Run {
        format: RunFormat,
        started: bool,
    },
    /// `w:rPr` as the first child of a run: `w:vanish`, `w:specVanish` and `w:rStyle`
    /// decide whether the run is hidden.
    RunProperties,
    /// `w:t` of a run; hidden text counts but is left out.
    Text {
        hidden: bool,
    },
    Other,
}

struct Builder<'h, R> {
    /// Length of a byte order mark the scanner does not see.
    offset: usize,
    scanner: Scanner<R>,
    frames: Vec<Frame>,
    partials: Vec<Partial>,
    body: Option<Container>,
    paragraphs: Vec<Paragraph>,
    scopes: Vec<Scope>,
    /// Scope ids by parent and declarations, so that equal scopes are stored once.
    shared_scopes: HashMap<ScopeKey, usize>,
    /// Complex fields open at this point of the part, and the states stored for the
    /// paragraphs.
    fields: OpenFields<FieldStates>,
    /// Namespace of the root element, once it is seen.
    word: Option<Space>,
    /// Text of the paragraph being read, reused between paragraphs.
    text: String,
    /// Open elements inside the paragraph being read, reused between paragraphs.
    roles: Vec<Role>,
    /// The tables being read, innermost last.
    tables: Vec<OpenTable>,
    hiding: &'h Hiding,
    /// The largest drawing id seen so far.
    drawing_ids: u64,
    /// The ids that the `w:pStyle` of paragraphs read so far name.
    styles: StyleIds,
    /// Whether tracked changes that no block owns were met.
    changes: bool,
    /// For each content control being read, innermost last, whether its own markup holds
    /// tracked changes.
    controls: Vec<bool>,
}

impl<R: BufRead> Builder<'_, R> {
    fn run(mut self) -> Result<Index, IndexError> {
        loop {
            let start = self.position();
            let opened = {
                let scanned = self.scanner.next()?;
                match scanned.event {
                    Event::Start(ref element) | Event::Empty(ref element) => {
                        let local = element.local_name();
                        let local = local.as_ref();
                        if has_drawing_id(local)
                            && let Some(id) = drawing_id(element)
                        {
                            self.drawing_ids = self.drawing_ids.max(id);
                        }
                        let name = Name::of(local);
                        if self.word == Some(scanned.space)
                            && changes::is_change(local)
                            && !note_change(
                                &self.frames,
                                &mut self.partials,
                                &mut self.tables,
                                &mut self.controls,
                            )
                        {
                            self.changes = true;
                        }
                        // What a fill needs of a cell: its children, its properties and
                        // its row's, read in place (see `fill/cell.rs`).
                        if let Some(parent) = self.frames.last()
                            && let Some(table) = self.tables.last_mut()
                        {
                            let in_word = self.word == Some(scanned.space);
                            if parent.completes == Completes::Cell {
                                table.cell.child(in_word, scanned.space, name, local);
                            } else if in_word && parent.context == Context::CellProperties {
                                table.cell.property(local, || {
                                    scanned.namespaces.attribute(element, scanned.space, "val")
                                });
                            } else if in_word && parent.context == Context::RowProperties {
                                table.row_tracked |= CellMarkup::tracks_row(local);
                            }
                        }
                        Opened {
                            space: scanned.space,
                            name,
                            empty: matches!(scanned.event, Event::Empty(_)),
                            declared: (!scanned.declared.is_empty())
                                .then(|| scanned.declared.to_vec()),
                            value: matches!(name, Name::TblStyle | Name::TblHeader)
                                .then(|| {
                                    scanned.namespaces.attribute(element, scanned.space, "val")
                                })
                                .flatten()
                                .map(|value| value.into_owned()),
                            property: matches!(
                                name,
                                Name::GridBefore | Name::GridSpan | Name::VMerge
                            )
                            .then(|| {
                                Property::read(
                                    local,
                                    scanned.namespaces.attribute(element, scanned.space, "val"),
                                )
                            })
                            .flatten(),
                        }
                    }
                    Event::End(_) => {
                        self.close();
                        continue;
                    }
                    Event::Eof => break,
                    Event::Text(ref text)
                        if self.frames.is_empty() && !text.trim_ascii().is_empty() =>
                    {
                        return Err(outside_root());
                    }
                    Event::CData(_) | Event::GeneralRef(_) if self.frames.is_empty() => {
                        return Err(outside_root());
                    }
                    _ => continue,
                }
            };
            self.open(opened, start)?;
        }
        let length = self.position() as u64;
        let word = self.word.and_then(Space::word_uri);
        let end_fields = self.fields.store();
        // The vectors doubled while growing; the index lives as long as the document.
        self.paragraphs.shrink_to_fit();
        self.styles.shrink_to_fit();
        match (self.body, word) {
            (Some(body), Some(word)) => Ok(Index {
                body,
                opened: self.paragraphs.len(),
                end_fields,
                paragraphs: self.paragraphs,
                scopes: self.scopes,
                field_states: self.fields.into_states(),
                word,
                length,
                drawing_ids: self.drawing_ids,
                relationship_ids: self.scanner.relationship_ids(),
                word_ids: self.scanner.word_ids(),
                styles: self.styles,
                changes: self.changes,
            }),
            _ => Err(IndexError::NotWordDocument),
        }
    }

    /// Offset in the part, byte order mark included.
    fn position(&self) -> usize {
        self.offset + usize::try_from(self.scanner.position()).expect("a part fits in memory")
    }

    fn open(&mut self, opened: Opened, start: usize) -> Result<(), IndexError> {
        let Some(parent) = self.frames.last() else {
            if self.word.is_some() {
                return Err(XmlError::Malformed {
                    message: "more than one root element".to_owned(),
                }
                .into());
            }
            if opened.space.word_uri().is_none() || opened.name != Name::Document {
                return Err(IndexError::NotWordDocument);
            }
            self.word = Some(opened.space);
            let scope = self.scope_with(opened.declared.as_deref(), 0);
            self.push(
                Context::Document,
                Completes::Nothing,
                scope,
                start,
                opened.empty,
            );
            return Ok(());
        };
        let (parent_context, parent_scope, parent_completes) =
            (parent.context, parent.scope, parent.completes);
        let word = self.word == Some(opened.space);
        if parent_context == Context::Container && word && opened.name == Name::P {
            let table = self.tables.last().and_then(|table| table.hiding);
            let fields = self.fields.store();
            let (text, hidden, changes, style) = if opened.empty {
                (Box::default(), false, ChangeFlags::default(), 0)
            } else {
                self.paragraph_text(table)?
            };
            let end = self.position();
            let id = self.paragraphs.len();
            let style = self.styles.compact(id, style);
            self.paragraphs.push(Paragraph {
                range: start..end,
                scope: parent_scope,
                text,
                flags: Flags::new(hidden, table, changes),
                fields,
                style,
            });
            self.container().blocks.push(BlockNode::Paragraph(id));
            return Ok(());
        }
        if parent_context == Context::TableProperties
            && word
            && opened.name == Name::TblStyle
            && let Some(table) = self.tables.last_mut()
        {
            table.hiding = self.hiding.table_style(opened.value.as_deref());
        }
        if parent_context == Context::RowProperties && word && opened.name == Name::TblHeader {
            self.row().header = opened.value.as_deref().is_none_or(styles::on);
        }
        if word
            && let Some(property) = opened.property
            && matches!(
                (parent_context, property),
                (Context::RowProperties, Property::GridBefore(_))
                    | (
                        Context::CellProperties,
                        Property::GridSpan(_) | Property::VerticalMerge(_)
                    )
            )
        {
            self.grid().set(property);
        }
        let (context, completes) = if !word {
            (foreign(parent_context), Completes::Nothing)
        } else if opened.name == Name::TrPr
            && parent_completes == Completes::Row
            && self.grid().reads_row_properties()
        {
            (Context::RowProperties, Completes::Nothing)
        } else if opened.name == Name::TcPr && parent_completes == Completes::Cell && {
            let empty = self.container().blocks.is_empty();
            self.grid().reads_cell_properties(empty)
        } {
            (Context::CellProperties, Completes::Nothing)
        } else {
            classify(parent_context, opened.name, self.body.is_some())?
        };
        let scope = if matches!(context, Context::Other | Context::Change) {
            parent_scope
        } else {
            self.scope_with(opened.declared.as_deref(), parent_scope)
        };
        self.push(context, completes, scope, start, opened.empty);
        Ok(())
    }

    fn push(
        &mut self,
        context: Context,
        completes: Completes,
        scope: usize,
        start: usize,
        empty: bool,
    ) {
        match completes {
            Completes::Nothing => {}
            Completes::Body => {
                self.partials.push(Partial::Container(Container::default()));
            }
            Completes::ContentControl => {
                self.partials.push(Partial::Container(Container::default()));
                self.controls.push(false);
            }
            Completes::Table => {
                self.partials.push(Partial::Table(Table::default()));
                self.tables.push(OpenTable {
                    hiding: self.hiding.table_style(None),
                    grid: GridReader::default(),
                    row_tracked: false,
                    cell: CellMarkup::default(),
                });
            }
            Completes::Row => {
                self.partials.push(Partial::Row(Row::default()));
                self.grid().start_row();
                self.open_table().row_tracked = false;
            }
            Completes::Cell => {
                self.partials.push(Partial::Container(Container::default()));
                self.grid().start_cell();
                let table = self.open_table();
                table.cell = CellMarkup::in_row(table.row_tracked);
            }
        }
        self.frames.push(Frame {
            context,
            completes,
            scope,
            start,
        });
        if empty {
            self.close();
        }
    }

    fn close(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        // A table or content control sits in a container, whose frame is the parent's.
        let range = frame.start..self.position();
        let scope = self.frames.last().map_or(0, |parent| parent.scope);
        match frame.completes {
            Completes::Nothing => {}
            Completes::Body => {
                if let Some(Partial::Container(body)) = self.partials.pop() {
                    self.body = Some(body);
                }
            }
            Completes::Table => {
                let hiding = self.tables.pop().and_then(|table| table.hiding);
                if let Some(Partial::Table(mut table)) = self.partials.pop() {
                    table.range = range;
                    table.scope = scope;
                    table.hiding = hiding;
                    // The index lives as long as the document: rows, cells and their
                    // blocks keep no room to grow.
                    table.rows.shrink_to_fit();
                    self.container()
                        .blocks
                        .push(BlockNode::Table(Box::new(table)));
                }
            }
            Completes::Row => {
                if let Some(Partial::Row(mut row)) = self.partials.pop() {
                    row.range = range;
                    row.scope = scope;
                    row.cells.shrink_to_fit();
                    // Between a row and its table lies a content control or custom XML.
                    row.wrapped = self
                        .frames
                        .last()
                        .is_some_and(|parent| parent.completes != Completes::Table);
                    self.table().rows.push(row);
                }
                self.grid().end_row();
            }
            Completes::Cell => {
                if let Some(Partial::Container(mut content)) = self.partials.pop() {
                    content.blocks.shrink_to_fit();
                    let (grid, continues, top) = self.grid().end_cell();
                    if let Some((row, cell)) = top
                        && let Some(top) = self
                            .table_of_row()
                            .rows
                            .get_mut(row)
                            .and_then(|row| row.cells.get_mut(cell))
                    {
                        top.grid.extend_down();
                    }
                    let markup = self.open_table().cell;
                    self.row().cells.push(CellNode {
                        content,
                        grid,
                        markup,
                        continues,
                    });
                }
            }
            Completes::ContentControl => {
                let changes = self.controls.pop().unwrap_or_default();
                if let Some(Partial::Container(content)) = self.partials.pop() {
                    self.container()
                        .blocks
                        .push(BlockNode::ContentControl(Box::new(ContentControl {
                            range,
                            scope,
                            content,
                            changes,
                        })));
                }
            }
        }
    }

    // The innermost partial matches the context: elements between an owner and its
    // children (custom XML, row and cell content controls) push no partial of their own.

    fn container(&mut self) -> &mut Container {
        match self.partials.last_mut() {
            Some(Partial::Container(container)) => container,
            _ => unreachable!("a block context has a container innermost"),
        }
    }

    fn table(&mut self) -> &mut Table {
        match self.partials.last_mut() {
            Some(Partial::Table(table)) => table,
            _ => unreachable!("a row context has a table innermost"),
        }
    }

    fn row(&mut self) -> &mut Row {
        match self.partials.last_mut() {
            Some(Partial::Row(row)) => row,
            _ => unreachable!("a cell context has a row innermost"),
        }
    }

    /// The table of the innermost row, once a cell of the row has ended.
    fn table_of_row(&mut self) -> &mut Table {
        match self.partials.iter_mut().rev().nth(1) {
            Some(Partial::Table(table)) => table,
            _ => unreachable!("a row context has a table under its row"),
        }
    }

    /// The grid of the innermost table.
    fn grid(&mut self) -> &mut GridReader {
        &mut self.open_table().grid
    }

    /// The innermost table being read.
    fn open_table(&mut self) -> &mut OpenTable {
        self.tables
            .last_mut()
            .expect("rows, cells and their properties lie in a table")
    }

    /// The scope inside an element: the parent scope, or a new one when the element
    /// declares namespaces.
    fn scope_with(&mut self, declared: Option<&[Binding]>, parent: usize) -> usize {
        let Some(declared) = declared else {
            return parent;
        };
        let declared: Vec<(Box<str>, Box<str>)> = declared
            .iter()
            .map(|binding| (binding.prefix.clone(), binding.uri.clone()))
            .collect();
        let key = (parent, declared);
        if let Some(&id) = self.shared_scopes.get(&key) {
            return id;
        }
        let id = self.scopes.len();
        self.scopes.push(Scope {
            parent: Some(parent),
            declared: key.1.clone(),
        });
        self.shared_scopes.insert(key, id);
        id
    }

    /// Reads a paragraph up to its end tag and returns its text, whether it has hidden
    /// text, see [`ParagraphReader::read`], the tracked changes it holds, and the position
    /// in [`Builder::styles`] of the id its `w:pStyle` names. `table` is what the
    /// surrounding table's style sets.
    fn paragraph_text(
        &mut self,
        table: Option<bool>,
    ) -> Result<(Box<str>, bool, ChangeFlags, usize), IndexError> {
        let mut reader = ParagraphReader::new(
            self.word,
            self.hiding,
            &mut self.text,
            &mut self.roles,
            &mut self.fields,
            table,
        )
        .naming_styles(&mut self.styles);
        let hidden = reader.read(&mut self.scanner, &mut self.drawing_ids)?;
        let (text, changes, style) = (reader.text.as_str().into(), reader.changes, reader.style);
        let style = style.ok_or_else(|| IndexError::TooManyStyleIds {
            read: self.position() as u64,
        })?;
        Ok((text, hidden, changes, style))
    }
}

/// A table being read: what its style sets about hiding text, which its paragraphs take,
/// its grid, and what a fill needs of the row and the cell being read.
struct OpenTable {
    hiding: Option<bool>,
    grid: GridReader,
    /// Whether the properties of the row being read record its insertion or deletion.
    row_tracked: bool,
    /// What the markup of the cell being read holds besides its blocks.
    cell: CellMarkup,
}

/// State of the paragraph being read.
pub(super) struct ParagraphReader<'a> {
    word: Option<Space>,
    hiding: &'a Hiding,
    text: &'a mut String,
    roles: &'a mut Vec<Role>,
    /// Complex fields open at this point.
    fields: &'a mut OpenFields<FieldStates>,
    /// What the surrounding table's style sets.
    table: Option<bool>,
    /// What the paragraph's `w:pStyle` sets; `None` until one is seen, and then the
    /// default paragraph style applies.
    paragraph_style: Option<Option<bool>>,
    /// Whether the paragraph has had a child element yet.
    started: bool,
    /// Whether hidden text was left out.
    hidden: bool,
    /// Whether the paragraph's properties have had a `w:rPr` yet: the first is the mark.
    marked: bool,
    /// The tracked changes read so far.
    pub(super) changes: ChangeFlags,
    /// Where the id the paragraph's `w:pStyle` names is looked up, when it is.
    styles: Option<&'a mut StyleIds>,
    /// The position of that id in `styles`, 0 until one is seen; `None` when it is new and
    /// `styles` numbers no more ids.
    style: Option<usize>,
}

impl<'a> ParagraphReader<'a> {
    /// A reader of the paragraph whose start tag the scanner has just read, which appends
    /// its text to `text` and keeps its open elements in `roles`, both emptied first, and
    /// steps `fields`, the complex fields open where it starts, through its field
    /// characters. `table` is what the style of the table around it sets.
    pub(super) fn new(
        word: Option<Space>,
        hiding: &'a Hiding,
        text: &'a mut String,
        roles: &'a mut Vec<Role>,
        fields: &'a mut OpenFields<FieldStates>,
        table: Option<bool>,
    ) -> Self {
        text.clear();
        roles.clear();
        Self {
            word,
            hiding,
            text,
            roles,
            fields,
            table,
            paragraph_style: None,
            started: false,
            hidden: false,
            marked: false,
            changes: ChangeFlags::default(),
            styles: None,
            style: Some(0),
        }
    }

    /// The same reader, which also looks the id the paragraph's `w:pStyle` names up in
    /// `styles`, adding it when it is new.
    fn naming_styles(self, styles: &'a mut StyleIds) -> Self {
        Self {
            styles: Some(styles),
            ..self
        }
    }

    /// Reads the paragraph up to its end tag: `w:t` content, `w:tab` as a tab, `w:br` or
    /// `w:cr` as a line feed and `w:noBreakHyphen` as [`names::NO_BREAK_HYPHEN`], for
    /// children of runs that belong to the paragraph, are not hidden and are not field
    /// code, skipping subtrees that [`names::hides_text`] names. Returns whether hidden
    /// text was left out, and raises `drawing_ids` to the largest drawing id inside. The
    /// tracked changes the paragraph holds, in the subtrees skipped for text too, are left
    /// in [`ParagraphReader::changes`].
    pub(super) fn read<R: BufRead>(
        &mut self,
        scanner: &mut Scanner<R>,
        drawing_ids: &mut u64,
    ) -> Result<bool, ScanError> {
        let mut skipped = 0usize;
        loop {
            let Scanned {
                space,
                event,
                namespaces,
                ..
            } = scanner.next()?;
            let in_text = if skipped == 0 {
                match self.roles.last() {
                    Some(Role::Text { hidden }) => Some(*hidden),
                    _ => None,
                }
            } else {
                None
            };
            if let Event::Start(ref element) | Event::Empty(ref element) = event {
                let local = element.local_name();
                let local = local.as_ref();
                // Drawings are skipped for their text, but not for their ids, and nothing
                // is skipped for its changes.
                if has_drawing_id(local)
                    && let Some(id) = drawing_id(element)
                {
                    *drawing_ids = (*drawing_ids).max(id);
                }
                if self.word == Some(space) {
                    let in_mark = skipped == 0 && self.roles.last() == Some(&Role::Mark);
                    self.changes.note(local, in_mark);
                }
            }
            match event {
                Event::Start(element) => {
                    if skipped > 0 {
                        skipped += 1;
                    } else {
                        match self.open(space, &element, namespaces) {
                            Some(role) => self.roles.push(role),
                            None => skipped = 1,
                        }
                    }
                }
                Event::Empty(element) => {
                    if skipped == 0 {
                        self.open(space, &element, namespaces);
                    }
                }
                Event::End(_) => {
                    if skipped > 0 {
                        skipped -= 1;
                    } else if self.roles.pop().is_none() {
                        return Ok(self.hidden);
                    }
                }
                Event::Text(chunk) => match in_text {
                    Some(false) => self.text.push_str(&chunk.xml10_content()),
                    Some(true) => self.hidden |= !chunk.is_empty(),
                    None => {}
                },
                Event::CData(chunk) => match in_text {
                    Some(false) => self.text.push_str(&chunk),
                    Some(true) => self.hidden |= !chunk.is_empty(),
                    None => {}
                },
                Event::GeneralRef(reference) => match in_text {
                    Some(false) => self.text.push(reference_char(&reference)?),
                    Some(true) => self.hidden = true,
                    None => {}
                },
                _ => {}
            }
        }
    }

    /// The role of an element opened inside the paragraph, or `None` when its subtree does
    /// not matter.
    ///
    /// Properties count only as the first child of their paragraph or run, where the schema
    /// puts them, and nothing inside a property element is read: the paragraph tree follows
    /// the same rules, so both read any markup the same way. A tab or break of a visible run
    /// appends its character.
    fn open(
        &mut self,
        space: Space,
        element: &BytesStart<'_>,
        namespaces: &Namespaces,
    ) -> Option<Role> {
        let word = self.word == Some(space);
        let local = element.local_name();
        let local = local.as_ref();
        let first = match self.roles.last_mut() {
            None => !std::mem::replace(&mut self.started, true),
            Some(Role::Run { started, .. }) => !std::mem::replace(started, true),
            Some(_) => false,
        };
        match self.roles.last().copied() {
            Some(Role::ParagraphProperties) => {
                if word && local == "pStyle" && self.paragraph_style.is_none() {
                    let id = namespaces.attribute(element, space, "val");
                    self.paragraph_style = Some(self.hiding.paragraph_style(id.as_deref()));
                    if let Some(styles) = self.styles.as_deref_mut() {
                        self.style = styles.position(id.as_deref());
                    }
                }
                if word && local == "rPr" && !std::mem::replace(&mut self.marked, true) {
                    return Some(Role::Mark);
                }
                return None;
            }
            Some(Role::Mark) => return None,
            Some(Role::RunProperties) => {
                // Only these decide hiding; reading `w:val` of every other property (fonts,
                // sizes, languages) would cost a lookup per property of every run.
                if word && matches!(local, "vanish" | "specVanish" | "rStyle") {
                    let value = namespaces.attribute(element, space, "val");
                    let run = self.roles.len() - 2;
                    if let Some(Role::Run { format, .. }) = self.roles.get_mut(run) {
                        format.apply(local, value.as_deref(), self.hiding);
                    }
                }
                return None;
            }
            _ => {}
        }
        let parent = self.roles.last().copied();
        if word && first && local == "pPr" && parent.is_none() {
            return Some(Role::ParagraphProperties);
        }
        if word && first && local == "rPr" && matches!(parent, Some(Role::Run { .. })) {
            return Some(Role::RunProperties);
        }
        if names::hides_text(word, space == Space::Compatibility, local) {
            return None;
        }
        if !word {
            return Some(Role::Other);
        }
        if local == "r" {
            return Some(Role::Run {
                format: RunFormat::default(),
                started: false,
            });
        }
        if let Some(Role::Run { format, .. }) = parent {
            if local == "fldChar" {
                let kind = namespaces.attribute(element, space, "fldCharType");
                self.fields.step(kind.as_deref());
                return Some(Role::Other);
            }
            let paragraph = self
                .paragraph_style
                .unwrap_or_else(|| self.hiding.paragraph_style(None));
            let hidden = self.hiding.hidden(format, paragraph, self.table) || self.fields.in_code();
            match local {
                "t" => return Some(Role::Text { hidden }),
                "tab" | "br" | "cr" | "noBreakHyphen" if hidden => self.hidden = true,
                "tab" => self.text.push('\t'),
                "br" | "cr" => self.text.push('\n'),
                "noBreakHyphen" => self.text.push(names::NO_BREAK_HYPHEN),
                _ => {}
            }
        }
        Some(Role::Other)
    }
}

/// Text before or after the root element, which a tree parser refuses.
pub(super) fn outside_root() -> IndexError {
    IndexError::Xml(XmlError::Malformed {
        message: "text outside the root element".to_owned(),
    })
}

/// The context of a WordprocessingML element and what closing it completes. A block, row
/// or cell inside a tracked change between them is refused: Word shows it, and docxee
/// would leave it out.
pub(super) fn classify(
    parent: Context,
    name: Name,
    has_body: bool,
) -> Result<(Context, Completes), IndexError> {
    let element = match name {
        Name::P => "p",
        Name::Tbl => "tbl",
        Name::Sdt => "sdt",
        Name::Tr => "tr",
        Name::Tc => "tc",
        _ => "",
    };
    if parent == Context::Change && !element.is_empty() {
        return Err(IndexError::BlockInsideChange { element });
    }
    Ok(match (parent, name) {
        (Context::Document, Name::Body) if !has_body => (Context::Container, Completes::Body),
        (Context::Container, Name::Tbl) => (Context::Table, Completes::Table),
        (Context::Container, Name::Sdt) => (
            Context::ContentControl(Holds::Blocks),
            Completes::ContentControl,
        ),
        (Context::Table, Name::Tr) => (Context::Row, Completes::Row),
        (Context::Table, Name::TblPr) => (Context::TableProperties, Completes::Nothing),
        (Context::Table, Name::Sdt) => (Context::ContentControl(Holds::Rows), Completes::Nothing),
        (Context::Row, Name::Tc) => (Context::Container, Completes::Cell),
        (Context::Row, Name::Sdt) => (Context::ContentControl(Holds::Cells), Completes::Nothing),
        (Context::Container | Context::Table | Context::Row, Name::CustomXml) => {
            (parent, Completes::Nothing)
        }
        (Context::ContentControl(holds), Name::SdtContent) => (
            match holds {
                Holds::Blocks => Context::Container,
                Holds::Rows => Context::Table,
                Holds::Cells => Context::Row,
            },
            Completes::Nothing,
        ),
        (Context::Container | Context::Table | Context::Row, Name::Change)
        | (Context::Change, _) => (Context::Change, Completes::Nothing),
        _ => (Context::Other, Completes::Nothing),
    })
}

/// The context of an element outside the document's WordprocessingML namespace: inside a
/// tracked change between blocks it stays there, so that a block deeper down is refused
/// as [`classify`] refuses one.
pub(super) fn foreign(parent: Context) -> Context {
    if parent == Context::Change {
        Context::Change
    } else {
        Context::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::paragraph::{ParagraphTree, Visibility};

    const WORD_LIKE: &str = include_str!("../../tests/fixtures/word-like/word/document.xml");
    const WORD_LIKE_STYLES: &str = include_str!("../../tests/fixtures/word-like/word/styles.xml");

    fn styles() -> Hiding {
        Hiding::read_bytes(WORD_LIKE_STYLES.as_bytes(), &Limits::default()).expect("styles read")
    }

    /// The edit path finds a fragment in the streamed text and edits the tree: both must
    /// read every paragraph the same way, its style and tracked changes included, which an
    /// edit reads again from the tree.
    #[test]
    fn streamed_text_equals_tree_text_for_every_paragraph() {
        let hiding = styles();
        let index = Index::build(WORD_LIKE.as_bytes(), &Limits::default(), &hiding)
            .ok()
            .expect("indexes");
        assert_eq!(index.paragraphs.len(), 27);
        for (id, paragraph) in index.paragraphs.iter().enumerate() {
            let xml = &WORD_LIKE[paragraph.range.clone()];
            let tree = ParagraphTree::parse(xml, &index.bindings(paragraph.scope), index.word)
                .expect("parses");
            let read = tree.text(Visibility {
                hiding: &hiding,
                table: paragraph.table(),
                fields: index.field_states.state(paragraph.fields),
            });
            assert_eq!(read.text.as_str(), &*paragraph.text, "{xml}");
            assert_eq!(read.hidden, paragraph.hidden(), "{xml}");
            assert_eq!(tree.style_id(), index.style(id), "{xml}");
            assert_eq!(tree.changes(), paragraph.changes(), "{xml}");
        }
        assert_eq!(
            (0..index.paragraphs.len())
                .filter_map(|id| index.style(id))
                .collect::<Vec<_>>(),
            ["Title", "HiddenPara"]
        );
        // `p7` holds an insertion and a deletion, `p13` a change of a run's properties.
        assert_eq!(
            index
                .paragraphs
                .iter()
                .map(|paragraph| paragraph.changes().bits())
                .filter(|&bits| bits != 0)
                .collect::<Vec<_>>(),
            [0b01, 0b10]
        );
    }

    /// Both readers find a paragraph's tracked changes wherever the markup puts them, in
    /// subtrees its text skips too, and take a change for the mark's only in the first
    /// `w:rPr` of a `w:pPr` that is the paragraph's first child. Bits: content 1,
    /// properties 2, and of the mark inserted 4, deleted 8, moved here 16, moved away 32.
    #[test]
    fn streamed_changes_equal_tree_changes_wherever_the_markup_puts_them() {
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let (content, properties) = (1, 2);
        let (inserted, deleted, moved_here, moved_away) = (4, 8, 16, 32);
        let run = "<w:r><w:t>a</w:t></w:r>";
        let cases: &[(&str, u8)] = &[
            ("", 0),
            ("<w:pPr/>", 0),
            ("<w:pPr><w:rPr/></w:pPr>", 0),
            ("<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>", deleted),
            ("<w:pPr><w:rPr><w:ins/></w:rPr></w:pPr>", inserted),
            ("<w:pPr><w:rPr><w:moveTo/></w:rPr></w:pPr>", moved_here),
            (
                "<w:pPr><w:rPr><w:b/><w:moveFrom/></w:rPr></w:pPr>",
                moved_away,
            ),
            (
                "<w:pPr><w:rPr><w:ins/><w:del/></w:rPr></w:pPr>",
                inserted | deleted,
            ),
            (
                r#"<w:pPr><w:pStyle w:val="A"/><w:rPr><w:del/></w:rPr></w:pPr>"#,
                deleted,
            ),
            ("<w:pPr> <w:rPr> <w:del></w:del> </w:rPr> </w:pPr>", deleted),
            (
                r#"<w:pPr xmlns:v="urn:w"><v:rPr><v:del/></v:rPr></w:pPr>"#,
                deleted,
            ),
            (
                "<w:pPr><w:pPrChange><w:pPr/></w:pPrChange><w:rPr><w:del/></w:rPr></w:pPr>",
                properties | deleted,
            ),
            (
                "<w:pPr><w:rPr><w:del/><w:rPrChange/></w:rPr></w:pPr>",
                properties | deleted,
            ),
            // Not the mark: a second `w:rPr`, another namespace, properties not first.
            ("<w:pPr><w:rPr/><w:rPr><w:del/></w:rPr></w:pPr>", content),
            ("<w:pPr><w:rPr><x:del/></w:rPr></w:pPr>", 0),
            ("<w:pPr><x:rPr><w:del/></x:rPr></w:pPr>", content),
            ("<x:pPr><w:rPr><w:del/></w:rPr></x:pPr>", content),
            ("<x:a/><w:pPr><w:rPr><w:del/></w:rPr></w:pPr>", content),
            (
                &format!("{run}<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>"),
                content,
            ),
            // Old properties, and inserted numbering.
            (
                "<w:pPr><w:rPr><w:rPrChange><w:rPr><w:del/></w:rPr></w:rPrChange></w:rPr></w:pPr>",
                properties | content,
            ),
            (
                "<w:pPr><w:pPrChange><w:pPr><w:rPr><w:del/></w:rPr></w:pPr></w:pPrChange></w:pPr>",
                properties | content,
            ),
            (
                "<w:pPr><w:numPr><w:ilvl w:val=\"0\"/><w:ins/></w:numPr></w:pPr>",
                content,
            ),
            (
                "<w:pPr><w:sectPr><w:sectPrChange/></w:sectPr></w:pPr>",
                properties,
            ),
            // Content, and properties of runs.
            (
                "<w:del><w:r><w:delText>a</w:delText></w:r></w:del>",
                content,
            ),
            (&format!("<w:ins>{run}</w:ins>"), content),
            (
                &format!("<w:hyperlink><w:ins>{run}</w:ins></w:hyperlink>"),
                content,
            ),
            (
                r#"<w:fldSimple w:instr="PAGE"><w:del><w:r><w:delText>1</w:delText></w:r></w:del></w:fldSimple>"#,
                content,
            ),
            (
                &format!(
                    r#"<w:moveFromRangeStart w:id="1" w:name="m"/><w:moveFrom>{run}</w:moveFrom><w:moveFromRangeEnd w:id="1"/>"#
                ),
                content,
            ),
            (
                r#"<w:customXmlInsRangeStart w:id="1"/><w:customXmlInsRangeEnd w:id="1"/>"#,
                content,
            ),
            (
                "<w:r><w:rPr><w:b/><w:rPrChange><w:rPr/></w:rPrChange></w:rPr><w:t>a</w:t></w:r>",
                properties,
            ),
            (
                "<w:r><w:rPr><w:rPrChange><w:rPr/></w:rPrChange></w:rPr></w:r><w:del><w:r/></w:del>",
                properties | content,
            ),
            // A paragraph of a text box, whose text the paragraph's leaves out.
            (
                "<w:r><w:pict><w:txbxContent><w:p><w:pPr><w:rPr><w:del/></w:rPr></w:pPr></w:p></w:txbxContent></w:pict></w:r>",
                content,
            ),
            (
                "<w:r><w:pict><w:txbxContent><w:tbl><w:tr><w:tc><w:tcPr><w:cellIns/></w:tcPr><w:p/></w:tc></w:tr></w:tbl></w:txbxContent></w:pict></w:r>",
                content,
            ),
        ];
        for &(markup, expected) in cases {
            let xml = format!(
                r#"<w:document xmlns:w="{w}" xmlns:x="urn:x"><w:body><w:p>{markup}<w:r><w:t>b</w:t></w:r></w:p></w:body></w:document>"#
            )
            .replace("urn:w", w);
            let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
                .ok()
                .expect("indexes");
            let paragraph = &index.paragraphs[0];
            let tree = ParagraphTree::parse(
                &xml[paragraph.range.clone()],
                &index.bindings(paragraph.scope),
                index.word,
            )
            .expect("parses");
            assert_eq!(paragraph.changes().bits(), expected, "{markup}");
            assert_eq!(tree.changes(), paragraph.changes(), "{markup}");
            assert!(!index.changes, "{markup}");
        }
    }

    /// Changes outside paragraphs belong to the innermost table, row, cell or content
    /// control whose own markup holds them, so that they leave with it, and to the part
    /// between blocks of the body; the paragraphs around them hold none.
    #[test]
    fn changes_outside_paragraphs_are_their_owners_or_the_parts() {
        let paragraph = "<w:p><w:r><w:t>a</w:t></w:r></w:p>";
        let cell = |markup: &str| format!("<w:tc>{markup}{paragraph}</w:tc>");
        let row = |markup: &str, cells: &str| format!("<w:tr>{markup}{cells}</w:tr>");
        let table = |markup: &str, rows: &str| format!("<w:tbl>{markup}{rows}</w:tbl>{paragraph}");
        let control = |markup: &str, content: &str| {
            format!("<w:sdt>{markup}<w:sdtContent>{content}</w:sdtContent></w:sdt>")
        };
        let plain_row = row("", &cell(""));
        let change = "<w:rPrChange><w:rPr/></w:rPrChange>";
        let marker = r#"<w:moveFromRangeStart w:id="1" w:name="m"/><w:moveFromRangeEnd w:id="1"/>"#;
        for (body, owners) in [
            (format!("{paragraph}{paragraph}"), ""),
            (format!("{marker}{paragraph}"), "part"),
            (
                format!("<w:ins><w:r><w:t>a</w:t></w:r></w:ins>{paragraph}"),
                "part",
            ),
            (
                format!("<w:customXml>{marker}{paragraph}</w:customXml>{paragraph}"),
                "part",
            ),
            (
                format!(
                    "{paragraph}<w:sectPr><w:sectPrChange><w:sectPr/></w:sectPrChange></w:sectPr>"
                ),
                "part",
            ),
            (
                table(
                    "<w:tblPr><w:tblPrChange><w:tblPr/></w:tblPrChange></w:tblPr>",
                    &plain_row,
                ),
                "table",
            ),
            (
                table(
                    "<w:tblGrid><w:tblGridChange><w:tblGrid/></w:tblGridChange></w:tblGrid>",
                    &plain_row,
                ),
                "table",
            ),
            (
                table("", &format!("{plain_row}{marker}{plain_row}")),
                "table",
            ),
            (
                table(
                    "",
                    &format!(
                        "<w:sdt><w:sdtPr><w:rPr>{change}</w:rPr></w:sdtPr><w:sdtContent>{plain_row}</w:sdtContent></w:sdt>"
                    ),
                ),
                "table",
            ),
            (
                table("", &row("<w:trPr><w:del/></w:trPr>", &cell(""))),
                "row",
            ),
            (
                table(
                    "",
                    &row(
                        "<w:trPr><w:trPrChange><w:trPr/></w:trPrChange></w:trPr>",
                        &cell(""),
                    ),
                ),
                "row",
            ),
            (
                table("", &row("", &format!("{}{marker}{}", cell(""), cell("")))),
                "row",
            ),
            (
                table("", &row("", &cell("<w:tcPr><w:cellIns/></w:tcPr>"))),
                "cell",
            ),
            (
                table(
                    "",
                    &row(
                        "",
                        &cell("<w:tcPr><w:tcPrChange><w:tcPr/></w:tcPrChange></w:tcPr>"),
                    ),
                ),
                "cell",
            ),
            (table("", &row("", &cell(marker))), "cell"),
            (
                control(
                    &format!("<w:sdtPr><w:rPr>{change}</w:rPr></w:sdtPr>"),
                    paragraph,
                ) + paragraph,
                "control",
            ),
            (
                control("", &format!("{marker}{paragraph}")) + paragraph,
                "control",
            ),
            (
                table(
                    "",
                    &row(
                        "",
                        &format!(
                            "<w:tc>{}</w:tc>",
                            control(
                                &format!("<w:sdtPr><w:rPr>{change}</w:rPr></w:sdtPr>"),
                                paragraph
                            )
                        ),
                    ),
                ),
                "control",
            ),
            (table("", &row("", &cell(&table("", &plain_row)))), ""),
            (
                table(
                    "",
                    &row(
                        "",
                        &cell(&table(
                            "<w:tblPr><w:tblPrChange><w:tblPr/></w:tblPrChange></w:tblPr>",
                            &plain_row,
                        )),
                    ),
                ),
                "table",
            ),
        ] {
            let xml = format!(
                r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
            );
            let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
                .ok()
                .expect("indexes");
            let mut found = Vec::new();
            if index.changes {
                found.push("part");
            }
            owners_in(&index.body, &mut found);
            assert_eq!(found.join(" "), owners, "{body}");
            assert!(
                index
                    .paragraphs
                    .iter()
                    .all(|paragraph| !paragraph.changes().any()),
                "{body}"
            );
        }
    }

    /// Names, in document order, each table, row, cell and content control in `container`
    /// whose own markup holds tracked changes.
    fn owners_in(container: &Container, found: &mut Vec<&'static str>) {
        for block in &container.blocks {
            match block {
                BlockNode::Paragraph(_) => {}
                BlockNode::Table(table) => {
                    if table.changes {
                        found.push("table");
                    }
                    for row in &table.rows {
                        if row.changes {
                            found.push("row");
                        }
                        for cell in &row.cells {
                            if cell.markup.changed() {
                                found.push("cell");
                            }
                            owners_in(&cell.content, found);
                        }
                    }
                }
                BlockNode::ContentControl(control) => {
                    if control.changes {
                        found.push("control");
                    }
                    owners_in(&control.content, found);
                }
            }
        }
    }

    /// An edit reads a paragraph's style again from its tree, and the outline reports what
    /// the index read: wherever the markup puts a `w:pStyle`, both must take the same one,
    /// the first of a `w:pPr` that is the paragraph's first child, or an edit that changes
    /// nothing else would change the style reported. That rule is docxee's and older than
    /// the outline; Word may read further, past an element of an ignorable namespace before
    /// the `w:pPr`.
    #[test]
    fn streamed_style_equals_tree_style_wherever_the_markup_puts_it() {
        let cases = [
            (r#"<w:pPr><w:pStyle w:val="A"/></w:pPr>"#, Some("A")),
            (
                r#"<w:pPr><w:jc w:val="left"/><w:pStyle w:val="A"/></w:pPr>"#,
                Some("A"),
            ),
            (
                r#"<w:pPr><w:pStyle w:val="A"/><w:pStyle w:val="B"/></w:pPr>"#,
                Some("A"),
            ),
            (r#"<w:pPr><w:pStyle/><w:pStyle w:val="B"/></w:pPr>"#, None),
            (r#"<w:pPr><w:pStyle w:val=""/></w:pPr>"#, Some("")),
            (r#"<w:pPr><w:pStyle x:val="A"/></w:pPr>"#, None),
            (r#"<w:pPr><x:pStyle w:val="A"/></w:pPr>"#, None),
            (
                r#"<w:pPr><w:rPr><w:pStyle w:val="A"/></w:rPr></w:pPr>"#,
                None,
            ),
            (
                r#"<w:r><w:t>a</w:t></w:r><w:pPr><w:pStyle w:val="A"/></w:pPr>"#,
                None,
            ),
            (r#"<w:pPr/><w:pPr><w:pStyle w:val="A"/></w:pPr>"#, None),
            (
                r#"<w:pPr><w:pStyle w:val="A"/><w:pPrChange><w:pPr><w:pStyle w:val="Old"/></w:pPr></w:pPrChange></w:pPr>"#,
                Some("A"),
            ),
            (
                r#"<w:pPr><w:pPrChange><w:pPr><w:pStyle w:val="Old"/></w:pPr></w:pPrChange></w:pPr>"#,
                None,
            ),
        ];
        for (content, expected) in cases {
            let xml = format!(
                concat!(
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
                    r#"xmlns:x="urn:x"><w:body><w:p>{}<w:r><w:t>b</w:t></w:r></w:p></w:body></w:document>"#
                ),
                content
            );
            let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
                .ok()
                .expect("indexes");
            let paragraph = &index.paragraphs[0];
            let tree = ParagraphTree::parse(
                &xml[paragraph.range.clone()],
                &index.bindings(paragraph.scope),
                index.word,
            )
            .expect("parses");
            assert_eq!(index.style(0), expected, "{content}");
            assert_eq!(tree.style_id(), expected, "{content}");
        }
    }

    #[test]
    fn ranges_cover_whole_elements_after_a_byte_order_mark() {
        let xml = concat!(
            "\u{feff}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p/></w:body></w:document>"
        );
        let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
            .ok()
            .expect("indexes");
        let ranges: Vec<&str> = index
            .paragraphs
            .iter()
            .map(|paragraph| &xml[paragraph.range.clone()])
            .collect();
        assert_eq!(ranges, ["<w:p><w:r><w:t>one</w:t></w:r></w:p>", "<w:p/>"]);
    }

    /// Where two prefixes name one namespace, a paragraph written anew takes the one
    /// declared last, as the source's most recent declaration, so a paragraph that uses it
    /// keeps its names. Bindings listed innermost first made it take the other.
    #[test]
    fn of_two_prefixes_for_one_namespace_the_one_declared_last_is_written() {
        let xml = concat!(
            "<ww:document xmlns:ww=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" ",
            "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><ww:body>",
            "<w:p><w:r><w:t>x</w:t></w:r></w:p></ww:body></ww:document>"
        );
        let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
            .ok()
            .expect("indexes");
        let paragraph = &index.paragraphs[0];
        let tree = ParagraphTree::parse(
            &xml[paragraph.range.clone()],
            &index.bindings(paragraph.scope),
            index.word,
        )
        .expect("parses");
        assert_eq!(
            tree.to_xml().expect("writes"),
            "<w:p><w:r><w:t>x</w:t></w:r></w:p>"
        );
    }

    /// Edits of rows cut and copy a row by the bytes of its `w:tr` element, written in the
    /// scope it sits in, and must not cut a content control or custom XML around it.
    #[test]
    fn rows_record_their_element_scope_and_wrapper() {
        let xml = concat!(
            "\u{feff}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr>",
            "<w:sdt><w:sdtContent xmlns:x=\"urn:x\"><w:tr x:a=\"1\"><w:tc><w:p/></w:tc></w:tr></w:sdtContent></w:sdt>",
            "<w:customXml w:element=\"row\"><w:tr/></w:customXml></w:tbl><w:p/></w:body></w:document>"
        );
        let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
            .ok()
            .expect("indexes");
        let Some(BlockNode::Table(table)) = index.body.blocks.first() else {
            panic!("the body starts with a table");
        };
        let rows: Vec<(&str, bool)> = table
            .rows
            .iter()
            .map(|row| (&xml[row.range.clone()], row.wrapped))
            .collect();
        assert_eq!(
            rows,
            [
                ("<w:tr><w:tc><w:p/></w:tc></w:tr>", false),
                ("<w:tr x:a=\"1\"><w:tc><w:p/></w:tc></w:tr>", true),
                ("<w:tr/>", true),
            ]
        );
        let binds_x = |row: usize| {
            index
                .bindings(table.rows[row].scope)
                .iter()
                .any(|(prefix, uri)| prefix == "x" && uri == "urn:x")
        };
        assert!(!binds_x(0));
        assert!(binds_x(1));
    }

    #[test]
    fn namespaces_declared_below_the_root_reach_the_paragraphs_under_them() {
        let xml = concat!(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:tbl xmlns:x=\"urn:x\"><w:tr><w:tc><w:p x:a=\"1\"/></w:tc></w:tr></w:tbl>",
            "<w:p/></w:body></w:document>"
        );
        let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
            .ok()
            .expect("indexes");
        let scope = |id: usize| index.bindings(index.paragraphs[id].scope);
        assert!(
            scope(0)
                .iter()
                .any(|(prefix, uri)| prefix == "x" && uri == "urn:x")
        );
        assert!(!scope(1).iter().any(|(prefix, _)| prefix == "x"));
    }
}
