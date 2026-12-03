//! Blocks of a batch's base revision, found again after the batch deleted or inserted
//! blocks.

use crate::document::Document;
use crate::document::address::{Address, Step};
use crate::document::blocks::Counts;
use crate::document::index::{BlockNode, Container, Paragraph};

/// A block of the base revision by what deleting and inserting other blocks leaves as it
/// is, and the row or cell an address names inside it, if it is a table.
#[derive(Debug, Clone, Copy)]
pub(super) struct Anchor {
    key: Key,
    inside: Option<Step>,
}

/// What names a block while its address changes.
#[derive(Debug, Clone, Copy)]
enum Key {
    /// A block of the original main part: the offset where its element starts.
    Offset(usize),
    /// An inserted paragraph, by its id, and an inserted table, by its serial. Blocks
    /// inserted at one place share its offset, which is where they are searched for.
    Paragraph {
        offset: usize,
        id: usize,
    },
    Table {
        offset: usize,
        serial: u64,
    },
}

impl Key {
    fn of(block: &BlockNode, paragraphs: &[Paragraph]) -> Self {
        let offset = block.range(paragraphs).start;
        if !block.is_inserted(paragraphs) {
            return Self::Offset(offset);
        }
        match block {
            BlockNode::Paragraph(id) => Self::Paragraph { offset, id: *id },
            BlockNode::Table(table) => Self::Table {
                offset,
                serial: table
                    .inserted
                    .as_ref()
                    .map_or(0, |inserted| inserted.serial),
            },
            BlockNode::ContentControl(_) => Self::Offset(offset),
        }
    }

    fn offset(self) -> usize {
        match self {
            Self::Offset(offset) | Self::Paragraph { offset, .. } | Self::Table { offset, .. } => {
                offset
            }
        }
    }

    /// Whether `block` is the block the key names.
    fn names(self, block: &BlockNode, paragraphs: &[Paragraph]) -> bool {
        match (self, block) {
            (Self::Offset(offset), _) => {
                !block.is_inserted(paragraphs) && block.range(paragraphs).start == offset
            }
            (Self::Paragraph { id, .. }, BlockNode::Paragraph(other)) => id == *other,
            (Self::Table { serial, .. }, BlockNode::Table(table)) => table
                .inserted
                .as_ref()
                .is_some_and(|inserted| inserted.serial == serial),
            _ => false,
        }
    }
}

impl Document {
    /// The anchor of the block at `address`, or `None` when there is no such block.
    pub(super) fn anchor(&self, address: &Address) -> Option<Anchor> {
        let steps = address.steps();
        let (inside, blocks) = match steps.split_last()? {
            (&inside @ (Step::Row(_) | Step::Cell { .. }), blocks) => (Some(inside), blocks),
            _ => (None, steps),
        };
        let (&step, parent) = blocks.split_last()?;
        let container = self.index.body.container(parent)?;
        let block = &container.blocks[container.position(step)?];
        Some(Anchor {
            key: Key::of(block, &self.index.paragraphs),
            inside,
        })
    }

    /// The address the anchored block has now, or `None` when it was deleted, or a block
    /// around it was.
    pub(super) fn address_of(&self, anchor: Anchor) -> Option<Address> {
        let mut steps = Vec::new();
        if !locate(
            &self.index.body,
            &self.index.paragraphs,
            anchor.key,
            &mut steps,
        ) {
            return None;
        }
        steps.extend(anchor.inside);
        Some(Address::from_steps(steps))
    }
}

/// Appends to `steps` the path from `container` to the block `key` names, and tells
/// whether there is one.
///
/// The blocks of a container follow one another in the original part, so the search goes
/// down only into a block whose range holds the key's offset strictly inside, or into an
/// inserted table written there, and stops at the first block that starts after it.
fn locate(
    container: &Container,
    paragraphs: &[Paragraph],
    key: Key,
    steps: &mut Vec<Step>,
) -> bool {
    let offset = key.offset();
    let mut counts = Counts::default();
    for block in &container.blocks {
        let step = counts.step(block);
        let range = block.range(paragraphs);
        if range.start > offset {
            break;
        }
        steps.push(step);
        if key.names(block, paragraphs) {
            return true;
        }
        let inside = range.start < offset && offset < range.end
            || !matches!(key, Key::Offset(_))
                && block.is_inserted(paragraphs)
                && range.start == offset;
        if inside && locate_within(block, paragraphs, key, steps) {
            return true;
        }
        steps.pop();
    }
    false
}

/// [`locate`] in the containers of `block`.
fn locate_within(
    block: &BlockNode,
    paragraphs: &[Paragraph],
    key: Key,
    steps: &mut Vec<Step>,
) -> bool {
    match block {
        BlockNode::Paragraph(_) => false,
        BlockNode::ContentControl(control) => locate(&control.content, paragraphs, key, steps),
        BlockNode::Table(table) => table.rows.iter().enumerate().any(|(row, cells)| {
            cells.cells.iter().enumerate().any(|(column, cell)| {
                steps.push(Step::Cell {
                    row: row + 1,
                    column: column + 1,
                });
                let found = locate(&cell.content, paragraphs, key, steps);
                if !found {
                    steps.pop();
                }
                found
            })
        }),
    }
}
