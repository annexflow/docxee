//! The extracted text as it is written: paragraphs outside tables as lines, and each table
//! as Markdown rows, written cell by cell as the pass reads them, so that nothing of a
//! row is held.
//!
//! Every byte written is paid for by the markup behind it, so the text stays within a
//! constant factor of the main part. A cell writes a few bytes for the `w:tc` that makes
//! it, a row for its `w:tr`, a character of text at most four (`<br>` for a line feed),
//! and the empty cells that keep a table on its grid are capped: at most
//! [`MAX_COLUMNS`] of them a row, written only before a cell they keep in its column or
//! in the first row, which the delimiter row repeats.

use std::io::{self, Write};

use crate::document::grid::{Property, RowReader};

/// The most empty cells a row writes to keep its cells on the grid, and the most columns
/// `w:tblGrid` adds to a table's first row: Word makes a table at most 63 columns wide.
/// Without the cap, a few bytes of markup would write a row of any length.
const MAX_COLUMNS: u32 = 63;

/// Grid columns, from the first, whose cells a row remembers for the row below, to tell
/// a continuation of a vertical merge from a cell of its own.
const TRACKED_COLUMNS: u32 = u128::BITS;

/// Lines of text written to `out`.
pub(super) struct Lines<'o> {
    out: &'o mut dyn Write,
    /// Whether a line has been written, so that the next one starts with a line feed.
    started: bool,
    /// Whether the last line ended a table, so that the next one comes after a blank line.
    after_table: bool,
    /// Tables being written, outermost first; the rows of the others are written into a
    /// cell of the one around them.
    tables: Vec<Level>,
}

/// A table being written, and where in it the pass is.
#[derive(Default)]
struct Level {
    /// Rows written; the delimiter row follows the first.
    rows: usize,
    /// Columns `w:tblGrid` declares, at most [`MAX_COLUMNS`].
    grid: u32,
    /// Cells of the current row written so far, the empty ones that keep it on the grid
    /// included.
    cells: usize,
    /// Where the cells of the current row start, read as the index reads them.
    row: RowReader,
    /// The grid column after the first one of the cell before, 1 before the row's first
    /// cell: the columns from it to where the next cell starts are owed an empty cell
    /// each, those of the row's `w:gridBefore` or past the first that the cell before
    /// spans.
    next: u32,
    /// The row's `w:gridAfter`.
    after: u32,
    /// Empty cells the current row may still write.
    room: u32,
    /// Grid columns, as bits from the first, where a cell of the row above starts.
    above: u128,
    /// The same for the current row.
    starts: u128,
    /// Whether the current cell continues a vertical merge: its content is left out.
    merged: bool,
    /// Whether the current cell has had a block: a paragraph, a table or a content
    /// control. Its properties count only before the first.
    has_block: bool,
    /// Paragraphs and rows of nested tables in the current cell.
    items: usize,
    /// Whether anything of the current cell has been written, after the space that opens
    /// the content of a cell of an outermost table.
    written: bool,
}

impl Level {
    /// Grid columns before the next cell, or after the last one, that no cell fills.
    fn owed(&self) -> u32 {
        self.row.column().saturating_sub(self.next)
    }

    /// Whether a cell of the row above starts at grid column `column`. Past the columns a
    /// row remembers, wider than Word makes a table, one is taken to start there, so that
    /// a continuation is never shown for lack of memory.
    fn above_starts_at(&self, column: u32) -> bool {
        match column.checked_sub(1) {
            Some(bit) if bit < TRACKED_COLUMNS => self.above & (1 << bit) != 0,
            _ => true,
        }
    }
}

impl<'o> Lines<'o> {
    pub(super) fn new(out: &'o mut dyn Write) -> Self {
        Self {
            out,
            started: false,
            after_table: false,
            tables: Vec::new(),
        }
    }

    /// Writes a paragraph: a line of its own outside tables, the next line of the current
    /// cell inside one.
    pub(super) fn paragraph(&mut self, text: &str) -> io::Result<()> {
        let Some(level) = self.tables.len().checked_sub(1) else {
            if self.started {
                self.out.write_all(b"\n")?;
            }
            if std::mem::take(&mut self.after_table) {
                self.out.write_all(b"\n")?;
            }
            self.started = true;
            return self.out.write_all(text.as_bytes());
        };
        self.tables[level].has_block = true;
        if self.merged(level + 1) {
            return Ok(());
        }
        self.item(level)?;
        if text.is_empty() {
            return Ok(());
        }
        self.content()?;
        write_escaped(self.out, text)
    }

