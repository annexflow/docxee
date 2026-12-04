//! Block structure of the body: the outline, what an address points at, block text and
//! search.

use std::borrow::Cow;
use std::fmt;
use std::ops::Range;

use super::Document;
use super::address::{Address, Step};
use super::block_style::BlockStyle;
use super::changes::MarkChange;
use super::grid::GridPlace;
use super::index::{BlockNode, CellNode, Container, ContentControl, Paragraph, Row, Table};
use super::search;
use crate::EditError;

/// A block of the document, borrowed from it: its address, kind and text.
///
/// The text of a paragraph is borrowed; the text of a container is put together when
/// asked for, so walking the outline costs nothing for blocks whose text is not read.
#[derive(Clone)]
pub struct Block<'a> {
    document: &'a Document,
    address: Address,
    kind: BlockKind,
    target: Target<'a>,
}

impl<'a> Block<'a> {
    /// The address of the block in the current revision of the document.
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// What kind of block this is.
    pub fn kind(&self) -> BlockKind {
        self.kind
    }

    /// Whether the block holds text that Word does not show, which [`Block::text`] leaves
    /// out: runs hidden by `w:vanish` or `w:specVanish` on the run, its character,
    /// paragraph or table style or the document defaults, and the code of a field, of
    /// which Word shows the result.
    pub fn has_hidden_text(&self) -> bool {
        let paragraphs = &self.document.index.paragraphs;
        match self.target {
            Target::Paragraph(id) => paragraphs[id].hidden(),
            target => target
                .paragraphs()
                .iter()
                .any(|&id| paragraphs[id].hidden()),
        }
    }

    /// Whether the block holds tracked changes, which Word shows for review: text inserted,
    /// deleted or moved, formatting or paragraph properties changed, or a paragraph's mark
    /// inserted, deleted or moved. [`Block::text`] reads the text as Word's final view
    /// shows it, with every change accepted.
    ///
    /// A table, row, cell or content control also counts the changes of its own markup: of
    /// its properties, and range markers between its rows, cells or blocks. A row counts
    /// its insertion or deletion, and so do its cells; a cell counts its insertion,
    /// deletion or change of merge. The changes of a block go with it when it is deleted.
    pub fn has_tracked_changes(&self) -> bool {
        let paragraphs = &self.document.index.paragraphs;
        match self.target {
            Target::Paragraph(id) => paragraphs[id].changes().any(),
            Target::Table(table) => table_changes(table, paragraphs),
            Target::Row(row) => row_changes(row, paragraphs),
            Target::Cell(cell) => cell_changes(cell, paragraphs),
            Target::ContentControl(control) => control_changes(control, paragraphs),
        }
    }

    /// What tracked changes record of the paragraph's mark, if the block is a paragraph
    /// whose mark carries a change: a paragraph that another one was split from, or that
    /// was joined to the next one or deleted whole, is still a block of its own until the
    /// change is accepted or rejected. `None` for every other block.
    ///
    /// ```
    /// # fn run(document: &docxee::Document) {
    /// for block in document.blocks() {
    ///     if block.mark_change().is_some_and(|mark| mark.deleted()) {
    ///         println!("{} joins the next block when accepted", block.address());
    ///     }
    /// }
    /// # }
    /// ```
    pub fn mark_change(&self) -> Option<MarkChange> {
        match self.target {
            Target::Paragraph(id) => {
                let mark = self.document.index.paragraphs[id].changes().mark();
                (!mark.is_none()).then_some(mark)
            }
            _ => None,
        }
    }

