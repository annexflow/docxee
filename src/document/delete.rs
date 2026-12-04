//! Deleting a block: a paragraph, table or block-level content control taken out whole,
//! and the refusals that keep what is left a document Word reads as it did.

use std::collections::BTreeMap;
use std::hash::{BuildHasher, RandomState};
use std::io::{BufRead, BufReader, Read};
use std::ops::Range;

use quick_xml::events::Event;

use super::Document;
use super::address::{Address, Step};
use super::edit::{self, Journal, Overwritten};
use super::index::BlockNode;
use crate::xml::{ScanError, Scanner};
use crate::{Boundary, EditError, Limits};

impl Document {
    /// Deletes the block at `address`: a paragraph, a table, a table row or a block-level
    /// content control, with everything inside it.
    ///
    /// The block's bytes are left out of the saved main part and nothing else changes:
    /// what the block referred to, such as pictures, notes and their relationships, stays
    /// in the package, where readers ignore it. The blocks after it in its container, or
    /// the rows after it in its table, are numbered anew, as after any edit that removes a
    /// block. A row that continues a vertical merge leaves the merge one row shorter.
    ///
    /// The deletion is refused, and the document left as it was, when:
    ///
    /// - the address names a table cell ([`EditError::CellBlock`]);
    /// - the block ends its container, and the container cannot do without it
    ///   ([`EditError::RequiredBlock`]): the body, a table cell or a content control would
    ///   be left empty, or the body or a cell would end with a table, where Word keeps a
    ///   paragraph. A content control that ends the body or a cell ends it with its own
    ///   last block. The only row of a table is refused too: the table is deleted instead;
    /// - the row is held by a row-level content control or custom XML element
    ///   ([`EditError::WrappedRow`]), as a repeating section is;
    /// - the row holds the cell a vertical merge starts at while the row below continues
    ///   it, or the row below has a cell that would join a cell of the row above
    ///   ([`EditError::VerticalMerge`]);
    /// - the block holds a section break ([`EditError::SectionBreak`]);
    /// - the block holds one end of a bookmark, a permission range or a complex field
    ///   whose other end lies outside it, a comment's range or anchor, or a tracked move
    ///   ([`EditError::CutsBoundary`]). A block that lies wholly inside such a range may
    ///   be deleted;
    /// - the block comes right after a paragraph whose mark is a tracked deletion or the
    ///   source of a tracked move ([`EditError::CutsBoundary`]): accepting the change
    ///   joins that paragraph to the block after it, which would be another one.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// document.delete_block(&"p2".parse()?)?;
    /// // The paragraph that was third is second now.
    /// # Ok(()) }
    /// ```
    pub fn delete_block(&mut self, address: &Address) -> Result<(), EditError> {
        self.run_alone(|document, journal| document.delete_recorded(address, journal))
    }

    /// Deletes the block at `address` and records what the deletion took out in
    /// `journal`.
    pub(super) fn delete_recorded(
        &mut self,
        address: &Address,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let no_such_block = || EditError::NoSuchBlock {
            address: address.clone(),
        };
        if let Some(Step::Row(_)) = address.steps().last() {
            return self.delete_row_recorded(address, journal);
        }
        self.refuse_row_or_cell(address)?;
        let (parent, step) = address.split_last().ok_or_else(no_such_block)?;
        let container = self
            .index
            .body
            .container(parent.steps())
            .ok_or_else(no_such_block)?;
        let position = container.position(step).ok_or_else(no_such_block)?;
        let blocks = &container.blocks;
        // Only the deletion of the last block changes what its container ends with.
        if position + 1 == blocks.len() {
            let last = position.checked_sub(1).map(|before| &blocks[before]);
            if !may_end_with(last, self.ends_with_paragraph(&parent)) {
                return Err(EditError::RequiredBlock {
                    address: address.clone(),
                });
            }
        }
        self.check_mark_before(address, &parent, position)?;
        let block = &blocks[position];
        let range = block.range(&self.index.paragraphs).clone();
        let (edits, removed, written) = if block.is_inserted(&self.index.paragraphs) {
            // An inserted block holds what docxee wrote, and edits of it: its paragraphs
            // keep their XML, and saving no longer finds them.
            let written = self.inserted_length(block);
            (BTreeMap::new(), BTreeMap::new(), written)
        } else {
            self.check_markup(address, &range, block.scope(&self.index.paragraphs))?;
            let inserted = self.inserted_within(block);
            self.cut_out(&range, inserted)
        };

        let node = self
            .index
            .body
            .container_mut(parent.steps())
            .expect("the container was found above")
            .blocks
            .remove(position);
        if !range.is_empty() {
            self.removed.insert(range.start, range.end);
        }
        journal.push(Overwritten::Block(Deleted {
            parent,
            position,
            node,
            range,
            edits,
            removed,
            main_size: self.main_size,
        }));
        self.main_size -= written as u64;
        Ok(())
    }