    /// Whether what is read now is left out: it lies in a cell that continues a vertical
    /// merge, whose content Word does not show.
    pub(super) fn leaves_out(&self) -> bool {
        self.merged(self.tables.len())
    }

    pub(super) fn table_start(&mut self) {
        self.tables.push(Level::default());
    }

    pub(super) fn table_end(&mut self) {
        let Some(table) = self.tables.pop() else {
            return;
        };
        match self.tables.last_mut() {
            Some(level) => level.has_block = true,
            None => self.after_table = table.rows > 0,
        }
    }

    /// Ends a content control of the current cell, which counts as a block of the cell.
    pub(super) fn content_control_end(&mut self) {
        if let Some(level) = self.tables.last_mut() {
            level.has_block = true;
        }
    }

    /// Counts a `w:gridCol` of the current table's `w:tblGrid`.
    pub(super) fn grid_column(&mut self) {
        if let Some(level) = self.tables.last_mut() {
            level.grid = (level.grid + 1).min(MAX_COLUMNS);
        }
    }

    /// Starts a row: a line of its own in an outermost table, the next line of the
    /// current cell in a nested one.
    pub(super) fn row_start(&mut self) -> io::Result<()> {
        let Some(level) = self.tables.last_mut() else {
            return Ok(());
        };
        *level = Level {
            rows: level.rows,
            grid: level.grid,
            next: 1,
            room: MAX_COLUMNS,
            above: level.starts,
            ..Level::default()
        };
        level.row.start_row();
        let first = level.rows == 0;
        match self.tables.len() {
            1 => {
                let start: &[u8] = match (first, self.started) {
                    (false, _) => b"\n|",
                    (true, true) => b"\n\n|",
                    (true, false) => b"|",
                };
                self.started = true;
                self.out.write_all(start)
            }
            depth if self.merged(depth - 1) => Ok(()),
            depth => self.item(depth - 2),
        }
    }

    /// Ends a row. A row without cells is written as one empty cell, so that it is still
    /// a row. The first row of an outermost table is as wide as the table's `w:tblGrid`,
    /// or as the row itself with the columns it leaves empty at its end, and the
    /// delimiter row follows it.
    pub(super) fn row_end(&mut self) -> io::Result<()> {
        let depth = self.tables.len();
        let Some(level) = self.tables.last_mut() else {
            return Ok(());
        };
        level.rows += 1;
        if depth > 1 {
            return Ok(());
        }
        let mut width = level.cells.max(1);
        if level.rows == 1 {
            let trailing = level.owed().saturating_add(level.after).min(level.room);
            let grid = usize::try_from(level.grid).unwrap_or(usize::MAX);
            let row = usize::try_from(trailing)
                .map_or(usize::MAX, |trailing| level.cells.saturating_add(trailing));
            width = width.max(grid).max(row);
        }
        for _ in self.tables[0].cells..width {
            self.empty_cell()?;
        }
        if self.tables[0].rows == 1 {
            self.out.write_all(b"\n|")?;
            for _ in 0..width {
                self.out.write_all(b"---|")?;
            }
        }
        Ok(())
    }

    /// Whether the properties of the current row are read: its first `w:trPr`, before its
    /// first cell.
    pub(super) fn reads_row_properties(&mut self) -> bool {
        self.tables
            .last_mut()
            .is_some_and(|level| level.row.reads_row_properties())
    }

    /// Whether the properties of the current cell are read: its first `w:tcPr`, before its
    /// first block.
    pub(super) fn reads_cell_properties(&mut self) -> bool {
        self.tables
            .last_mut()
            .is_some_and(|level| level.row.reads_cell_properties(!level.has_block))
    }

    /// Takes a property of the current row or cell. A cell whose `w:vMerge` continues a
    /// merge continues it only below a cell of the row above that starts at the same grid
    /// column; without one, it is a cell of its own, as Word reads it.
    pub(super) fn set(&mut self, property: Property) {
        let Some(level) = self.tables.last_mut() else {
            return;
        };
        level.row.set(property);
        match property {
            Property::GridAfter(columns) => level.after = columns,
            Property::VerticalMerge(_) => {
                level.merged = level.row.continues() && level.above_starts_at(level.row.column());
            }
            Property::GridBefore(_) | Property::GridSpan(_) => {}
        }
    }