    /// Text of the block: one line per paragraph it contains, in document order. The
    /// text of a row is the text of its cells, one after the other.
    pub fn text(&self) -> Cow<'a, str> {
        match self.target {
            Target::Paragraph(id) => Cow::Borrowed(&self.document.index.paragraphs[id].text),
            target => Cow::Owned(self.document.lines(&target.paragraphs())),
        }
    }

    /// The paragraph style of the block, if it is a paragraph: the style its `w:pStyle`
    /// names, or the document's default paragraph style when it names none or one the
    /// styles part lacks, as Word shows it. `None` for every other block, and for a
    /// paragraph of a document without a styles part, or whose styles part has neither
    /// the style named nor a default paragraph style.
    ///
    /// The style follows the edits that change it, such as
    /// [`Document::set_paragraph_style`]. A language model is best told the style's name:
    ///
    /// ```
    /// # fn run(document: &docxee::Document) {
    /// for block in document.blocks().take(50) {
    ///     let style = block.style().and_then(|style| style.name()).unwrap_or("");
    ///     println!("{} [{style}] {}", block.address(), block.text());
    /// }
    /// # }
    /// ```
    pub fn style(&self) -> Option<BlockStyle<'a>> {
        match self.target {
            Target::Paragraph(id) => self.document.applied_style(id),
            _ => None,
        }
    }

    /// Where the block sits in its table's grid, if it is a table cell: the grid column it
    /// starts at, the columns and rows it spans, and whether it continues the cell above
    /// it, which Word does not show as a cell of its own. `None` for every other block.
    pub fn grid(&self) -> Option<GridPlace> {
        match self.target {
            Target::Cell(cell) => Some(cell.grid),
            _ => None,
        }
    }
}

impl fmt::Debug for Block<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Block")
            .field("address", &self.address.to_string())
            .field("kind", &self.kind)
            .finish_non_exhaustive()
    }
}

/// The kinds of addressable blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlockKind {
    /// A paragraph (`w:p`).
    Paragraph,
    /// A table (`w:tbl`).
    Table,
    /// A table row (`w:tr`). It is not a container: the blocks of its cells follow it in
    /// the outline, addressed from their cells.
    Row,
    /// A table cell (`w:tc`).
    Cell,
    /// A block-level content control (`w:sdt`).
    ContentControl,
}

/// An occurrence of searched text in a paragraph.
#[derive(Debug, Clone)]
pub struct Match<'a> {
    paragraph: Block<'a>,
    range: Range<usize>,
}

impl<'a> Match<'a> {
    /// The paragraph that holds the occurrence.
    pub fn paragraph(&self) -> &Block<'a> {
        &self.paragraph
    }

    /// The address of that paragraph.
    pub fn address(&self) -> &Address {
        self.paragraph.address()
    }

    /// Byte range of the occurrence in the paragraph's text.
    pub fn range(&self) -> Range<usize> {
        self.range.clone()
    }
}