    /// Takes the edits of paragraphs and the deletions inside `range` of the original main
    /// part out of the document, as they go with the block or row deleted there, so that no
    /// two ranges the save splices overlap. Returns them, and the bytes the save no longer
    /// writes, given the bytes of the blocks and rows inserted inside the range.
    pub(super) fn cut_out(
        &mut self,
        range: &Range<usize>,
        inserted: usize,
    ) -> (BTreeMap<usize, String>, BTreeMap<usize, usize>, usize) {
        let paragraphs = &self.index.paragraphs[..self.index.opened];
        let first = paragraphs.partition_point(|paragraph| paragraph.range.start < range.start);
        let end = paragraphs.partition_point(|paragraph| paragraph.range.start < range.end);
        let mut edits = self.edits.split_off(&first);
        self.edits.append(&mut edits.split_off(&end));
        let mut removed = self.removed.split_off(&range.start);
        self.removed.append(&mut removed.split_off(&range.end));
        let kept: usize = range.len()
            - removed
                .iter()
                .map(|(start, end)| end - start)
                .sum::<usize>();
        let edited: usize = edits.values().map(String::len).sum();
        let replaced: usize = edits.keys().map(|&id| paragraphs[id].range.len()).sum();
        (edits, removed, kept + edited - replaced + inserted)
    }

    /// Whether the container at `address` must end with a paragraph, as Word puts one after
    /// a table that would end the body or a cell. The content of a content control must
    /// when the control ends a container that must.
    pub(super) fn ends_with_paragraph(&self, address: &Address) -> bool {
        let Some((outer, step)) = address.split_last() else {
            return true;
        };
        if let Step::Cell { .. } = step {
            return true;
        }
        let ends_outer = self
            .index
            .body
            .container(outer.steps())
            .is_some_and(|container| {
                container.position(step) == container.blocks.len().checked_sub(1)
            });
        ends_outer && self.ends_with_paragraph(&outer)
    }

    /// Puts a deleted block back, with the edits and deletions inside it, as it was before
    /// the deletion. Deletions are undone latest first, so the block's container is where
    /// the deletion left it.
    pub(super) fn restore(&mut self, deleted: Deleted) {
        let Deleted {
            parent,
            position,
            node,
            range,
            mut edits,
            mut removed,
            main_size,
        } = deleted;
        self.index
            .body
            .container_mut(parent.steps())
            .expect("undone latest first, a deletion finds its container as it left it")
            .blocks
            .insert(position, node);
        if !range.is_empty() {
            self.removed.remove(&range.start);
        }
        self.edits.append(&mut edits);
        self.removed.append(&mut removed);
        self.main_size = main_size;
    }

