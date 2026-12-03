//! Blocks and rows of a batch's base revision, found again after the batch deleted or
//! inserted blocks or rows.

use crate::document::Document;
use crate::document::address::{Address, Step};
use crate::document::blocks::Counts;
use crate::document::index::{BlockNode, Container, Paragraph, Row};

/// A block or row of the base revision by what deleting and inserting other blocks and
/// rows leaves as it is, and the cell an address names in the row, if it names one.
#[derive(Debug, Clone, Copy)]
pub(super) struct Anchor {
    key: Key,
    /// The cell's position in its row, from 1: a row's cells are never added or removed.
    column: Option<usize>,
}

/// What names a block or row while its address changes.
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
    /// A row of the original main part, by the offset where its element starts.
    Row(usize),
    /// An inserted row, by its serial, searched for at the offset it shares with the rows
    /// inserted at its place, or with its inserted table.
    InsertedRow {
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

    fn of_row(row: &Row) -> Self {
        let offset = row.range.start;
        match &row.inserted {
            Some(inserted) => Self::InsertedRow {
                offset,
                serial: inserted.serial,
            },
            None => Self::Row(offset),
        }
    }

    fn offset(self) -> usize {
        match self {
            Self::Offset(offset)
            | Self::Paragraph { offset, .. }
            | Self::Table { offset, .. }
            | Self::Row(offset)
            | Self::InsertedRow { offset, .. } => offset,
        }
    }

    /// Whether the key names an original block or row, found by its own bytes.
    fn is_original(self) -> bool {
        matches!(self, Self::Offset(_) | Self::Row(_))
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

    /// Whether `row` is the row the key names.
    fn names_row(self, row: &Row) -> bool {
        match self {
            Self::Row(offset) => row.inserted.is_none() && row.range.start == offset,
            Self::InsertedRow { serial, .. } => row
                .inserted
                .as_ref()
                .is_some_and(|inserted| inserted.serial == serial),
            _ => false,
        }
    }
}

impl Document {
    /// The anchor of the block, row or cell at `address`, or `None` when there is no such
    /// block.
    pub(super) fn anchor(&self, address: &Address) -> Option<Anchor> {
        let steps = address.steps();
        let (&last, parent) = steps.split_last()?;
        let (row, column) = match last {
            Step::Row(row) => (row, None),
            Step::Cell { row, column } => (row, Some(column)),
            step => {
                let container = self.index.body.container(parent)?;
                let block = &container.blocks[container.position(step)?];
                return Some(Anchor {
                    key: Key::of(block, &self.index.paragraphs),
                    column: None,
                });
            }
        };
        let table = self.index.body.table(parent)?;
        let row = table.rows.get(row.checked_sub(1)?)?;
        Some(Anchor {
            key: Key::of_row(row),
            column,
        })
    }

    /// The address the anchored block, row or cell has now, or `None` when it was deleted,
    /// or a block or row around it was.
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
        if let Some(column) = anchor.column {
            let Some(Step::Row(row)) = steps.pop() else {
                return None;
            };
            steps.push(Step::Cell { row, column });
        }
        Some(Address::from_steps(steps))
    }
}

/// Appends to `steps` the path from `container` to the block or row `key` names, and
/// tells whether there is one.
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
            || !key.is_original() && block.is_inserted(paragraphs) && range.start == offset;
        if inside && locate_within(block, paragraphs, key, steps) {
            return true;
        }
        steps.pop();
    }
    false
}

/// [`locate`] in the rows and containers of `block`.
fn locate_within(
    block: &BlockNode,
    paragraphs: &[Paragraph],
    key: Key,
    steps: &mut Vec<Step>,
) -> bool {
    match block {
        BlockNode::Paragraph(_) => false,
        BlockNode::ContentControl(control) => locate(&control.content, paragraphs, key, steps),
        BlockNode::Table(table) => locate_row(&table.rows, paragraphs, key, steps),
    }
}

/// [`locate`] in the rows of a table and their cells.
///
/// Rows follow one another in the original part as blocks do, and the rows inserted at a
/// point have an empty range there, before the original row that starts at it. An
/// original block or row is found in the last row starting at or before its offset; a
/// block or row an edit inserted, in one of the rows whose range holds its offset.
fn locate_row(rows: &[Row], paragraphs: &[Paragraph], key: Key, steps: &mut Vec<Step>) -> bool {
    let offset = key.offset();
    let candidates = if key.is_original() {
        let end = rows.partition_point(|row| row.range.start <= offset);
        end.saturating_sub(1)..end
    } else {
        let start = rows.partition_point(|row| row.range.end < offset);
        let end = start + rows[start..].partition_point(|row| row.range.start <= offset);
        start..end
    };
    for index in candidates {
        let row = &rows[index];
        steps.push(Step::Row(index + 1));
        if key.names_row(row) {
            return true;
        }
        steps.pop();
        let range = &row.range;
        let inside = range.start < offset && offset < range.end
            || !key.is_original() && row.inserted.is_some() && range.start == offset;
        if !inside {
            continue;
        }
        for (column, cell) in row.cells.iter().enumerate() {
            steps.push(Step::Cell {
                row: index + 1,
                column: column + 1,
            });
            if locate(&cell.content, paragraphs, key, steps) {
                return true;
            }
            steps.pop();
        }
    }
    false
}