    /// Starts a cell, after an empty cell for each grid column before it that no cell
    /// fills.
    pub(super) fn cell_start(&mut self) -> io::Result<()> {
        let Some(level) = self.tables.last_mut() else {
            return Ok(());
        };
        let owed = level.owed().min(level.room);
        level.room -= owed;
        let start = level.row.column();
        level.next = start.saturating_add(1);
        if let Some(bit) = start.checked_sub(1)
            && bit < TRACKED_COLUMNS
        {
            level.starts |= 1 << bit;
        }
        level.row.start_cell();
        level.has_block = false;
        for _ in 0..owed {
            self.empty_cell()?;
        }
        self.open_cell()
    }

    /// Ends a cell; the columns past the first that it spans are owed to the next cell.
    pub(super) fn cell_end(&mut self) -> io::Result<()> {
        self.close_cell()?;
        if let Some(level) = self.tables.last_mut() {
            level.row.end_cell();
            level.merged = false;
        }
        Ok(())
    }

    fn empty_cell(&mut self) -> io::Result<()> {
        self.open_cell()?;
        self.close_cell()
    }

    /// Opens a cell of the innermost table: in a nested table, the separator after the
    /// cell before it.
    fn open_cell(&mut self) -> io::Result<()> {
        let depth = self.tables.len();
        let Some(level) = self.tables.last_mut() else {
            return Ok(());
        };
        level.items = 0;
        level.written = false;
        let separate = depth > 1 && level.cells > 0;
        if separate && !self.merged(depth - 1) {
            self.content()?;
            self.out.write_all(b" \\| ")?;
        }
        Ok(())
    }

    /// Closes a cell of the innermost table: in an outermost one, the separator after it.
    fn close_cell(&mut self) -> io::Result<()> {
        let depth = self.tables.len();
        let Some(level) = self.tables.last_mut() else {
            return Ok(());
        };
        level.cells += 1;
        if depth == 1 {
            self.out.write_all(b" |")?;
        }
        Ok(())
    }

    /// Starts the next paragraph or nested row of the current cell of the table at
    /// `level`, outermost 0: a `<br>` after the one before it.
    fn item(&mut self, level: usize) -> io::Result<()> {
        let items = &mut self.tables[level].items;
        *items += 1;
        if *items == 1 {
            return Ok(());
        }
        self.content()?;
        self.out.write_all(b"<br>")
    }

    /// Opens the content of the current cell of the outermost table with a space before
    /// the first thing written into it, so that an empty cell reads `| |`.
    fn content(&mut self) -> io::Result<()> {
        match self.tables.first_mut() {
            Some(level) if !level.written => {
                level.written = true;
                self.out.write_all(b" ")
            }
            _ => Ok(()),
        }
    }

    /// Whether the current cell of one of the `depth` outermost tables continues a
    /// vertical merge, which leaves out everything written inside it.
    fn merged(&self, depth: usize) -> bool {
        self.tables[..depth].iter().any(|level| level.merged)
    }
}

/// Writes the text of a paragraph in a cell: a line feed, a carriage return or the two
/// together, which would end the row, as `<br>`, and `|`, which would end the cell, as
/// `\|`. Backslashes right before either, or at the end of the text, where markup
/// follows, are doubled: a reader that takes `\\` for an escaped backslash would
/// otherwise read the `|` after them as the end of the cell.
fn write_escaped(out: &mut dyn Write, mut text: &str) -> io::Result<()> {
    while let Some(at) = text.find(['|', '\n', '\r']) {
        let (before, after) = text.split_at(at);
        write_doubling_backslashes(out, before)?;
        let (escaped, rest): (&[u8], &str) = match after.as_bytes() {
            [b'|', ..] => (b"\\|", &after[1..]),
            [b'\r', b'\n', ..] => (b"<br>", &after[2..]),
            _ => (b"<br>", &after[1..]),
        };
        out.write_all(escaped)?;
        text = rest;
    }
    write_doubling_backslashes(out, text)
}

/// Writes `text` with the backslashes it ends with written twice.
fn write_doubling_backslashes(out: &mut dyn Write, text: &str) -> io::Result<()> {
    out.write_all(text.as_bytes())?;
    let trailing = text.len() - text.trim_end_matches('\\').len();
    out.write_all(&text.as_bytes()[text.len() - trailing..])
}