/// What an address resolves to.
#[derive(Clone, Copy)]
enum Target<'a> {
    Paragraph(usize),
    Table(&'a Table),
    Row(&'a Row),
    Cell(&'a CellNode),
    ContentControl(&'a ContentControl),
}

impl Target<'_> {
    /// Paragraphs that make up the block, in document order.
    fn paragraphs(self) -> Vec<usize> {
        let mut paragraphs = Vec::new();
        match self {
            Target::Paragraph(id) => paragraphs.push(id),
            Target::Table(table) => table_paragraphs(table, &mut paragraphs),
            Target::Row(row) => {
                for cell in &row.cells {
                    container_paragraphs(&cell.content, &mut paragraphs);
                }
            }
            Target::Cell(cell) => container_paragraphs(&cell.content, &mut paragraphs),
            Target::ContentControl(control) => {
                container_paragraphs(&control.content, &mut paragraphs);
            }
        }
        paragraphs
    }

    /// Whether the block is a table or holds one.
    fn holds_table(self) -> bool {
        match self {
            Target::Paragraph(_) => false,
            Target::Table(_) => true,
            Target::Row(row) => row.cells.iter().any(|cell| holds_table(&cell.content)),
            Target::Cell(cell) => holds_table(&cell.content),
            Target::ContentControl(control) => holds_table(&control.content),
        }
    }
}

impl Document {
    /// Every addressable block in document order: each table, row and container comes
    /// before the blocks inside it, so the text of a paragraph in a table also appears in
    /// the text of its cell, its row and its table. A table lists its rows, and each row is
    /// followed by its cells: `t1`, `t1.r1`, `t1.r1.c1`, `t1.r1.c1.p1`, `t1.r1.c2`, and so
    /// on.
    ///
    /// The iterator is lazy: `blocks().skip(n).take(m)` reads one page of a long document
    /// without assembling the text of the blocks it skips.
    pub fn blocks(&self) -> Blocks<'_> {
        Blocks {
            document: self,
            stack: vec![Frame {
                prefix: Address::body(),
                items: Items::Container {
                    blocks: self.index.body.blocks.iter(),
                    counts: Counts::default(),
                },
            }],
        }
    }

    /// Every occurrence of `needle` in the text of the paragraphs, in document order.
    /// Overlapping occurrences are all reported, as [`Document::replace_text`] counts
    /// them, and a carriage return counts as a line feed; an empty needle finds nothing.
    ///
    /// ```
    /// # fn run(document: &docxee::Document) {
    /// for found in document.find("thirty days").take(20) {
    ///     println!("{} at {:?}", found.address(), found.range());
    /// }
    /// # }
    /// ```
    pub fn find(&self, needle: &str) -> Matches<'_> {
        Matches {
            blocks: self.blocks(),
            needle: search::line_feeds(needle).into(),
            current: None,
        }
    }

    /// Whether any paragraph holds text that Word does not show; see
    /// [`Block::has_hidden_text`].
    pub fn has_hidden_text(&self) -> bool {
        let mut paragraphs = Vec::new();
        container_paragraphs(&self.index.body, &mut paragraphs);
        paragraphs
            .iter()
            .any(|&id| self.index.paragraphs[id].hidden())
    }

    /// Whether the main part holds tracked changes: those of any block, see
    /// [`Block::has_tracked_changes`], and those between blocks of the body, such as the
    /// range markers of a move or the body's section properties. Changes in headers,
    /// footers, notes and comments are not read.
    pub fn has_tracked_changes(&self) -> bool {
        self.index.changes || container_changes(&self.index.body, &self.index.paragraphs)
    }

    /// Text of the body: one line per paragraph, including paragraphs in tables and
    /// content controls, in document order.
    ///
    /// A line holds the text of the paragraph's `w:t` elements, with `w:tab` as a tab,
    /// `w:br` or `w:cr` as a line feed and `w:noBreakHyphen` as a non-breaking hyphen
    /// (U+2011). Hidden text (see [`Block::has_hidden_text`]), the code of a field (Word
    /// shows its result), and text in tracked deletions, text boxes, headers, footers,
    /// notes and comments are not part of it.
    pub fn text(&self) -> String {
        let mut paragraphs = Vec::new();
        container_paragraphs(&self.index.body, &mut paragraphs);
        self.lines(&paragraphs)
    }

    /// Text of the block at `address`, or `None` if there is no such block.
    pub fn block_text(&self, address: &Address) -> Option<String> {
        self.block_paragraphs(address)
            .map(|paragraphs| self.lines(&paragraphs))
    }

    /// Paragraphs that make up the block at `address`, in document order.
    pub(super) fn block_paragraphs(&self, address: &Address) -> Option<Vec<usize>> {
        self.resolve(address).map(Target::paragraphs)
    }

    /// Whether there is a block, row or cell at `address`.
    pub(super) fn has_block(&self, address: &Address) -> bool {
        self.resolve(address).is_some()
    }

    /// The cells that the block at `address` is or lies in, outermost first; those that
    /// resolve, when the address names no block.
    pub(super) fn cells_along(&self, address: &Address) -> Vec<&CellNode> {
        let steps = address.steps();
        (1..=steps.len())
            .filter(|&end| matches!(steps[end - 1], Step::Cell { .. }))
            .filter_map(
                |end| match self.resolve(&Address::from_steps(steps[..end].to_vec())) {
                    Some(Target::Cell(cell)) => Some(cell),
                    _ => None,
                },
            )
            .collect()
    }

    /// Whether the block at `address` is a table or holds one.
    pub(super) fn holds_table(&self, address: &Address) -> bool {
        self.resolve(address).is_some_and(Target::holds_table)
    }

    /// The refusal of an edit that takes or adds whole blocks next to the block at
    /// `address`, when it names a row or a cell, which hold blocks but are not blocks of a
    /// container: [`EditError::RowBlock`], [`EditError::CellBlock`], or
    /// [`EditError::NoSuchBlock`] when there is no such row or cell.
    pub(super) fn refuse_row_or_cell(&self, address: &Address) -> Result<(), EditError> {
        let refusal = match address.steps().last() {
            Some(Step::Row(_)) => EditError::RowBlock {
                address: address.clone(),
            },
            Some(Step::Cell { .. }) => EditError::CellBlock {
                address: address.clone(),
            },
            _ => return Ok(()),
        };
        Err(match self.resolve(address) {
            Some(_) => refusal,
            None => EditError::NoSuchBlock {
                address: address.clone(),
            },
        })
    }

    fn resolve(&self, address: &Address) -> Option<Target<'_>> {
        let mut current: Option<Target<'_>> = None;
        for step in address.steps() {
            current = Some(match *step {
                Step::Row(row) => {
                    let Some(Target::Table(table)) = current else {
                        return None;
                    };
                    Target::Row(table.rows.get(row.checked_sub(1)?)?)
                }
                Step::Cell { row, column } => {
                    let Some(Target::Table(table)) = current else {
                        return None;
                    };
                    let row = table.rows.get(row.checked_sub(1)?)?;
                    Target::Cell(row.cells.get(column.checked_sub(1)?)?)
                }
                step => {
                    let container = match current {
                        None => &self.index.body,
                        Some(Target::ContentControl(control)) => &control.content,
                        Some(Target::Cell(cell)) => &cell.content,
                        Some(Target::Paragraph(_) | Target::Table(_) | Target::Row(_)) => {
                            return None;
                        }
                    };
                    let mut counts = Counts::default();
                    container
                        .blocks
                        .iter()
                        .find(|block| counts.step(block) == step)
                        .map(target)?
                }
            });
        }
        current
    }

    fn lines(&self, paragraphs: &[usize]) -> String {
        let texts = paragraphs
            .iter()
            .map(|&id| &*self.index.paragraphs[id].text);
        let length = texts.clone().map(|text| text.len() + 1).sum::<usize>();
        let mut lines = String::with_capacity(length);
        for (index, text) in texts.enumerate() {
            if index > 0 {
                lines.push('\n');
            }
            lines.push_str(text);
        }
        lines
    }
}