    /// Refuses the deletion of the block or row at `address`, whose element takes up
    /// `range` of the original main part in namespace scope `scope`, when it holds a
    /// section break or one end of a structure that goes on outside it.
    ///
    /// The original bytes are read: edits never add or remove the markup looked for, and
    /// a block deleted inside this one passed the same check on its own.
    pub(super) fn check_markup(
        &self,
        address: &Address,
        range: &Range<usize>,
        scope: usize,
    ) -> Result<(), EditError> {
        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message,
        };
        let bindings = self.index.bindings(scope);
        let found = self
            .package
            .stream_part(&self.main, |input| {
                edit::skip(input, range.start as u64)?;
                let block = BufReader::new(input.take(range.len() as u64));
                Ok(scan(block, &bindings, self.index.word, &self.limits))
            })
            .map_err(|error| malformed(error.to_string()))?;
        match found {
            Ok(None) => Ok(()),
            Ok(Some(Refusal::Section)) => Err(EditError::SectionBreak {
                address: address.clone(),
            }),
            Ok(Some(Refusal::Cuts(boundary))) => Err(EditError::CutsBoundary {
                address: address.clone(),
                boundary,
            }),
            Err(ScanError::Xml(error)) => Err(malformed(error.to_string())),
            Err(ScanError::Io(error)) => Err(malformed(error.to_string())),
        }
    }

    /// Refuses deleting or inserting blocks at `index` of the container at `parent`, for
    /// the edit of the block at `address`, right after a paragraph whose mark is a tracked
    /// deletion or the source of a tracked move: accepting the change joins that paragraph
    /// to the block after it, which the edit would change (ADR 0015, D23).
    ///
    /// The paragraph's current XML is read, as an edit reads its paragraph, but only as far
    /// as the end of its properties and without a tree, so that a paragraph of any size
    /// costs no memory.
    pub(super) fn check_mark_before(
        &self,
        address: &Address,
        parent: &Address,
        index: usize,
    ) -> Result<(), EditError> {
        let Some(id) = self.paragraph_before(parent, index) else {
            return Ok(());
        };
        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message,
        };
        let paragraph = &self.index.paragraphs[id];
        let bindings = self.index.bindings(paragraph.scope);
        let (word, limits) = (self.index.word, &self.limits);
        let joins = match self.at_hand(id) {
            Some(xml) => mark_joins_next(xml.as_bytes(), &bindings, word, limits),
            None => {
                let range = &paragraph.range;
                self.package
                    .stream_part(&self.main, |input| {
                        edit::skip(input, range.start as u64)?;
                        let paragraph = BufReader::new(input.take(range.len() as u64));
                        Ok(mark_joins_next(paragraph, &bindings, word, limits))
                    })
                    .map_err(|error| malformed(error.to_string()))?
            }
        };
        match joins {
            Ok(false) => Ok(()),
            Ok(true) => Err(EditError::CutsBoundary {
                address: address.clone(),
                boundary: Boundary::TrackedChange,
            }),
            Err(ScanError::Xml(error)) => Err(malformed(error.to_string())),
            Err(ScanError::Io(error)) => Err(malformed(error.to_string())),
        }
    }

    /// The paragraph that comes right before `index` of the container at `parent` in
    /// reading order: the last paragraph of a content control right before it, and at the
    /// start of a content control the paragraph before the control. None after a table,
    /// or at the start of the body or a cell.
    fn paragraph_before(&self, parent: &Address, index: usize) -> Option<usize> {
        let container = self.index.body.container(parent.steps())?;
        match last_of(&container.blocks[..index]) {
            Some(BlockNode::Paragraph(id)) => Some(*id),
            Some(_) => None,
            None => {
                let (outer, step) = parent.split_last()?;
                if !matches!(step, Step::ContentControl(_)) {
                    return None;
                }
                let position = self.index.body.container(outer.steps())?.position(step)?;
                self.paragraph_before(&outer, position)
            }
        }
    }
}

/// The paragraph or table that ends `blocks` in reading order, inside content controls.
fn last_of(blocks: &[BlockNode]) -> Option<&BlockNode> {
    blocks.iter().rev().find_map(|block| match block {
        BlockNode::ContentControl(control) => last_of(&control.content.blocks),
        _ => Some(block),
    })
}

