//! Where each cell of a table sits in the table's grid: the column it starts at, the columns
//! it spans and how it is merged with the cells above and below it, read while indexing.
//!
//! Addresses count a row's `w:tc` elements; the grid is what Word lays them out on. A row
//! starts at the column after its `w:gridBefore`, each cell takes the columns of its
//! `w:gridSpan`, and a cell whose `w:vMerge` continues joins the cell above it in the same
//! grid column. The pass keeps the cells of the row above and of the row being read, so a
//! merge of any length costs one step per cell. See ADR 0008.
//!
//! Which properties count, what their values say and where each cell starts is
//! [`RowReader`], which text extraction reads rows with as well, so that both place every
//! cell alike.

use std::borrow::Cow;

/// Where a table cell sits in its table's grid: the grid column it starts at, how many
/// columns it spans, and how it is merged with the cells above and below it.
///
/// A cell's address counts the `w:tc` elements of its row, so `t1.r2.c2` is the second
/// cell of its row whatever the first one spans; [`GridPlace::column`] tells where Word
/// shows it. A cell that [continues the one above](GridPlace::continues_above) is not
/// shown as a cell of its own: its row's space belongs to the cell it continues, and text
/// written into it is text Word does not show.
///
/// The values are read from the cell's `w:tcPr` (`w:gridSpan`, `w:vMerge`) and its row's
/// `w:trPr` (`w:gridBefore`), the first of each before the cell's or row's content. A value
/// that is not a decimal number, or a span of zero, counts as absent; one too large for 32
/// bits counts as the largest, and so does a column past it.
///
/// ```
/// # fn run(document: &docxee::Document) {
/// for block in document.blocks() {
///     if let Some(place) = block.grid() {
///         if place.continues_above() {
///             continue;
///         }
///         println!(
///             "{} column {}, {} wide, {} high",
///             block.address(),
///             place.column(),
///             place.column_span(),
///             place.row_span()
///         );
///     }
/// }
/// # }
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GridPlace {
    /// The grid column where the cell starts, from 1.
    column: u32,
    span: u32,
    /// Rows the cell covers, its own included; zero for a continuation.
    rows: u32,
}

impl GridPlace {
    /// The grid column where the cell starts, from 1: one more than the row's
    /// `w:gridBefore` and the spans of the cells before it in the row.
    pub fn column(self) -> usize {
        widen(self.column)
    }

    /// How many grid columns the cell spans: its `w:gridSpan`, 1 when it has none.
    pub fn column_span(self) -> usize {
        widen(self.span)
    }

    /// How many rows the cell covers, its own and those below whose cells continue it
    /// (`w:vMerge`): more than one for a cell that starts a vertical merge, 1 for a cell
    /// that no cell below continues, and 0 for a [continuation](GridPlace::continues_above),
    /// whose row the cell it continues covers. In each grid column, the row spans of the
    /// cells that start there add up to the rows that have a cell there.
    pub fn row_span(self) -> usize {
        widen(self.rows)
    }

    /// Whether the cell continues the cell above it: its `w:vMerge` continues a merge, and
    /// a cell of the row right above starts at the same grid column. Word shows the cell
    /// above stretched over this one and does not show this one's content.
    ///
    /// As Word does, a continuation joins the cell above it whether or not that cell's
    /// `w:vMerge` starts a merge. One with no cell above it at its grid column, as in the
    /// first row, is a cell of its own, which the cells below may continue.
    pub fn continues_above(self) -> bool {
        self.rows == 0
    }

    /// One more row for the cell at the top of a merge.
    pub(super) fn extend_down(&mut self) {
        self.rows = self.rows.saturating_add(1);
    }

    /// One row less for the cell at the top of a merge, whose last row left it.
    pub(super) fn shrink(&mut self) {
        self.rows = self.rows.saturating_sub(1);
    }

    /// The place of a cell that continues the cell above it.
    pub(super) fn joined(self) -> Self {
        Self { rows: 0, ..self }
    }
}

/// A 32-bit count as a `usize`, which holds it on every target the crate builds for.
fn widen(count: u32) -> usize {
    usize::try_from(count).unwrap_or(usize::MAX)
}