/// Occurrences of searched text, paragraph by paragraph; see [`Document::find`].
#[derive(Clone)]
pub struct Matches<'a> {
    blocks: Blocks<'a>,
    needle: Box<str>,
    /// The paragraph being searched, its text as it is matched and where the search goes
    /// on.
    current: Option<(Block<'a>, Cow<'a, str>, usize)>,
}

impl fmt::Debug for Matches<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Matches")
            .field("needle", &self.needle)
            .field(
                "paragraph",
                &self
                    .current
                    .as_ref()
                    .map(|(block, ..)| block.address.to_string()),
            )
            .finish_non_exhaustive()
    }
}

impl<'a> Iterator for Matches<'a> {
    type Item = Match<'a>;

    fn next(&mut self) -> Option<Match<'a>> {
        if self.needle.is_empty() {
            return None;
        }
        loop {
            if let Some((paragraph, text, from)) = &mut self.current {
                if let Some((start, following)) = search::next(text, &self.needle, *from) {
                    *from = following;
                    return Some(Match {
                        paragraph: paragraph.clone(),
                        range: start..start + self.needle.len(),
                    });
                }
                self.current = None;
            }
            let block = self.blocks.next()?;
            if let Target::Paragraph(id) = block.target {
                let text: &'a str = &block.document.index.paragraphs[id].text;
                self.current = Some((block, search::line_feeds_in_text(text), 0));
            }
        }
    }
}

/// The outline of a document, block by block; see [`Document::blocks`].
#[derive(Clone)]
pub struct Blocks<'a> {
    document: &'a Document,
    /// Containers and tables being walked, innermost last.
    stack: Vec<Frame<'a>>,
}

impl fmt::Debug for Blocks<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blocks")
            .field(
                "inside",
                &self.stack.last().map(|frame| frame.prefix.to_string()),
            )
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
struct Frame<'a> {
    /// Address of the container or table being walked: for the cells of a row, the
    /// address of its table.
    prefix: Address,
    items: Items<'a>,
}

impl<'a> Frame<'a> {
    /// The frame that walks the blocks of the container at `address`.
    fn container(address: &Address, container: &'a Container) -> Self {
        Self {
            prefix: address.clone(),
            items: Items::Container {
                blocks: container.blocks.iter(),
                counts: Counts::default(),
            },
        }
    }
}