/// Whether the paragraph whose element `input` holds, with `bindings` in scope around it,
/// has a mark that is a tracked deletion or the source of a tracked move, read as
/// [`ParagraphTree::mark_joins_next`](super::paragraph::ParagraphTree::mark_joins_next)
/// reads it: a `w:del` or `w:moveFrom` in the first `w:rPr` of a `w:pPr` that is the
/// paragraph's first child. `word` is the URI of the document's WordprocessingML
/// namespace. Reading stops at the end of the mark, or of the first child.
fn mark_joins_next(
    input: impl BufRead,
    bindings: &[(String, String)],
    word: &str,
    limits: &Limits,
) -> Result<bool, ScanError> {
    let mut scanner = Scanner::within(input, limits, bindings);
    // Elements open around the next event: the paragraph, its properties and the mark
    // are the first three when the mark is open.
    let mut depth = 0usize;
    let mut in_mark = false;
    loop {
        let scanned = scanner.next()?;
        let (element, open) = match &scanned.event {
            Event::Start(element) => (element, true),
            Event::Empty(element) => (element, false),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                // The paragraph, its properties or the mark has ended.
                if depth < 2 || (in_mark && depth == 2) {
                    return Ok(false);
                }
                continue;
            }
            Event::Eof => return Ok(false),
            _ => continue,
        };
        let name = element.local_name();
        let local = (scanned.space.word_uri() == Some(word)).then_some(name.as_ref());
        match (depth, local) {
            (0, _) => {}
            (1, Some("pPr")) if open => {}
            (1, _) => return Ok(false),
            (2, Some("rPr")) if open => in_mark = true,
            (2, Some("rPr")) => return Ok(false),
            (3, Some("del" | "moveFrom")) if in_mark => return Ok(true),
            _ => {}
        }
        if open {
            depth += 1;
        }
    }
}

/// A deleted block, kept so that a refused batch can put it back.
pub(super) struct Deleted {
    /// The container the block was in.
    parent: Address,
    /// The block's position in the container's blocks.
    position: usize,
    node: BlockNode,
    /// Byte range of the block's element in the original main part, empty for an inserted
    /// block.
    range: Range<usize>,
    /// Edits of paragraphs inside the block, dropped with it.
    edits: BTreeMap<usize, String>,
    /// Blocks deleted inside the block before it, by the start and end of their ranges.
    removed: BTreeMap<usize, usize>,
    /// The size of the main part before the deletion.
    main_size: u64,
}

impl Deleted {
    /// The paragraphs whose edits the deletion dropped with the block.
    pub(super) fn edited(&self) -> impl Iterator<Item = usize> + '_ {
        self.edits.keys().copied()
    }
}

/// Whether `last` may end a container, which must end with a paragraph when `paragraph`
/// is true; `None` stands for a container left empty, which none may be. A content
/// control ends its container with the last of its own blocks.
fn may_end_with(last: Option<&BlockNode>, paragraph: bool) -> bool {
    match last {
        None => false,
        Some(BlockNode::Paragraph(_)) => true,
        Some(BlockNode::Table(_)) => !paragraph,
        Some(BlockNode::ContentControl(control)) => {
            may_end_with(control.content.blocks.last(), paragraph)
        }
    }
}

/// What in a block keeps it from being deleted.
#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Section,
    Cuts(Boundary),
}

/// Kinds of ranges whose start and end are separate elements paired by `w:id`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pair {
    Bookmark,
    Permission,
    CustomXmlInsertion,
    CustomXmlDeletion,
}

impl Pair {
    const ALL: [Self; 4] = [
        Self::Bookmark,
        Self::Permission,
        Self::CustomXmlInsertion,
        Self::CustomXmlDeletion,
    ];

    /// The kind of range an element starts or ends: 1 for a start, -1 for an end.
    fn of(local: &str) -> Option<(Self, i64)> {
        Some(match local {
            "bookmarkStart" => (Self::Bookmark, 1),
            "bookmarkEnd" => (Self::Bookmark, -1),
            "permStart" => (Self::Permission, 1),
            "permEnd" => (Self::Permission, -1),
            "customXmlInsRangeStart" => (Self::CustomXmlInsertion, 1),
            "customXmlInsRangeEnd" => (Self::CustomXmlInsertion, -1),
            "customXmlDelRangeStart" => (Self::CustomXmlDeletion, 1),
            "customXmlDelRangeEnd" => (Self::CustomXmlDeletion, -1),
            _ => return None,
        })
    }

    fn boundary(self) -> Boundary {
        match self {
            Self::Bookmark => Boundary::Bookmark,
            Self::Permission => Boundary::Permission,
            Self::CustomXmlInsertion | Self::CustomXmlDeletion => Boundary::TrackedChange,
        }
    }
}