/// A property of a row or cell that places cells on the grid, read from its element.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Property {
    /// `w:gridBefore` of a row: grid columns left empty before its first cell.
    GridBefore(u32),
    /// `w:gridSpan` of a cell.
    GridSpan(u32),
    /// `w:vMerge` of a cell, and whether it continues a merge; `false` for one that starts
    /// a merge or holds a value it cannot hold, which counts as absent.
    VerticalMerge(bool),
    /// `w:gridAfter` of a row: grid columns left empty after its last cell. It places no
    /// cell; text extraction makes a table's first row as wide with it.
    GridAfter(u32),
}

impl Property {
    /// The property `local` names, given the element's `w:val`, or `None` for another
    /// element or a value that counts as absent.
    pub(super) fn read(local: &str, value: Option<Cow<'_, str>>) -> Option<Self> {
        match local {
            "gridBefore" => value.as_deref().and_then(number).map(Self::GridBefore),
            "gridAfter" => value.as_deref().and_then(number).map(Self::GridAfter),
            "gridSpan" => value
                .as_deref()
                .and_then(number)
                .filter(|&span| span > 0)
                .map(Self::GridSpan),
            "vMerge" => match value.as_deref() {
                None | Some("continue") => Some(Self::VerticalMerge(true)),
                Some("restart") => Some(Self::VerticalMerge(false)),
                Some(_) => None,
            },
            _ => None,
        }
    }
}

/// A decimal number as `xsd:integer` writes it, without a minus sign: digits, a plus sign
/// before them and white space around them allowed. A number too large for 32 bits is the
/// largest. Nothing is allocated, however long the digits.
fn number(value: &str) -> Option<u32> {
    let value = value.trim_ascii();
    let digits = value.strip_prefix('+').unwrap_or(value);
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(digits.bytes().fold(0u32, |number, digit| {
        number
            .saturating_mul(10)
            .saturating_add(u32::from(digit - b'0'))
    }))
}

/// A cell of a row as the next row sees it: the grid column where it starts, and the cell
/// at the top of the merge it belongs to, by row and position in the row.
#[derive(Debug, Clone, Copy)]
struct Spot {
    column: u32,
    top: (usize, usize),
}

/// The cells of a row as they are read: which of the row's and cells' properties count,
/// and the grid column where each cell starts. The index and text extraction read rows
/// with it, each keeping the row above in its own way.
#[derive(Debug, Default)]
pub(super) struct RowReader {
    /// The grid column where the next cell starts, from 1; while a cell is read, where it
    /// starts.
    column: u32,
    /// Whether the row has had a cell, after which its properties no longer count.
    has_cell: bool,
    /// Whether the row's and the cell's properties were read; only the first count.
    row_properties: bool,
    cell_properties: bool,
    /// What the properties of the cell being read say.
    span: u32,
    continues: bool,
}

impl RowReader {
    /// A row starts.
    pub(super) fn start_row(&mut self) {
        *self = Self {
            column: 1,
            ..Self::default()
        };
    }

    /// Whether properties of the row (`w:trPr`) are read: the first ones, before the row's
    /// first cell.
    pub(super) fn reads_row_properties(&mut self) -> bool {
        let first = !self.has_cell && !self.row_properties;
        self.row_properties = true;
        first
    }

    /// A cell starts.
    pub(super) fn start_cell(&mut self) {
        self.has_cell = true;
        self.cell_properties = false;
        self.span = 1;
        self.continues = false;
    }

    /// Whether properties of the cell (`w:tcPr`) are read: the first ones, when the cell
    /// has no content yet, which the caller knows.
    pub(super) fn reads_cell_properties(&mut self, empty: bool) -> bool {
        let first = empty && !self.cell_properties;
        self.cell_properties = true;
        first
    }

    /// Takes a property of the row or of the cell being read.
    pub(super) fn set(&mut self, property: Property) {
        match property {
            Property::GridBefore(columns) => self.column = columns.saturating_add(1),
            Property::GridSpan(span) => self.span = span,
            Property::VerticalMerge(continues) => self.continues = continues,
            Property::GridAfter(_) => {}
        }
    }

