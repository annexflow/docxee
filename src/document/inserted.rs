//! Blocks and rows an edit inserted: written where they stand when saving, and measured.
//!
//! An inserted block or row has no bytes in the original main part. Its paragraphs are
//! kept as edited paragraphs are, as XML by paragraph id, and an inserted table or row
//! keeps its own markup around its rows or its cells' blocks. It sits in the outline at its
//! place, with an empty range at the offset of the original part where it is written:
//! saving copies the original bytes up to that offset, writes the blocks or rows inserted
//! there in outline order, and goes on.

use std::io::{self, Write};

use super::Document;
use super::edit::{Journal, Overwritten};
use super::index::{BlockNode, Container, Paragraph, Row, Table};

/// Where an insertion puts what it inserts: next to the block or row it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Position {
    /// Right before the block or row.
    Before,
    /// Right after the block or row.
    After,
}

impl Document {
    /// Writes the blocks or rows inserted at `offset` of the original main part, in their
    /// order. Nothing is written when none stands there any more, as when they were deleted
    /// or a block around them was.
    pub(super) fn write_inserted(&self, offset: usize, out: &mut dyn Write) -> io::Result<()> {
        match run_at(&self.index.body, &self.index.paragraphs, offset) {
            Run::Blocks(blocks) => {
                for block in blocks {
                    self.write_block(block, out)?;
                }
            }
            Run::Rows(rows) => {
                for row in rows {
                    self.write_row(row, out)?;
                }
            }
        }
        Ok(())
    }

    /// Writes an inserted block: a paragraph's XML, or a table's markup with its rows,
    /// which are inserted too.
    pub(super) fn write_block(&self, block: &BlockNode, out: &mut dyn Write) -> io::Result<()> {
        match block {
            BlockNode::Paragraph(id) => {
                let xml = self.edits.get(id).ok_or_else(|| missing("paragraph"))?;
                out.write_all(xml.as_bytes())
            }
            BlockNode::Table(table) => {
                let inserted = table.inserted.as_ref().ok_or_else(|| missing("table"))?;
                out.write_all(inserted.head.as_bytes())?;
                for row in &table.rows {
                    self.write_row(row, out)?;
                }
                out.write_all(inserted.tail.as_bytes())
            }
            BlockNode::ContentControl(_) => Err(missing("content control")),
        }
    }

    /// Writes an inserted row: its markup with its cells' blocks, which are inserted too.
    pub(super) fn write_row(&self, row: &Row, out: &mut dyn Write) -> io::Result<()> {
        let inserted = row.inserted.as_ref().ok_or_else(|| missing("row"))?;
        let mut pieces = inserted.pieces.iter();
        for cell in &row.cells {
            let piece = pieces.next().ok_or_else(|| missing("cell"))?;
            out.write_all(piece.as_bytes())?;
            for block in &cell.content.blocks {
                self.write_block(block, out)?;
            }
        }
        let last = pieces.next().ok_or_else(|| missing("row end"))?;
        out.write_all(last.as_bytes())
    }

    /// Length of an inserted block's XML as saving writes it.
    pub(super) fn inserted_length(&self, block: &BlockNode) -> usize {
        match block {
            BlockNode::Paragraph(id) => self.edits.get(id).map_or(0, String::len),
            BlockNode::Table(table) => {
                let markup = table
                    .inserted
                    .as_ref()
                    .map_or(0, |inserted| inserted.head.len() + inserted.tail.len());
                markup
                    + table
                        .rows
                        .iter()
                        .map(|row| self.row_length(row))
                        .sum::<usize>()
            }
            BlockNode::ContentControl(_) => 0,
        }
    }

    /// Length of an inserted row's XML as saving writes it.
    pub(super) fn row_length(&self, row: &Row) -> usize {
        let pieces: usize = row
            .inserted
            .iter()
            .flat_map(|inserted| &inserted.pieces)
            .map(|piece| piece.len())
            .sum();
        let cells: usize = row
            .cells
            .iter()
            .flat_map(|cell| &cell.content.blocks)
            .map(|block| self.inserted_length(block))
            .sum();
        pieces + cells
    }

    /// Bytes of the blocks and rows inserted inside an original block, which leave with it
    /// when it is deleted.
    pub(super) fn inserted_within(&self, block: &BlockNode) -> usize {
        match block {
            BlockNode::Paragraph(_) => 0,
            BlockNode::Table(table) => table
                .rows
                .iter()
                .map(|row| self.inserted_within_row(row))
                .sum(),
            BlockNode::ContentControl(control) => self.inserted_in(&control.content),
        }
    }

    /// Bytes of an inserted row, or of what was inserted inside an original one.
    pub(super) fn inserted_within_row(&self, row: &Row) -> usize {
        if row.inserted.is_some() {
            return self.row_length(row);
        }
        row.cells
            .iter()
            .map(|cell| self.inserted_in(&cell.content))
            .sum()
    }