/// Starts less ends of one kind of range in a block, by number and by id.
///
/// The ids are summed as keyed hashes, which stand for the multiset of ids in constant
/// memory: the sums of starts and ends are equal when every start meets its end, and
/// differ otherwise but for a chance of 2^-64 that no document can aim at, since the key
/// is random. A block of a million bookmarks thus costs no more than one.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Balance {
    count: i64,
    ids: u64,
}

impl Balance {
    fn add(&mut self, step: i64, id: u64) {
        self.count += step;
        self.ids = if step > 0 {
            self.ids.wrapping_add(id)
        } else {
            self.ids.wrapping_sub(id)
        };
    }
}

/// Reads one block's element from `input`, with `bindings` in scope around it, and tells
/// what keeps it from being deleted, if anything. `word` is the URI of the document's
/// WordprocessingML namespace; elements of other namespaces are skipped.
fn scan(
    input: impl BufRead,
    bindings: &[(String, String)],
    word: &str,
    limits: &Limits,
) -> Result<Option<Refusal>, ScanError> {
    let mut scanner = Scanner::within(input, limits, bindings);
    let mut ranges = [Balance::default(); Pair::ALL.len()];
    let key = RandomState::new();
    // Complex fields begun in the block and not ended yet.
    let mut fields = 0usize;
    loop {
        let scanned = scanner.next()?;
        let element = match &scanned.event {
            Event::Start(element) | Event::Empty(element) => element,
            Event::Eof => break,
            _ => continue,
        };
        if scanned.space.word_uri() != Some(word) {
            continue;
        }
        let attribute = |local| {
            scanned
                .namespaces
                .attribute(element, scanned.space, local)
                .map(|value| value.into_owned())
        };
        let refusal = match element.local_name().as_ref() {
            "sectPr" => Some(Refusal::Section),
            "commentRangeStart" | "commentRangeEnd" | "commentReference" => {
                Some(Refusal::Cuts(Boundary::Comment))
            }
            "moveFrom"
            | "moveTo"
            | "moveFromRangeStart"
            | "moveFromRangeEnd"
            | "moveToRangeStart"
            | "moveToRangeEnd"
            | "customXmlMoveFromRangeStart"
            | "customXmlMoveFromRangeEnd"
            | "customXmlMoveToRangeStart"
            | "customXmlMoveToRangeEnd" => Some(Refusal::Cuts(Boundary::TrackedChange)),
            "fldChar" => match attribute("fldCharType").as_deref() {
                Some("begin") => {
                    fields += 1;
                    None
                }
                Some("separate") => (fields == 0).then_some(Refusal::Cuts(Boundary::Field)),
                Some("end") => match fields.checked_sub(1) {
                    Some(open) => {
                        fields = open;
                        None
                    }
                    None => Some(Refusal::Cuts(Boundary::Field)),
                },
                _ => None,
            },
            local => {
                if let Some((pair, step)) = Pair::of(local) {
                    let id = key.hash_one(attribute("id").unwrap_or_default());
                    ranges[pair as usize].add(step, id);
                }
                None
            }
        };
        if refusal.is_some() {
            return Ok(refusal);
        }
    }
    if fields > 0 {
        return Ok(Some(Refusal::Cuts(Boundary::Field)));
    }
    Ok(Pair::ALL
        .into_iter()
        .find(|&pair| ranges[pair as usize] != Balance::default())
        .map(|pair| Refusal::Cuts(pair.boundary())))
}

#[cfg(test)]
pub(in crate::document) mod tests {
    use std::io::{Cursor, Write};

    use super::*;
    use crate::Package;
    use crate::document::index::Index;
    use crate::document::inserted::Position;
    use crate::document::paragraph::ParagraphTree;
    use crate::document::styles::Hiding;

