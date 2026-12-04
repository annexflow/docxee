//! The cells a fill writes into or inside: whether one continues a merge or is a tracked
//! change, and what a cell to fill holds besides its paragraphs. The outline knows a cell's
//! place in the grid and its paragraphs, tables and content controls; the rest of the
//! cell's own markup, and its row's properties, are read while indexing, into the two
//! bytes of [`CellMarkup`] that every cell keeps.

use std::borrow::Cow;

use crate::document::address::{Address, Step};
use crate::document::index::{CellNode, Container, Name};
use crate::xml::Space;
use crate::{Boundary, EditError, GridPlace};

/// Refuses a fill of the block at `address`, which is or lies in `cells`, outermost first,
/// when one of them continues a merge, vertically or horizontally, or is a tracked change
/// of the table's structure, and a fill of a cell whose own markup holds anything besides
/// its properties, its blocks and marks that carry no text. The cell's blocks are the
/// outline's to check.
pub(super) fn check(address: &Address, cells: &[&CellNode]) -> Result<(), EditError> {
    if cells
        .iter()
        .any(|cell| cell.grid.continues_above() || cell.markup.has(CONTINUES))
    {
        return Err(EditError::MergedCell {
            address: address.clone(),
        });
    }
    let tracked = cells
        .iter()
        .any(|cell| cell.markup.has(TRACKED))
        .then_some(Boundary::TrackedChange);
    let filled = matches!(address.steps().last(), Some(Step::Cell { .. }));
    let own = cells
        .last()
        .and_then(|cell| cell.markup.boundary)
        .filter(|_| filled);
    if let Some(boundary) = tracked.or(own) {
        return Err(EditError::CutsBoundary {
            address: address.clone(),
            boundary,
        });
    }
    Ok(())
}

/// What a fill needs to know of a table cell's own markup, its blocks aside, and of its
/// row's properties, read while indexing. It fits in the padding of the cell's index entry
/// on a 64-bit target, next to what row edits keep there, so recording it for every cell
/// costs no memory there.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(in crate::document) struct CellMarkup {
    /// [`CONTINUES`], [`TRACKED`], [`STARTED`] and [`CHANGED`], each a bit, so that the
    /// cell's entry keeps them in one byte.
    flags: u8,
    /// The first child of the cell that a fill would leave next to its text while the
    /// block's text does not show it.
    boundary: Option<Boundary>,
}

/// Whether the cell's properties hold a `w:hMerge` whose value is not `restart`: the cell
/// continues the one before it, as the standard reads a `w:hMerge` without a value.
const CONTINUES: u8 = 1;
/// Whether the cell is a tracked change whose acceptance or rejection would remove text
/// written into it, or decide whether Word shows it: its properties record its insertion
/// (`w:cellIns`), its deletion (`w:cellDel`) or a change of its vertical merge
/// (`w:cellMerge`), or its row's record the row's insertion or deletion (`w:ins`,
/// `w:del`).
const TRACKED: u8 = 1 << 1;
/// Whether the cell has had a child element yet: its properties count only as the first.
const STARTED: u8 = 1 << 2;
/// Whether the cell's own markup holds tracked changes, its blocks aside: of its
/// properties, its insertion, deletion or change of merge included, or range markers
/// between its blocks. Unlike [`TRACKED`], it refuses no fill.
const CHANGED: u8 = 1 << 3;

impl CellMarkup {
    /// What a cell of a row starts with: a tracked change when the row's properties record
    /// its insertion or deletion.
    pub(in crate::document) fn in_row(row_tracked: bool) -> Self {
        Self {
            flags: if row_tracked { TRACKED } else { 0 },
            boundary: None,
        }
    }

    /// Whether `flag` is set.
    fn has(self, flag: u8) -> bool {
        self.flags & flag != 0
    }

    /// Whether the cell, or its row, is a tracked change: see [`TRACKED`].
    pub(in crate::document) fn tracked(self) -> bool {
        self.has(TRACKED)
    }

