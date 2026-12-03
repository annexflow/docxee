//! The text extraction must write for a document, built from what opening reads: each
//! paragraph outside tables as its line, and each table's rows with every cell at the
//! grid column `Block::grid` gives, holding the text `Block::text` gives. The pass and the
//! index read rows with separate loops; this holds them to the same cells.

use std::collections::HashMap;

use docxee::{BlockKind, Document, GridPlace};

/// Empty cells a row writes at most, as extraction caps them.
const MAX_EMPTY_CELLS: usize = 63;

/// A block of the outline and the blocks inside it, in document order.
struct Node {
    kind: BlockKind,
    /// The text of a paragraph.
    text: String,
    place: Option<GridPlace>,
    children: Vec<usize>,
}

/// What the text holds outside tables, in order.
enum Piece {
    Line(String),
    /// The cells of each row, the empty ones that keep the others on the grid included.
    /// The first row may be wider in the text: the columns of `w:tblGrid` and the empty
    /// ones after its last cell are not in the outline.
    Table(Vec<Vec<String>>),
}

struct Outline {
    nodes: Vec<Node>,
    roots: Vec<usize>,
    /// Whether a cell that continues a vertical merge, or one inside it, holds text.
    covered_text: bool,
}

impl Outline {
    fn of(document: &Document) -> Self {
        let mut nodes = Vec::new();
        let mut roots = Vec::new();
        let mut ids: HashMap<String, usize> = HashMap::new();
        for block in document.blocks() {
            let address = block.address().to_string();
            let id = nodes.len();
            nodes.push(Node {
                kind: block.kind(),
                text: match block.kind() {
                    BlockKind::Paragraph => block.text().into_owned(),
                    _ => String::new(),
                },
                place: block.grid(),
                children: Vec::new(),
            });
            match address.rsplit_once('.') {
                Some((parent, _)) => nodes[ids[parent]].children.push(id),
                None => roots.push(id),
            }
            ids.insert(address, id);
        }
        Self {
            nodes,
            roots,
            covered_text: false,
        }
    }

    fn pieces(&mut self) -> Vec<Piece> {
        let mut pieces = Vec::new();
        for root in self.roots.clone() {
            self.top_level(root, &mut pieces);
        }
        pieces
    }

    fn top_level(&mut self, id: usize, pieces: &mut Vec<Piece>) {
        match self.nodes[id].kind {
            BlockKind::Paragraph => pieces.push(Piece::Line(self.nodes[id].text.clone())),
            BlockKind::Table => {
                let rows = self.rows(id, false);
                if !rows.is_empty() {
                    pieces.push(Piece::Table(rows));
                }
            }
            _ => {
                for child in self.nodes[id].children.clone() {
                    self.top_level(child, pieces);
                }
            }
        }
    }

    /// The cells of each row of table `table`. `covered` when the table lies in a cell
    /// that continues a merge, whose content is left out.
    fn rows(&mut self, table: usize, covered: bool) -> Vec<Vec<String>> {
        let mut rows = Vec::new();
        for row in self.nodes[table].children.clone() {
            let mut cells = Vec::new();
            let mut next = 1;
            let mut room = MAX_EMPTY_CELLS;
            for cell in self.nodes[row].children.clone() {
                let place = self.nodes[cell]
                    .place
                    .expect("a cell has a place in the grid");
                let owed = place.column().saturating_sub(next).min(room);
                room -= owed;
                cells.extend(std::iter::repeat_n(String::new(), owed));
                let covered = covered || place.continues_above();
                let items = self.items(cell, covered);
                cells.push(if covered {
                    String::new()
                } else {
                    items.join("<br>")
                });
                next = place.column().saturating_add(1);
            }
            rows.push(cells);
        }
        rows
    }

    /// The paragraphs and nested rows of a cell or content control, each written as it
    /// is in a cell.
    fn items(&mut self, container: usize, covered: bool) -> Vec<String> {
        let mut items = Vec::new();
        for child in self.nodes[container].children.clone() {
            match self.nodes[child].kind {
                BlockKind::Paragraph => {
                    let text = &self.nodes[child].text;
                    self.covered_text |= covered && !text.is_empty();
                    items.push(escape(text));
                }
                BlockKind::Table => {
                    let rows = self.rows(child, covered);
                    items.extend(rows.into_iter().map(|cells| cells.join(" \\| ")));
                }
                _ => items.extend(self.items(child, covered)),
            }
        }
        items
    }
}

