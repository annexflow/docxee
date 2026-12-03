//! Vertical merges and header rows kept as they are when a row is inserted or deleted:
//! which cells of a new row continue the cell above them, whether it repeats as a header,
//! and which edits would join, split or end a merge. See ADR 0012.

use crate::document::index::Row;

/// Positions of the cells at the top of merges: row and cell, in the table's rows.
pub(super) type Tops = Vec<(usize, usize)>;

/// The position in `row` of the cell that starts at grid `column`.
fn cell_at(row: &Row, column: usize) -> Option<usize> {
    first_at(&row.cells, column, |cell| cell.grid.column())
}

/// The position of the first of `items`, in grid order, that starts at grid `column`, as
/// `start` tells. Columns that saturate can start several cells at one; a continuation
/// joins the first of them, as the index reads it.
fn first_at<T>(items: &[T], column: usize, start: impl Fn(&T) -> usize) -> Option<usize> {
    let at = items.partition_point(|item| start(item) < column);
    items
        .get(at)
        .is_some_and(|item| start(item) == column)
        .then_some(at)
}

/// The cell at the top of the merge that a cell at grid `column` right below row `above`
/// would continue, found walking up the continuations.
fn top(rows: &[Row], above: usize, column: usize) -> Option<(usize, usize)> {
    let mut row = above;
    loop {
        let cell = cell_at(&rows[row], column)?;
        if !rows[row].cells[cell].grid.continues_above() {
            return Some((row, cell));
        }
        row = row.checked_sub(1)?;
    }
}

/// Which cells of a row inserted at position `index` of `rows` continue the cell above
/// them, given the grid columns its cells start at, and the cells at the top of their
/// merges. A new cell continues exactly where a merge runs through the place, from the row
/// above into the row below, so the merge grows by one row and no other cell changes.
///
/// `None` when the row would change a merge: no new cell starts where the row below
/// continues one, which would cut the merge, or a new cell starts where a cell below
/// continues a merge that has no cell above it, which would make that cell join it.
pub(super) fn inserted(rows: &[Row], index: usize, columns: &[usize]) -> Option<(Vec<bool>, Tops)> {
    let mut joined = vec![false; columns.len()];
    let mut tops = Vec::new();
    let Some(below) = rows.get(index) else {
        return Some((joined, tops));
    };
    for cell in below.cells.iter().filter(|cell| cell.continues) {
        let column = cell.grid.column();
        let new = first_at(columns, column, |&start| start);
        match (cell.grid.continues_above(), new) {
            // Columns that saturate can make several cells below continue at the one new
            // cell, which joins one merge, as the index reads it: its top grows once.
            (true, Some(at)) if !joined[at] => {
                joined[at] = true;
                tops.push(top(rows, index.checked_sub(1)?, column)?);
            }
            (true, Some(_)) => {}
            (true, None) | (false, Some(_)) => return None,
            (false, None) => {}
        }
    }
    Some((joined, tops))
}

/// The cells at the top of the merges that row `index` of `rows` continues, which cover
/// one row less once it is deleted.
///
/// `None` when deleting the row would change a merge other than by that row: the row
/// holds the cell a merge starts at and the row below continues it, or a cell below
/// continues a merge with no cell above it, and the row above has a cell where it would
/// join.
pub(super) fn deleted(rows: &[Row], index: usize) -> Option<Tops> {
    let row = &rows[index];
    if let Some(below) = rows.get(index + 1) {
        for cell in below.cells.iter().filter(|cell| cell.continues) {
            let column = cell.grid.column();
            let ends = if cell.grid.continues_above() {
                // It joins this row's cell, which must join the one above it too.
                cell_at(row, column).is_none_or(|at| !row.cells[at].grid.continues_above())
            } else {
                index
                    .checked_sub(1)
                    .is_some_and(|above| cell_at(&rows[above], column).is_some())
            };
            if ends {
                return None;
            }
        }
    }
    row.cells
        .iter()
        .filter(|cell| cell.grid.continues_above())
        .map(|cell| top(rows, index.checked_sub(1)?, cell.grid.column()))
        .collect()
}

/// Whether a row inserted at position `index` of `rows` keeps its template's
/// `w:tblHeader`: when the row below it is one of the table's first rows that all repeat
/// as headers, so the new row joins them. Anywhere else it would cut them short or mark a
/// row that Word does not repeat.
pub(super) fn keeps_header(rows: &[Row], index: usize) -> bool {
    index < rows.len() && rows[..=index].iter().all(|row| row.header)
}