    /// Whether the cell's own markup holds tracked changes: see [`CHANGED`].
    pub(in crate::document) fn changed(self) -> bool {
        self.has(CHANGED)
    }

    /// Records a tracked change in the cell's own markup.
    pub(in crate::document) fn change(&mut self) {
        self.flags |= CHANGED;
    }

    /// Whether a child of a row's properties (`w:trPr`), by its local name in the
    /// document's WordprocessingML namespace, records the row's insertion or deletion.
    pub(in crate::document) fn tracks_row(local: &str) -> bool {
        matches!(local, "ins" | "del")
    }

    /// Takes a child element of the cell, given whether it is in the document's
    /// WordprocessingML namespace, its namespace as the scanner tells them apart, and its
    /// local name, as the index classifies it and as written.
    pub(in crate::document) fn child(
        &mut self,
        in_word: bool,
        space: Space,
        name: Name,
        local: &str,
    ) {
        let first = !self.has(STARTED);
        self.flags |= STARTED;
        if self.boundary.is_some() || (first && in_word && name == Name::TcPr) {
            return;
        }
        self.boundary = boundary(in_word, space, name, local);
    }

    /// Takes a child of the cell's properties (`w:tcPr`), by its local name in the
    /// document's WordprocessingML namespace; `value` reads its `w:val`, which only a
    /// `w:hMerge` needs.
    pub(in crate::document) fn property<'a>(
        &mut self,
        local: &str,
        value: impl FnOnce() -> Option<Cow<'a, str>>,
    ) {
        match local {
            "hMerge" => {
                if value().as_deref() != Some("restart") {
                    self.flags |= CONTINUES;
                }
            }
            "cellIns" | "cellDel" | "cellMerge" => self.flags |= TRACKED,
            _ => {}
        }
    }
}

// What a fill records of a cell, and what row edits do, take the padding of the cell's
// index entry on a 64-bit target: the entry is as large as its blocks and its place in the
// grid make it alone.
#[cfg(target_pointer_width = "64")]
const _: () = assert!(
    size_of::<CellNode>()
        == (size_of::<Container>() + size_of::<GridPlace>())
            .next_multiple_of(align_of::<CellNode>())
);

/// The boundary that a child of a cell makes for a fill of the cell, given whether it is in
/// the document's WordprocessingML namespace, its namespace as the scanner tells them
/// apart, and its local name, as the index classifies it and as written. `None` for what a
/// fill leaves as it is: a paragraph, a table or a content control, which the outline holds
/// and the fill checks there, and a mark that carries no text.
fn boundary(in_word: bool, space: Space, name: Name, local: &str) -> Option<Boundary> {
    if space == Space::Compatibility && local == "AlternateContent" {
        return Some(Boundary::AlternateContent);
    }
    if !in_word {
        return Some(Boundary::InlineContent);
    }
    match name {
        Name::P | Name::Tbl | Name::Sdt => return None,
        Name::CustomXml => return Some(Boundary::Markup),
        _ => {}
    }
    match local {
        "bookmarkStart" | "bookmarkEnd" | "commentRangeStart" | "commentRangeEnd" | "permStart"
        | "permEnd" | "proofErr" => None,
        "ins"
        | "del"
        | "moveFrom"
        | "moveTo"
        | "moveFromRangeStart"
        | "moveFromRangeEnd"
        | "moveToRangeStart"
        | "moveToRangeEnd"
        | "customXmlInsRangeStart"
        | "customXmlInsRangeEnd"
        | "customXmlDelRangeStart"
        | "customXmlDelRangeEnd"
        | "customXmlMoveFromRangeStart"
        | "customXmlMoveFromRangeEnd"
        | "customXmlMoveToRangeStart"
        | "customXmlMoveToRangeEnd" => Some(Boundary::TrackedChange),
        _ => Some(Boundary::InlineContent),
    }
}
