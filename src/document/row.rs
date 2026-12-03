//! Table rows inserted and deleted: a new row copied from the row next to it with empty
//! cells, and a row taken out whole, each leaving the table's vertical merges and header
//! rows as they were. See ADR 0012.

mod copy;
mod delete;
mod insert;
mod merge;
mod scope;
mod template;

use super::Document;
use super::address::{Address, Step};
use super::inserted::Position;
use crate::EditError;

pub(super) use self::delete::RowDeletion;
pub(super) use self::insert::{RowInsertion, TemplateCache};

impl Document {
    /// Inserts a row before or after the row at `address`, in the same table, and returns
    /// the address the new row has.
    ///
    /// The new row is a copy of the row at `address` with empty cells: one `w:tc` for each
    /// of its cells, with the row's and the cells' properties, and in each cell one empty
    /// paragraph with the properties of that cell's first paragraph, its paragraph mark's
    /// run properties included. The copy leaves out tracked changes, section breaks,
    /// legacy horizontal merges (`w:hMerge`), the conditional formats that the row's place
    /// in the table gave it (`w:cnfStyle`), alternate content (`mc:AlternateContent`) and
    /// the attributes of the row, cell and paragraph elements, which hold ids such as
    /// `w14:paraId`; everything else in the properties is copied as it is written, each
    /// prefix meaning what it means in the template, and a namespace the row binds for
    /// its cells declared once on the new row. Where a vertical merge runs through the
    /// place, from the row above into the row below, the new cell continues it and the
    /// merge grows by a row; no other cell of the new row is merged. The row repeats as a
    /// header (`w:tblHeader`) only when the row below it is one of the table's first rows
    /// that all do. Every other byte of the main part stays as it was.
    ///
    /// The new row is written right where the row at `address` ends, or where it starts:
    /// what lies between two rows, such as the start of a bookmark, stays after the rows
    /// inserted after the first and before those inserted before the second. A row
    /// inserted inside a bookmark, a permission range, a comment range or a move range
    /// joins it, at its columns for a range over columns of the table, and is not marked
    /// as moved.
    ///
    /// The rows after the new one are numbered anew: inserting before `t1.r2` makes the
    /// new row `t1.r2`, and the row that was `t1.r2` is `t1.r3`. The new row's cells and
    /// paragraphs are blocks like any other, which every edit reaches, deletion included.
    ///
    /// The insertion is refused, and the document left as it was, when:
    ///
    /// - there is no block at `address` ([`EditError::NoSuchBlock`]), or it is not a table
    ///   row ([`EditError::NotARow`]);
    /// - the row is held by a row-level content control or custom XML element
    ///   ([`EditError::WrappedRow`]), as a repeating section is;
    /// - the new row would change a vertical merge ([`EditError::VerticalMerge`]): a merge
    ///   runs through the place where the row has no cell to continue it, or a cell below
    ///   that continues a merge with no cell above it would join a new cell;
    /// - the place lies inside a complex field, whose code or result the row would join
    ///   ([`EditError::InsideBoundary`]);
    /// - the row's markup cannot be read and written back as the index reads it
    ///   ([`EditError::MalformedBlock`]), as for a row with no cell, a row whose row,
    ///   cell or paragraph elements, or custom XML or content controls around its cells
    ///   or their first paragraphs, carry markup compatibility's attributes
    ///   (`mc:Ignorable` and the like), which a copy would leave behind, or a row whose
    ///   copy would declare more bytes of namespaces than the row holds;
    /// - the new row would break the document's limits ([`EditError::UnusablePart`]): the
    ///   main part would grow past them, or the new row would declare more namespaces than
    ///   an element may carry attributes.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::Position;
    /// let row = document.insert_row(&"t1.r2".parse()?, Position::After)?;
    /// assert_eq!(row.to_string(), "t1.r3");
    /// // The new row's cells hold one empty paragraph each.
    /// assert!(document.block_text(&row).is_some_and(|text| text.trim().is_empty()));
    /// # Ok(()) }
    /// ```
    pub fn insert_row(
        &mut self,
        address: &Address,
        position: Position,
    ) -> Result<Address, EditError> {
        let mut inserted = Address::body();
        self.run_alone(|document, journal| {
            inserted = document.insert_row_recorded(address, position, journal)?;
            Ok(())
        })?;
        Ok(inserted)
    }

    /// The address of the table that holds the row at `address`, and the row's position
    /// among the table's rows, or `None` when `address` names no row.
    fn row_of(&self, address: &Address) -> Option<(Address, usize)> {
        let (table, step) = address.split_last()?;
        let Step::Row(row) = step else {
            return None;
        };
        let index = row.checked_sub(1)?;
        let rows = &self.index.body.table(table.steps())?.rows;
        (index < rows.len()).then_some((table, index))
    }
}