    /// A package whose main part has `body`, and no other part than the two that name it.
    pub(in crate::document) fn docx(body: &str) -> Vec<u8> {
        let parts = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
                    .to_owned(),
            ),
            (
                "_rels/.rels",
                concat!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
                    r#"</Relationships>"#
                )
                .to_owned(),
            ),
            (
                "word/document.xml",
                format!(
                    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
                ),
            ),
        ];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            zip.start_file(name, crate::package::deflated())
                .expect("an entry starts");
            zip.write_all(xml.as_bytes()).expect("an entry is written");
        }
        zip.finish().expect("the archive is finished").into_inner()
    }

    /// An edit checks the part limit against the size it keeps: it must be the size the
    /// save writes, through a deletion that holds edits and deletions of its own, and once
    /// they are undone.
    #[test]
    fn the_main_part_size_is_the_size_the_save_writes() {
        let original = docx(concat!(
            "<w:tbl><w:tr><w:tc>",
            "<w:p><w:r><w:t>a</w:t></w:r></w:p><w:p><w:r><w:t>b</w:t></w:r></w:p>",
            "</w:tc></w:tr></w:tbl>",
            "<w:p><w:r><w:t>c</w:t></w:r></w:p><w:p/>"
        ));
        let mut document = Document::open(original).expect("opens");
        let written = |document: &Document| {
            let saved = Package::open(document.save().expect("saves")).expect("reopens");
            let main = saved
                .read_part(document.main_part_name())
                .expect("a main part");
            main.len() as u64
        };
        let at = |text: &str| -> Address { text.parse().expect("an address") };
        let mut journal = Journal::new();
        document
            .replace_recorded(&at("t1.r1.c1.p2"), "b", "bbbb", &mut journal)
            .expect("replaces in the table");
        document
            .delete_recorded(&at("t1.r1.c1.p1"), &mut journal)
            .expect("deletes in the table");
        document
            .replace_recorded(&at("p1"), "c", "cc", &mut journal)
            .expect("replaces after the table");
        assert_eq!(document.main_size, written(&document));
        document
            .delete_recorded(&at("t1"), &mut journal)
            .expect("deletes the table");
        assert_eq!(document.main_size, written(&document));
        document.undo(journal);
        assert_eq!(document.main_size, written(&document));
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }

    /// The same through rows inserted and deleted: an inserted row, one copied from it,
    /// an original row holding an edit and an inserted paragraph, and the inserted row
    /// deleted again.
    #[test]
    fn the_main_part_size_follows_rows_inserted_and_deleted() {
        let original = docx(concat!(
            r#"<w:tbl><w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:tcPr><w:tcW w:w="900"/></w:tcPr>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p></w:tc></w:tr>"#,
            "<w:tr><w:tc><w:p><w:r><w:t>b</w:t></w:r></w:p></w:tc></w:tr>",
            "<w:tr><w:tc><w:p><w:r><w:t>c</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"
        ));
        let mut document = Document::open(original).expect("opens");
        let written = |document: &Document| {
            let saved = Package::open(document.save().expect("saves")).expect("reopens");
            let main = saved
                .read_part(document.main_part_name())
                .expect("a main part");
            main.len() as u64
        };
        let at = |text: &str| -> Address { text.parse().expect("an address") };
        let mut journal = Journal::new();
        document
            .insert_row_recorded(&at("t1.r1"), Position::After, &mut journal)
            .expect("inserts a copy of the first row");
        assert_eq!(document.main_size, written(&document));
        document
            .insert_row_recorded(&at("t1.r2"), Position::Before, &mut journal)
            .expect("inserts a copy of the inserted row");
        assert_eq!(document.main_size, written(&document));
        document
            .replace_recorded(&at("t1.r5.c1.p1"), "c", "cc", &mut journal)
            .expect("replaces in the last row");
        #[cfg(feature = "markdown")]
        document
            .insert_markdown_recorded(&at("t1.r5.c1.p1"), Position::After, "d", &mut journal)
            .expect("inserts a paragraph in the last row");
        document
            .delete_recorded(&at("t1.r5"), &mut journal)
            .expect("deletes the last row with its edit");
        assert_eq!(document.main_size, written(&document));
        document
            .delete_recorded(&at("t1.r3"), &mut journal)
            .expect("deletes an inserted row");
        assert_eq!(document.main_size, written(&document));
        document.undo(journal);
        assert_eq!(document.main_size, written(&document));
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }

    /// Deleting or inserting a block reads the mark of the paragraph before it as it
    /// streams past, and filling a paragraph reads its mark from the tree: both must find
    /// the same change wherever the markup puts it.
    #[test]
    fn streamed_mark_equals_tree_mark_wherever_the_markup_puts_it() {
        let w = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
        let cases = [
            (r#"<w:pPr><w:rPr><w:del/></w:rPr></w:pPr>"#, true),
            (r#"<w:pPr><w:rPr><w:b/><w:moveFrom/></w:rPr></w:pPr>"#, true),
            (
                r#"<w:pPr><w:pStyle w:val="A"/><w:rPr><w:del/></w:rPr></w:pPr>"#,
                true,
            ),
            ("<w:pPr> <w:rPr> <w:del></w:del> </w:rPr> </w:pPr>", true),
            (
                &format!(r#"<w:pPr xmlns:v="{w}"><v:rPr><v:del/></v:rPr></w:pPr>"#),
                true,
            ),
            // Out of the schema's order, the change of the properties comes first.
            (
                r#"<w:pPr><w:pPrChange><w:pPr/></w:pPrChange><w:rPr><w:del/></w:rPr></w:pPr>"#,
                true,
            ),
            (r#"<w:pPr><w:rPr><w:ins/></w:rPr></w:pPr>"#, false),
            (r#"<w:pPr><w:rPr><w:moveTo/></w:rPr></w:pPr>"#, false),
            (r#"<w:pPr><w:rPr/><w:rPr><w:del/></w:rPr></w:pPr>"#, false),
            (r#"<w:pPr><w:rPr><x:del/></w:rPr></w:pPr>"#, false),
            (r#"<w:pPr><x:rPr><w:del/></x:rPr></w:pPr>"#, false),
            (r#"<x:pPr><w:rPr><w:del/></w:rPr></x:pPr>"#, false),
            (
                r#"<w:pPr><w:rPr><w:rPrChange><w:rPr><w:del/></w:rPr></w:rPrChange></w:rPr></w:pPr>"#,
                false,
            ),
            (
                r#"<w:pPr><w:pPrChange><w:pPr><w:rPr><w:del/></w:rPr></w:pPr></w:pPrChange></w:pPr>"#,
                false,
            ),
            (
                r#"<w:pPr><w:sectPr><w:rPr><w:del/></w:rPr></w:sectPr></w:pPr>"#,
                false,
            ),
            (r#"<x:a/><w:pPr><w:rPr><w:del/></w:rPr></w:pPr>"#, false),
            (
                r#"<w:r><w:t>a</w:t></w:r><w:pPr><w:rPr><w:del/></w:rPr></w:pPr>"#,
                false,
            ),
            (
                r#"<w:del><w:r><w:delText>a</w:delText></w:r></w:del>"#,
                false,
            ),
            (r#"<w:pPr/>"#, false),
            (r#"<w:pPr><w:rPr/></w:pPr>"#, false),
            ("", false),
        ];
        for (content, expected) in cases {
            let xml = format!(
                r#"<w:document xmlns:w="{w}" xmlns:x="urn:x"><w:body><w:p>{content}<w:r><w:t>b</w:t></w:r></w:p></w:body></w:document>"#
            );
            let index = Index::build(xml.as_bytes(), &Limits::default(), &Hiding::default())
                .ok()
                .expect("indexes");
            let paragraph = &index.paragraphs[0];
            let element = &xml[paragraph.range.clone()];
            let bindings = index.bindings(paragraph.scope);
            let tree = ParagraphTree::parse(element, &bindings, index.word).expect("parses");
            let streamed = mark_joins_next(
                element.as_bytes(),
                &bindings,
                index.word,
                &Limits::default(),
            )
            .expect("reads");
            assert_eq!(tree.mark_joins_next(), expected, "{content}");
            assert_eq!(streamed, expected, "{content}");
        }
        let empty = "<w:p/>";
        let bindings = [("w".to_owned(), w.to_owned())];
        assert!(
            !mark_joins_next(empty.as_bytes(), &bindings, w, &Limits::default()).expect("reads")
        );
    }
}