    /// The grid column where the next cell starts or, while a cell is read, where it
    /// starts.
    pub(super) fn column(&self) -> u32 {
        self.column
    }

    /// Whether the cell being read continues a vertical merge, if a cell above it starts
    /// at its grid column.
    pub(super) fn continues(&self) -> bool {
        self.continues
    }

    /// The cell being read ends: the grid column it starts at and the columns it spans.
    /// The next cell starts after them.
    pub(super) fn end_cell(&mut self) -> (u32, u32) {
        let column = self.column;
        self.column = column.saturating_add(self.span);
        (column, self.span)
    }
}

/// The grid of a table being indexed, row by row.
#[derive(Debug, Default)]
pub(super) struct GridReader {
    /// The row being read, counted from 0 among the table's rows.
    row: usize,
    /// The cells of the row being read.
    cells: RowReader,
    /// The cells of the row above, in grid order.
    above: Vec<Spot>,
    /// Position in `above` of the first cell that does not start before the next cell.
    cursor: usize,
    /// The cells of the row read so far.
    current: Vec<Spot>,
}

impl GridReader {
    /// A row starts.
    pub(super) fn start_row(&mut self) {
        self.cells.start_row();
        self.cursor = 0;
    }

    /// Whether properties of the row (`w:trPr`) are read: the first ones, before the row's
    /// first cell.
    pub(super) fn reads_row_properties(&mut self) -> bool {
        self.cells.reads_row_properties()
    }

    /// A cell starts.
    pub(super) fn start_cell(&mut self) {
        self.cells.start_cell();
    }

    /// Whether properties of the cell (`w:tcPr`) are read: the first ones, when the cell
    /// has no content yet, which the caller knows.
    pub(super) fn reads_cell_properties(&mut self, empty: bool) -> bool {
        self.cells.reads_cell_properties(empty)
    }

    /// Takes a property of the row or of the cell being read.
    pub(super) fn set(&mut self, property: Property) {
        self.cells.set(property);
    }

    /// The cell being read ends: where it sits, whether its `w:vMerge` continues a merge,
    /// and for a continuation the cell at the top of its merge, which covers one row more.
    pub(super) fn end_cell(&mut self) -> (GridPlace, bool, Option<(usize, usize)>) {
        let continues = self.cells.continues();
        let (column, span) = self.cells.end_cell();
        while self
            .above
            .get(self.cursor)
            .is_some_and(|spot| spot.column < column)
        {
            self.cursor += 1;
        }
        let above = self
            .above
            .get(self.cursor)
            .filter(|spot| spot.column == column);
        let (rows, top) = match above {
            Some(spot) if continues => (0, spot.top),
            _ => (1, (self.row, self.current.len())),
        };
        self.current.push(Spot { column, top });
        let place = GridPlace { column, span, rows };
        (place, continues, (rows == 0).then_some(top))
    }

    /// The row being read ends; it is the row above for the next one.
    pub(super) fn end_row(&mut self) {
        std::mem::swap(&mut self.above, &mut self.current);
        self.current.clear();
        self.row += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_read_as_word_writes_them_and_bounded() {
        assert_eq!(number("2"), Some(2));
        assert_eq!(number(" +03 "), Some(3));
        assert_eq!(number("99999999999999999999"), Some(u32::MAX));
        for invalid in ["", "+", "-1", "1.5", "two", "0x2"] {
            assert_eq!(number(invalid), None, "{invalid:?}");
        }
        let span = |value: &str| Property::read("gridSpan", Some(value.into()));
        assert_eq!(span("0"), None, "a span of zero counts as absent");
        assert_eq!(span("4"), Some(Property::GridSpan(4)));
        let merge = |value: Option<&str>| Property::read("vMerge", value.map(Cow::Borrowed));
        assert_eq!(merge(None), Some(Property::VerticalMerge(true)));
        assert_eq!(merge(Some("restart")), Some(Property::VerticalMerge(false)));
        assert_eq!(merge(Some("Restart")), None);
    }
}
