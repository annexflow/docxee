//! Blocks of a batch's base revision, found again after the batch deleted blocks.

use crate::document::Document;
use crate::document::address::{Address, Step};
use crate::document::blocks::Counts;
use crate::document::index::{BlockNode, Container, Paragraph};

/// A block of the base revision by what deleting other blocks leaves as it is: the offset
/// in the original main part where its element starts, and the cell an address names
/// inside it, if it is a table.
#[derive(Debug, Clone, Copy)]
pub(super) struct Anchor {
    offset: usize,
    cell: Option<Step>,
}

impl Document {
    /// The anchor of the block at `address`, or `None` when there is no such block.
    pub(super) fn anchor(&self, address: &Address) -> Option<Anchor> {
        let steps = address.steps();
        let (cell, blocks) = match steps.split_last()? {
            (&cell @ Step::Cell { .. }, blocks) => (Some(cell), blocks),
            _ => (None, steps),
        };
        let (&step, parent) = blocks.split_last()?;
        let container = self.index.body.container(parent)?;
        let block = &container.blocks[container.position(step)?];
        Some(Anchor {
            offset: block.range(&self.index.paragraphs).start,
            cell,
        })
    }

    /// The address the anchored block has now, or `None` when it was deleted, or a block
    /// around it was.
    pub(super) fn address_of(&self, anchor: Anchor) -> Option<Address> {
        let mut steps = Vec::new();
        if !locate(
            &self.index.body,
            &self.index.paragraphs,
            anchor.offset,
            &mut steps,
        ) {
            return None;
        }
        steps.extend(anchor.cell);
        Some(Address::from_steps(steps))
    }
}

/// Appends to `steps` the path from `container` to the block whose element starts at
/// `offset`, and tells whether there is one. Blocks of a container do not overlap, so only
/// the one whose range holds the offset is searched.
fn locate(
    container: &Container,
    paragraphs: &[Paragraph],
    offset: usize,
    steps: &mut Vec<Step>,
) -> bool {
    let mut counts = Counts::default();
    for block in &container.blocks {
        let step = counts.step(block);
        let range = block.range(paragraphs);
        if !range.contains(&offset) {
            continue;
        }
        steps.push(step);
        if range.start == offset {
            return true;
        }
        let found = match block {
            BlockNode::Paragraph(_) => false,
            BlockNode::ContentControl(control) => {
                locate(&control.content, paragraphs, offset, steps)
            }
            BlockNode::Table(table) => table.rows.iter().enumerate().any(|(row, cells)| {
                cells.cells.iter().enumerate().any(|(column, cell)| {
                    steps.push(Step::Cell {
                        row: row + 1,
                        column: column + 1,
                    });
                    let found = locate(cell, paragraphs, offset, steps);
                    if !found {
                        steps.pop();
                    }
                    found
                })
            }),
        };
        if !found {
            steps.pop();
        }
        return found;
    }
    false
}
