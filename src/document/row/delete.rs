//! A row deleted whole: the refusals that keep the table's merges as they were, and the
//! row put back on undo.

use std::collections::BTreeMap;
use std::ops::Range;

use super::merge::{self, Tops};
use crate::EditError;
use crate::document::Document;
use crate::document::address::Address;
use crate::document::edit::{Journal, Overwritten};
use crate::document::index::Row;

impl Document {
    /// Deletes the row at `address` as [`Document::delete_block`] does, and records what
    /// the deletion took out in `journal`.
    pub(in crate::document) fn delete_row_recorded(
        &mut self,
        address: &Address,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let Some((table, index)) = self.row_of(address) else {
            return Err(EditError::NoSuchBlock {
                address: address.clone(),
            });
        };
        let rows = &self
            .index
            .body
            .table(table.steps())
            .expect("the row was found in this table")
            .rows;
        // A table without rows is a damaged file to Word: the table goes instead.
        if rows.len() == 1 {
            return Err(EditError::RequiredBlock {
                address: address.clone(),
            });
        }
        let row = &rows[index];
        if row.wrapped {
            return Err(EditError::WrappedRow {
                address: address.clone(),
            });
        }
        let tops = merge::deleted(rows, index).ok_or_else(|| EditError::VerticalMerge {
            address: address.clone(),
        })?;
        let range = row.range.clone();
        let (edits, removed, written) = if row.inserted.is_some() {
            let written = self.row_length(row);
            (BTreeMap::new(), BTreeMap::new(), written)
        } else {
            self.check_markup(address, &range, row.scope)?;
            let inserted = self.inserted_within_row(row);
            self.cut_out(&range, inserted)
        };
        let rows = &mut self
            .index
            .body
            .table_mut(table.steps())
            .expect("the row was found in this table")
            .rows;
        let row = rows.remove(index);
        for &(row, cell) in &tops {
            rows[row].cells[cell].grid.shrink();
        }
        if !range.is_empty() {
            self.removed.insert(range.start, range.end);
        }
        journal.push(Overwritten::RowDeleted(RowDeletion {
            table,
            index,
            row,
            range,
            edits,
            removed,
            main_size: self.main_size,
            tops,
        }));
        self.main_size -= written as u64;
        Ok(())
    }

    /// Puts a deleted row back, with the edits and deletions inside it, as it was before
    /// the deletion. Deletions are undone latest first, so the row's table is where the
    /// deletion left it.
    pub(in crate::document) fn restore_row(&mut self, deleted: RowDeletion) {
        let RowDeletion {
            table,
            index,
            row,
            range,
            mut edits,
            mut removed,
            main_size,
            tops,
        } = deleted;
        let rows = &mut self
            .index
            .body
            .table_mut(table.steps())
            .expect("undone latest first, a deletion finds its table as it left it")
            .rows;
        for (above, cell) in tops {
            rows[above].cells[cell].grid.extend_down();
        }
        rows.insert(index, row);
        if !range.is_empty() {
            self.removed.remove(&range.start);
        }
        self.edits.append(&mut edits);
        self.removed.append(&mut removed);
        self.main_size = main_size;
    }
}

/// A deleted row, kept so that a refused batch can put it back.
pub(in crate::document) struct RowDeletion {
    /// The table the row was in.
    table: Address,
    /// The row's position among the table's rows.
    index: usize,
    row: Row,
    /// Byte range of the row's element in the original main part, empty for an inserted
    /// row.
    range: Range<usize>,
    /// Edits of paragraphs inside the row, dropped with it.
    edits: BTreeMap<usize, String>,
    /// Blocks deleted inside the row before it, by the start and end of their ranges.
    removed: BTreeMap<usize, usize>,
    /// The size of the main part before the deletion.
    main_size: u64,
    /// The cells at the top of the merges the row continued.
    tops: Tops,
}

impl RowDeletion {
    /// The paragraphs whose edits the deletion dropped with the row.
    pub(in crate::document) fn edited(&self) -> impl Iterator<Item = usize> + '_ {
        self.edits.keys().copied()
    }
}