    /// Bytes of the blocks inserted in `container`, or inside its original blocks.
    fn inserted_in(&self, container: &Container) -> usize {
        container
            .blocks
            .iter()
            .map(|block| {
                if block.is_inserted(&self.index.paragraphs) {
                    self.inserted_length(block)
                } else {
                    self.inserted_within(block)
                }
            })
            .sum()
    }
}

/// What a batch has inserted so far: the paragraphs, tables and rows inserted since its
/// first insertion, which an insertion after the same block or row keeps before its own.
#[derive(Debug, Clone, Copy)]
pub(super) struct Fresh {
    /// How many paragraphs the index had before the batch's first insertion.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) paragraphs: usize,
    /// The serial the first table or row the batch inserted took.
    pub(super) serials: u64,
}

impl Fresh {
    /// What the batch that `journal` records has inserted.
    pub(super) fn of(document: &Document, journal: &Journal) -> Self {
        journal.iter().find_map(Overwritten::fresh).unwrap_or(Self {
            paragraphs: document.index.paragraphs.len(),
            serials: document.serials,
        })
    }

    /// Whether the batch inserted `block`.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn holds(self, block: &BlockNode) -> bool {
        match block {
            BlockNode::Paragraph(id) => *id >= self.paragraphs,
            BlockNode::Table(table) => table
                .inserted
                .as_ref()
                .is_some_and(|inserted| inserted.serial >= self.serials),
            BlockNode::ContentControl(_) => false,
        }
    }

    /// Whether the batch inserted `row`.
    pub(super) fn holds_row(self, row: &Row) -> bool {
        row.inserted
            .as_ref()
            .is_some_and(|inserted| inserted.serial >= self.serials)
    }
}

/// What is inserted at one point: blocks of a container, or rows of a table.
enum Run<'a> {
    Blocks(&'a [BlockNode]),
    Rows(&'a [Row]),
}

const NOTHING: Run<'static> = Run::Blocks(&[]);

/// The blocks or rows inserted at `offset`, found from `container` down: the run of
/// inserted blocks of the container, or of inserted rows of the table, that holds that
/// point, or none.
///
/// The ranges of a container's blocks follow one another, and an inserted block's is
/// empty where it is written, so the blocks before the point are skipped by their ends,
/// and the search goes down only into the block whose range holds the point inside it.
/// A table's rows are searched the same way.
fn run_at<'a>(container: &'a Container, paragraphs: &[Paragraph], offset: usize) -> Run<'a> {
    let blocks = &container.blocks;
    let range = |block: &BlockNode| block.range(paragraphs).clone();
    let mut first = blocks.partition_point(|block| range(block).end < offset);
    // A block of its own bytes that ends at the point comes before what was inserted there.
    if blocks
        .get(first)
        .is_some_and(|block| !block.is_inserted(paragraphs) && range(block).end == offset)
    {
        first += 1;
    }
    let inserted = blocks[first..]
        .iter()
        .take_while(|block| block.is_inserted(paragraphs) && range(block).start == offset)
        .count();
    if inserted > 0 {
        return Run::Blocks(&blocks[first..first + inserted]);
    }
    let Some(block) = blocks.get(first) else {
        return NOTHING;
    };
    let range = range(block);
    if !(range.start < offset && offset < range.end) {
        return NOTHING;
    }
    match block {
        BlockNode::Paragraph(_) => NOTHING,
        BlockNode::ContentControl(control) => run_at(&control.content, paragraphs, offset),
        BlockNode::Table(table) => rows_at(table, paragraphs, offset),
    }
}

/// [`run_at`] in an original table, whose range holds `offset` inside it.
fn rows_at<'a>(table: &'a Table, paragraphs: &[Paragraph], offset: usize) -> Run<'a> {
    let rows = &table.rows;
    let mut first = rows.partition_point(|row| row.range.end < offset);
    if rows
        .get(first)
        .is_some_and(|row| row.inserted.is_none() && row.range.end == offset)
    {
        first += 1;
    }
    let inserted = rows[first..]
        .iter()
        .take_while(|row| row.inserted.is_some() && row.range.start == offset)
        .count();
    if inserted > 0 {
        return Run::Rows(&rows[first..first + inserted]);
    }
    match rows.get(first) {
        Some(row) if row.range.start < offset && offset < row.range.end => row
            .cells
            .iter()
            .find(|cell| holds(&cell.content, paragraphs, offset))
            .map_or(NOTHING, |cell| run_at(&cell.content, paragraphs, offset)),
        _ => NOTHING,
    }
}

/// Whether the blocks of `container` span `offset`, ends included.
fn holds(container: &Container, paragraphs: &[Paragraph], offset: usize) -> bool {
    match (container.blocks.first(), container.blocks.last()) {
        (Some(first), Some(last)) => {
            first.range(paragraphs).start <= offset && offset <= last.range(paragraphs).end
        }
        _ => false,
    }
}

fn missing(what: &str) -> io::Error {
    io::Error::other(format!("an inserted {what} has no XML"))
}