#[derive(Clone)]
enum Items<'a> {
    Container {
        blocks: std::slice::Iter<'a, BlockNode>,
        counts: Counts,
    },
    Rows(std::iter::Enumerate<std::slice::Iter<'a, Row>>),
    Cells {
        /// The row's number, from 1.
        row: usize,
        cells: std::iter::Enumerate<std::slice::Iter<'a, CellNode>>,
    },
}

impl<'a> Iterator for Blocks<'a> {
    type Item = Block<'a>;

    fn next(&mut self) -> Option<Block<'a>> {
        loop {
            let frame = self.stack.last_mut()?;
            let (address, kind, target, inside) = match &mut frame.items {
                Items::Container { blocks, counts } => {
                    let Some(block) = blocks.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let address = frame.prefix.child(counts.step(block));
                    let (kind, inside) = match block {
                        BlockNode::Paragraph(_) => (BlockKind::Paragraph, None),
                        BlockNode::Table(table) => (
                            BlockKind::Table,
                            Some(Frame {
                                prefix: address.clone(),
                                items: Items::Rows(table.rows.iter().enumerate()),
                            }),
                        ),
                        BlockNode::ContentControl(control) => (
                            BlockKind::ContentControl,
                            Some(Frame::container(&address, &control.content)),
                        ),
                    };
                    (address, kind, target(block), inside)
                }
                Items::Rows(rows) => {
                    let Some((index, row)) = rows.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let inside = Frame {
                        prefix: frame.prefix.clone(),
                        items: Items::Cells {
                            row: index + 1,
                            cells: row.cells.iter().enumerate(),
                        },
                    };
                    let address = frame.prefix.child(Step::Row(index + 1));
                    (address, BlockKind::Row, Target::Row(row), Some(inside))
                }
                Items::Cells { row, cells } => {
                    let Some((index, cell)) = cells.next() else {
                        self.stack.pop();
                        continue;
                    };
                    let address = frame.prefix.child(Step::Cell {
                        row: *row,
                        column: index + 1,
                    });
                    let inside = Frame::container(&address, &cell.content);
                    (address, BlockKind::Cell, Target::Cell(cell), Some(inside))
                }
            };
            self.stack.extend(inside);
            return Some(Block {
                document: self.document,
                address,
                kind,
                target,
            });
        }
    }
}

/// Per-kind numbering of the blocks of one container, from 1.
#[derive(Clone, Default)]
pub(super) struct Counts {
    paragraphs: usize,
    tables: usize,
    content_controls: usize,
}

impl Counts {
    /// The step of the next block of the container.
    pub(super) fn step(&mut self, block: &BlockNode) -> Step {
        match block {
            BlockNode::Paragraph(_) => {
                self.paragraphs += 1;
                Step::Paragraph(self.paragraphs)
            }
            BlockNode::Table(_) => {
                self.tables += 1;
                Step::Table(self.tables)
            }
            BlockNode::ContentControl(_) => {
                self.content_controls += 1;
                Step::ContentControl(self.content_controls)
            }
        }
    }
}

impl Container {
    /// The position in [`Container::blocks`] of the block that `step` names.
    pub(super) fn position(&self, step: Step) -> Option<usize> {
        let mut counts = Counts::default();
        self.blocks
            .iter()
            .position(|block| counts.step(block) == step)
    }

    /// The container that `steps`, relative to this one, name: this one when there are
    /// none, a table cell or the content of a content control.
    pub(super) fn container(&self, steps: &[Step]) -> Option<&Container> {
        let mut container = self;
        let mut steps = steps.iter();
        while let Some(&step) = steps.next() {
            container = match &container.blocks[container.position(step)?] {
                BlockNode::ContentControl(control) => &control.content,
                BlockNode::Table(table) => {
                    let Some(&Step::Cell { row, column }) = steps.next() else {
                        return None;
                    };
                    let row = table.rows.get(row.checked_sub(1)?)?;
                    &row.cells.get(column.checked_sub(1)?)?.content
                }
                BlockNode::Paragraph(_) => return None,
            };
        }
        Some(container)
    }

    /// The table that `steps`, relative to this container, name.
    pub(super) fn table(&self, steps: &[Step]) -> Option<&Table> {
        let (&step, parent) = steps.split_last()?;
        let container = self.container(parent)?;
        match &container.blocks[container.position(step)?] {
            BlockNode::Table(table) => Some(table),
            _ => None,
        }
    }