/// The text of a paragraph in a cell, escaped as the test
/// `cell_text_is_escaped_and_paragraphs_are_joined` pins it: line breaks as `<br>`, `|`
/// as `\|`, and a backslash before either or at the end doubled.
fn escape(text: &str) -> String {
    fn doubling(text: &str, out: &mut String) {
        out.push_str(text);
        let trailing = text.len() - text.trim_end_matches('\\').len();
        out.push_str(&text[text.len() - trailing..]);
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find(['|', '\n', '\r']) {
        let (before, after) = rest.split_at(at);
        doubling(before, &mut out);
        let (escaped, next) = match after.as_bytes() {
            [b'|', ..] => ("\\|", &after[1..]),
            [b'\r', b'\n', ..] => ("<br>", &after[2..]),
            _ => ("<br>", &after[1..]),
        };
        out.push_str(escaped);
        rest = next;
    }
    doubling(rest, &mut out);
    out
}

/// A row of an outermost table as a line.
fn line(cells: &[String]) -> String {
    let mut line = String::from("|");
    for cell in cells {
        if cell.is_empty() {
            line.push_str(" |");
        } else {
            line.push_str(&format!(" {cell} |"));
        }
    }
    line
}

/// The rows of each outermost table that extraction writes, in order.
#[cfg_attr(not(feature = "markdown"), expect(dead_code))]
pub fn table_rows(document: &Document) -> Vec<usize> {
    let mut outline = Outline::of(document);
    let pieces = outline.pieces();
    pieces
        .into_iter()
        .filter_map(|piece| match piece {
            Piece::Table(rows) => Some(rows.len()),
            Piece::Line(_) => None,
        })
        .collect()
}

/// Checks the text extracted from `document` and whether it was flagged for hidden text
/// against what opening reads: every line outside tables, every cell of a table at the
/// grid column the index places it in with the text the index reads, a cell that
/// continues a merge empty, and hidden text flagged when the document has some or a
/// covered cell holds text.
pub fn check(name: &str, document: &Document, text: &str, hidden: bool) {
    let mut outline = Outline::of(document);
    let pieces = outline.pieces();
    let mut rest = text;
    let mut first = true;
    let mut after_table = false;
    let take = |rest: &mut &str, expected: &str| {
        *rest = rest
            .strip_prefix(expected)
            .unwrap_or_else(|| panic!("{name}: expected {expected:?} at {rest:?}\nin {text:?}"));
    };
    for piece in pieces {
        match piece {
            Piece::Line(expected) => {
                let separator = match (first, after_table) {
                    (true, _) => "",
                    (false, false) => "\n",
                    (false, true) => "\n\n",
                };
                take(&mut rest, separator);
                take(&mut rest, &expected);
                after_table = false;
            }
            Piece::Table(rows) => {
                take(&mut rest, if first { "" } else { "\n\n" });
                let head = line(&rows[0]);
                take(&mut rest, &head);
                // The first row goes on with empty cells up to the table's width.
                let end = rest.find('\n').unwrap_or(rest.len());
                let (padding, after) = rest.split_at(end);
                let extra = padding.len() / 2;
                assert_eq!(padding, " |".repeat(extra), "{name}: first row {head:?}");
                let width = rows[0].len() + extra;
                assert!(width > 0, "{name}: a row writes a cell");
                rest = after;
                take(&mut rest, &format!("\n|{}", "---|".repeat(width)));
                for cells in &rows[1..] {
                    let row = if cells.is_empty() {
                        String::from("| |")
                    } else {
                        line(cells)
                    };
                    take(&mut rest, &format!("\n{row}"));
                }
                after_table = true;
            }
        }
        first = false;
    }
    assert_eq!(rest, "", "{name}: text after the last block");
    assert_eq!(
        hidden,
        document.has_hidden_text() || outline.covered_text,
        "{name}: hidden text"
    );
}
