//! Blocks an edit inserted: written where they stand when saving, and measured.
//!
//! An inserted block has no bytes in the original main part. Its paragraphs are kept as
//! edited paragraphs are, as XML by paragraph id, and an inserted table keeps its own
//! markup around its cells. The block sits in the outline at its place, with an empty
//! range at the offset of the original part where it is written: saving copies the
//! original bytes up to that offset, writes the blocks inserted there in outline order,
//! and goes on.

use std::io::{self, Write};

use super::Document;
use super::index::{BlockNode, Container, Paragraph};

impl Document {
    /// Writes the blocks inserted at `offset` of the original main part, in their order.
    /// Nothing is written when none stands there any more, as when they were deleted or a
    /// block around them was.
    pub(super) fn write_inserted(&self, offset: usize, out: &mut dyn Write) -> io::Result<()> {
        for block in run_at(&self.index.body, &self.index.paragraphs, offset) {
            self.write_block(block, out)?;
        }
        Ok(())
    }

    /// Writes an inserted block: a paragraph's XML, or a table's markup with its cells'
    /// blocks, which are inserted too.
    fn write_block(&self, block: &BlockNode, out: &mut dyn Write) -> io::Result<()> {
        match block {
            BlockNode::Paragraph(id) => {
                let xml = self.edits.get(id).ok_or_else(|| missing("paragraph"))?;
                out.write_all(xml.as_bytes())
            }
            BlockNode::Table(table) => {
                let inserted = table.inserted.as_ref().ok_or_else(|| missing("table"))?;
                let mut pieces = inserted.pieces.iter();
                let cells = table.rows.iter().flat_map(|row| &row.cells);
                for cell in cells {
                    let piece = pieces.next().ok_or_else(|| missing("cell"))?;
                    out.write_all(piece.as_bytes())?;
                    for block in &cell.blocks {
                        self.write_block(block, out)?;
                    }
                }
                let last = pieces.next().ok_or_else(|| missing("table end"))?;
                out.write_all(last.as_bytes())
            }
            BlockNode::ContentControl(_) => Err(missing("content control")),
        }
    }

    /// Length of an inserted block's XML as saving writes it.
    pub(super) fn inserted_length(&self, block: &BlockNode) -> usize {
        match block {
            BlockNode::Paragraph(id) => self.edits.get(id).map_or(0, String::len),
            BlockNode::Table(table) => {
                let pieces: usize = table
                    .inserted
                    .iter()
                    .flat_map(|inserted| &inserted.pieces)
                    .map(|piece| piece.len())
                    .sum();
                let cells: usize = table
                    .rows
                    .iter()
                    .flat_map(|row| &row.cells)
                    .flat_map(|cell| &cell.blocks)
                    .map(|block| self.inserted_length(block))
                    .sum();
                pieces + cells
            }
            BlockNode::ContentControl(_) => 0,
        }
    }

    /// Bytes of the blocks inserted inside an original block, which leave with it when it
    /// is deleted.
    pub(super) fn inserted_within(&self, block: &BlockNode) -> usize {
        let containers: Box<dyn Iterator<Item = &Container>> = match block {
            BlockNode::Paragraph(_) => return 0,
            BlockNode::Table(table) => Box::new(table.rows.iter().flat_map(|row| &row.cells)),
            BlockNode::ContentControl(control) => Box::new(std::iter::once(&control.content)),
        };
        containers
            .flat_map(|container| &container.blocks)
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

/// The blocks inserted at `offset`, found from `container` down: the run of inserted
/// blocks of the container that holds that point, or none.
///
/// The ranges of a container's blocks follow one another, and an inserted block's is
/// empty where it is written, so the blocks before the point are skipped by their ends,
/// and the search goes down only into the block whose range holds the point inside it.
fn run_at<'a>(
    container: &'a Container,
    paragraphs: &[Paragraph],
    offset: usize,
) -> &'a [BlockNode] {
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
        return &blocks[first..first + inserted];
    }
    let Some(block) = blocks.get(first) else {
        return &[];
    };
    let range = range(block);
    if !(range.start < offset && offset < range.end) {
        return &[];
    }
    match block {
        BlockNode::Paragraph(_) => &[],
        BlockNode::ContentControl(control) => run_at(&control.content, paragraphs, offset),
        BlockNode::Table(table) => table
            .rows
            .iter()
            .flat_map(|row| &row.cells)
            .find(|cell| holds(cell, paragraphs, offset))
            .map_or(&[], |cell| run_at(cell, paragraphs, offset)),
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