    /// The table that `steps` name, to change its rows; see [`Container::table`].
    pub(super) fn table_mut(&mut self, steps: &[Step]) -> Option<&mut Table> {
        let (&step, parent) = steps.split_last()?;
        let container = self.container_mut(parent)?;
        let position = container.position(step)?;
        match &mut container.blocks[position] {
            BlockNode::Table(table) => Some(table),
            _ => None,
        }
    }

    /// The container that `steps` name, to change its blocks; see
    /// [`Container::container`].
    pub(super) fn container_mut(&mut self, steps: &[Step]) -> Option<&mut Container> {
        let mut container = self;
        let mut steps = steps.iter();
        while let Some(&step) = steps.next() {
            let position = container.position(step)?;
            container = match &mut container.blocks[position] {
                BlockNode::ContentControl(control) => &mut control.content,
                BlockNode::Table(table) => {
                    let Some(&Step::Cell { row, column }) = steps.next() else {
                        return None;
                    };
                    let row = table.rows.get_mut(row.checked_sub(1)?)?;
                    &mut row.cells.get_mut(column.checked_sub(1)?)?.content
                }
                BlockNode::Paragraph(_) => return None,
            };
        }
        Some(container)
    }
}

impl Table {
    /// The blocks of the table's cells, cell by cell, row by row.
    pub(super) fn cells(&self) -> impl Iterator<Item = &Container> {
        self.rows
            .iter()
            .flat_map(|row| row.cells.iter().map(|cell| &cell.content))
    }
}

fn target(block: &BlockNode) -> Target<'_> {
    match block {
        BlockNode::Paragraph(id) => Target::Paragraph(*id),
        BlockNode::Table(table) => Target::Table(table),
        BlockNode::ContentControl(control) => Target::ContentControl(control),
    }
}

fn container_paragraphs(container: &Container, paragraphs: &mut Vec<usize>) {
    for block in &container.blocks {
        match block {
            BlockNode::Paragraph(id) => paragraphs.push(*id),
            BlockNode::Table(table) => table_paragraphs(table, paragraphs),
            BlockNode::ContentControl(control) => {
                container_paragraphs(&control.content, paragraphs);
            }
        }
    }
}

fn table_paragraphs(table: &Table, paragraphs: &mut Vec<usize>) {
    for cell in table.cells() {
        container_paragraphs(cell, paragraphs);
    }
}

/// Whether the container holds tracked changes, in its blocks.
fn container_changes(container: &Container, paragraphs: &[Paragraph]) -> bool {
    container.blocks.iter().any(|block| match block {
        BlockNode::Paragraph(id) => paragraphs[*id].changes().any(),
        BlockNode::Table(table) => table_changes(table, paragraphs),
        BlockNode::ContentControl(control) => control_changes(control, paragraphs),
    })
}

/// Whether the table holds tracked changes: in its own markup, or in a row.
fn table_changes(table: &Table, paragraphs: &[Paragraph]) -> bool {
    table.changes || table.rows.iter().any(|row| row_changes(row, paragraphs))
}

/// Whether the row holds tracked changes: in its own markup, or in a cell.
fn row_changes(row: &Row, paragraphs: &[Paragraph]) -> bool {
    row.changes || row.cells.iter().any(|cell| cell_changes(cell, paragraphs))
}

/// Whether the cell holds tracked changes: in its own markup, in its blocks, or in its
/// row's insertion or deletion.
fn cell_changes(cell: &CellNode, paragraphs: &[Paragraph]) -> bool {
    cell.markup.tracked() || cell.markup.changed() || container_changes(&cell.content, paragraphs)
}

/// Whether the content control holds tracked changes: in its own markup, or in its blocks.
fn control_changes(control: &ContentControl, paragraphs: &[Paragraph]) -> bool {
    control.changes || container_changes(&control.content, paragraphs)
}

/// Whether the container holds a table, directly or in a content control.
fn holds_table(container: &Container) -> bool {
    container.blocks.iter().any(|block| match block {
        BlockNode::Paragraph(_) => false,
        BlockNode::Table(_) => true,
        BlockNode::ContentControl(control) => holds_table(&control.content),
    })
}
