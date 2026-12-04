//! Tracked changes as the index flags them for every paragraph: whether the paragraph holds
//! changes of its content or of properties, and what the changes record of its mark. The
//! streaming pass and the paragraph tree read them by the same rules (rule 4 of
//! `AGENTS.md`). See ADR 0015, D21.

/// The tracked changes a paragraph holds, in one byte: [`CONTENT`], [`PROPERTIES`] and the
/// bits of [`MarkChange`] shifted by [`MARK`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) struct ChangeFlags(u8);

/// Content inserted, deleted or moved: `w:ins`, `w:del`, `w:moveFrom` or `w:moveTo`
/// anywhere but the mark, such as around runs or as the numbering of the paragraph's
/// properties, the range markers of moves and of custom XML changes, and the changes of
/// cells of tables inside the paragraph, such as in a text box.
const CONTENT: u8 = 1;
/// Properties changed: `w:rPrChange`, `w:pPrChange`, `w:sectPrChange`, `w:numberingChange`
/// and the changes of table, row and cell properties, wherever they sit in the paragraph.
const PROPERTIES: u8 = 1 << 1;
/// Where the bits of [`MarkChange`] start.
const MARK: u32 = 2;

impl ChangeFlags {
    /// Notes an element of the document's WordprocessingML namespace, by its local name,
    /// met anywhere inside the paragraph, in a subtree its text skips too. `in_mark` tells
    /// whether its parent is the paragraph's mark: the first `w:rPr` of a `w:pPr` that is
    /// the paragraph's first child.
    pub(super) fn note(&mut self, local: &str, in_mark: bool) {
        let kind = kind(local);
        if kind == 0 {
            return;
        }
        let mark = |change: u8| change << MARK;
        self.0 |= match local {
            "ins" if in_mark => mark(MarkChange::INSERTED),
            "del" if in_mark => mark(MarkChange::DELETED),
            "moveTo" if in_mark => mark(MarkChange::MOVED_HERE),
            "moveFrom" if in_mark => mark(MarkChange::MOVED_AWAY),
            _ => kind,
        };
    }

    /// Whether the paragraph holds any tracked change.
    pub(super) fn any(self) -> bool {
        self.0 != 0
    }

    /// What the changes record of the paragraph's mark.
    pub(super) fn mark(self) -> MarkChange {
        MarkChange(self.0 >> MARK)
    }

    /// Whether accepting a change of the mark joins the paragraph to the block after it:
    /// the mark is deleted or moved away.
    pub(super) fn joins_when_accepted(self) -> bool {
        let mark = self.mark();
        mark.deleted() || mark.moved_away()
    }

    /// The byte the index keeps.
    pub(super) fn bits(self) -> u8 {
        self.0
    }

    /// The flags kept in a byte of the index.
    pub(super) fn from_bits(bits: u8) -> Self {
        Self(bits)
    }
}

/// Whether an element of the document's WordprocessingML namespace, by its local name, is
/// markup of a tracked change outside a paragraph's mark: a change of content or of
/// properties.
pub(super) fn is_change(local: &str) -> bool {
    kind(local) != 0
}

/// [`CONTENT`] or [`PROPERTIES`] for an element that records a change, by its local name,
/// outside a paragraph's mark; 0 for any other.
fn kind(local: &str) -> u8 {
    match local {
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
        | "customXmlMoveToRangeEnd"
        | "cellIns"
        | "cellDel"
        | "cellMerge" => CONTENT,
        "rPrChange" | "pPrChange" | "sectPrChange" | "numberingChange" | "tblPrChange"
        | "tblPrExChange" | "trPrChange" | "tcPrChange" | "tblGridChange" => PROPERTIES,
        _ => 0,
    }
}

/// What tracked changes record of a paragraph's mark: the end of the paragraph, which Word
/// shows as a pilcrow when formatting marks show, and which holds its properties. See
/// [`Block::mark_change`](crate::Block::mark_change).
///
/// A mark can carry more than one change: a paragraph one reviewer added and another one
/// deleted has its mark both inserted and deleted. A paragraph joins the block after it
/// when a change of its mark that deleted it or moved it away is accepted, or one that
/// inserted it or moved it here is rejected; until then it is a block of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct MarkChange(u8);

impl MarkChange {
    const INSERTED: u8 = 1;
    const DELETED: u8 = 1 << 1;
    const MOVED_HERE: u8 = 1 << 2;
    const MOVED_AWAY: u8 = 1 << 3;

    /// Whether the mark was inserted (`w:ins`), as when a paragraph is split or added.
    pub fn inserted(self) -> bool {
        self.0 & Self::INSERTED != 0
    }

    /// Whether the mark was deleted (`w:del`), as when two paragraphs are joined or a
    /// paragraph is deleted whole. The block's text is what the paragraph has left, often
    /// nothing.
    pub fn deleted(self) -> bool {
        self.0 & Self::DELETED != 0
    }

    /// Whether the mark is the destination of a move (`w:moveTo`).
    pub fn moved_here(self) -> bool {
        self.0 & Self::MOVED_HERE != 0
    }

    /// Whether the mark is the source of a move (`w:moveFrom`).
    pub fn moved_away(self) -> bool {
        self.0 & Self::MOVED_AWAY != 0
    }

    /// Whether the mark carries no change.
    pub(super) fn is_none(self) -> bool {
        self.0 == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mark's four changes fit with the two kinds in the byte the index keeps.
    #[test]
    fn every_change_has_a_bit_of_its_own() {
        let mut changes = ChangeFlags::default();
        for (local, in_mark) in [
            ("ins", true),
            ("del", true),
            ("moveTo", true),
            ("moveFrom", true),
            ("ins", false),
            ("rPrChange", true),
        ] {
            changes.note(local, in_mark);
        }
        assert_eq!(changes.bits(), 0b11_1111);
        assert_eq!(ChangeFlags::from_bits(changes.bits()), changes);
        let mark = changes.mark();
        assert!(mark.inserted() && mark.deleted() && mark.moved_here() && mark.moved_away());

        let mut changes = ChangeFlags::default();
        changes.note("t", false);
        changes.note("pStyle", true);
        assert!(!changes.any());
        assert!(changes.mark().is_none());
        assert!(is_change("tcPrChange") && is_change("moveToRangeEnd") && !is_change("p"));
    }
}
