//! Tables, written row by row: the grid and borders first, then each row with its cells.
//!
//! The columns are known from the table's start, where the parser gives their alignments.
//! A row is written as its cells arrive; one with fewer cells than the grid ends early
//! (`w:gridAfter`) instead of being padded, so a short row costs no more than its text.

use pulldown_cmark::Alignment;

use super::package::TEXT_WIDTH;
use super::writer::Layout;

/// One border of a table, thin and single, after its element's name.
const BORDER: &str = r#" w:val="single" w:sz="4" w:space="0" w:color="auto"/>"#;
/// The whole width of what holds a table, in fiftieths of a per cent.
const WHOLE: u32 = 5000;

/// A table being written.
#[derive(Debug)]
pub(super) struct Table {
    /// The paragraph alignment of each column, `None` where the text sets none.
    aligns: Vec<Option<&'static str>>,
    /// The width of every cell: its `w:w` and `w:type`.
    width: String,
    row: Row,
}

/// The row being written: where it starts in the output, its cells so far, and whether it
/// is the header.
#[derive(Debug, Default)]
struct Row {
    start: usize,
    cells: usize,
    header: bool,
}

impl Table {
    /// Writes the start of a table of the given columns, indented by `indent`, and returns
    /// it.
    ///
    /// A table of a new document spans the text width of its page. A table of a
    /// [relative](Layout::relative_tables) layout spans what holds it, and so does each
    /// column its share: the grid gives the widths of a new page only as a first guess,
    /// which the widths in per cent override.
    pub(super) fn start(
        out: &mut String,
        alignments: &[Alignment],
        indent: u32,
        layout: Layout,
    ) -> Self {
        let aligns: Vec<Option<&'static str>> = if alignments.is_empty() {
            vec![None]
        } else {
            alignments
                .iter()
                .map(|alignment| match alignment {
                    Alignment::None => None,
                    Alignment::Left => Some(layout.side("left")),
                    Alignment::Center => Some("center"),
                    Alignment::Right => Some(layout.side("right")),
                })
                .collect()
        };
        let columns = u32::try_from(aligns.len()).unwrap_or(u32::MAX);
        let grid = (TEXT_WIDTH / columns).to_string();
        let (table, width) = match (layout.relative_tables, layout.strict) {
            (false, _) => (
                r#"w:w="0" w:type="auto""#.to_owned(),
                format!(r#"w:w="{grid}" w:type="dxa""#),
            ),
            // Strict conformance gives a share as a percentage, transitional in fiftieths
            // of a per cent.
            (true, false) => (
                format!(r#"w:w="{WHOLE}" w:type="pct""#),
                format!(r#"w:w="{}" w:type="pct""#, WHOLE / columns),
            ),
            (true, true) => (
                r#"w:w="100%" w:type="pct""#.to_owned(),
                format!(r#"w:w="{}%" w:type="pct""#, percent(columns)),
            ),
        };
        out.push_str(r#"<w:tbl><w:tblPr><w:tblW "#);
        out.push_str(&table);
        out.push_str("/>");
        if indent > 0 {
            out.push_str(r#"<w:tblInd w:w=""#);
            out.push_str(&indent.to_string());
            out.push_str(r#"" w:type="dxa"/>"#);
        }
        out.push_str("<w:tblBorders>");
        for side in [
            "top",
            layout.side("left"),
            "bottom",
            layout.side("right"),
            "insideH",
            "insideV",
        ] {
            out.push_str("<w:");
            out.push_str(side);
            out.push_str(BORDER);
        }
        out.push_str("</w:tblBorders></w:tblPr><w:tblGrid>");
        for _ in 0..aligns.len() {
            out.push_str(r#"<w:gridCol w:w=""#);
            out.push_str(&grid);
            out.push_str(r#""/>"#);
        }
        out.push_str("</w:tblGrid>");
        Self {
            aligns,
            width,
            row: Row::default(),
        }
    }

    pub(super) fn start_row(&mut self, out: &mut String, header: bool) {
        self.row = Row {
            start: out.len(),
            cells: 0,
            header,
        };
        out.push_str("<w:tr>");
    }

    /// Writes the start of a cell, up to its paragraph, and returns the alignment of its
    /// column and whether it is in the header.
    pub(super) fn start_cell(&mut self, out: &mut String) -> (Option<&'static str>, bool) {
        let align = self.aligns.get(self.row.cells).copied().flatten();
        self.row.cells += 1;
        self.write_cell_start(out);
        (align, self.row.header)
    }

    pub(super) fn end_cell(&mut self, out: &mut String) {
        out.push_str("</w:tc>");
    }

    /// Ends the row. Its properties go before its cells: the header repeats on every page,
    /// and a row short of the grid says how many columns it leaves out.
    pub(super) fn end_row(&mut self, out: &mut String) {
        if self.row.cells == 0 {
            // Word takes a row without cells for a damaged file.
            self.row.cells = 1;
            self.write_cell_start(out);
            out.push_str("<w:p/></w:tc>");
        }
        let missing = self.aligns.len().saturating_sub(self.row.cells);
        if self.row.header || missing > 0 {
            let mut properties = String::from("<w:trPr>");
            if self.row.header {
                properties.push_str("<w:tblHeader/>");
            }
            if missing > 0 {
                properties.push_str(r#"<w:gridAfter w:val=""#);
                properties.push_str(&missing.to_string());
                properties.push_str(r#""/>"#);
            }
            properties.push_str("</w:trPr>");
            out.insert_str(self.row.start + "<w:tr>".len(), &properties);
        }
        out.push_str("</w:tr>");
    }

    pub(super) fn end(self, out: &mut String) {
        out.push_str("</w:tbl>");
    }

    fn write_cell_start(&self, out: &mut String) {
        out.push_str(r#"<w:tc><w:tcPr><w:tcW "#);
        out.push_str(&self.width);
        out.push_str("/></w:tcPr>");
    }
}

/// A column's share of a table of `columns` columns, in per cent with two decimals.
fn percent(columns: u32) -> String {
    let hundredths = 10_000 / columns;
    format!("{}.{:02}", hundredths / 100, hundredths % 100)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(cells: usize, header: bool) -> String {
        let mut out = String::new();
        let layout = Layout {
            strict: false,
            relative_tables: false,
        };
        let mut table = Table::start(&mut out, &[Alignment::None; 3], 0, layout);
        let start = out.len();
        table.start_row(&mut out, header);
        for _ in 0..cells {
            table.start_cell(&mut out);
            out.push_str("<w:p/>");
            table.end_cell(&mut out);
        }
        table.end_row(&mut out);
        out[start..].to_owned()
    }

    /// Padding a short row to the grid made a few kilobytes of Markdown, a wide header
    /// over many one-cell rows, a part of gigabytes. Word takes a row without cells for a
    /// damaged file.
    #[test]
    fn a_short_row_ends_early_instead_of_being_padded() {
        let short = row(1, false);
        assert!(
            short.starts_with(r#"<w:tr><w:trPr><w:gridAfter w:val="2"/></w:trPr><w:tc>"#),
            "{short}"
        );
        assert_eq!(short.matches("<w:tc>").count(), 1);
        let empty = row(0, true);
        assert!(
            empty.starts_with(concat!(
                r#"<w:tr><w:trPr><w:tblHeader/><w:gridAfter w:val="2"/></w:trPr>"#,
                r#"<w:tc><w:tcPr><w:tcW w:w="3008" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#
            )),
            "{empty}"
        );
        assert_eq!(row(3, false).matches("<w:trPr>").count(), 0, "a full row");
    }
}
