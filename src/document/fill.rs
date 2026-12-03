//! Filling an empty block with text: a run written into an empty paragraph, or into the
//! first paragraph of an empty cell, formatted as the paragraph mark is. The cells a fill
//! writes into or inside are checked in `cell.rs`. See ADR 0010.

mod cell;

pub(super) use cell::CellMarkup;

use xot::{NameId, Node};

use super::Document;
use super::address::{Address, Step};
use super::edit::Journal;
use super::index::BlockNode;
use super::paragraph::{ParagraphText, ParagraphTree, Visibility};
use super::replace::{check_characters, joined};
use super::search;
use crate::{Boundary, EditError};

impl Document {
    /// Writes `text` into the block at `address`, which has none: an empty paragraph, or an
    /// empty table cell, whose first paragraph takes it.
    ///
    /// The text goes into a new run at the end of the paragraph, after everything it holds,
    /// which stays where it is: marks, runs without text and comment references alike. The
    /// one exception is a bookmark or permission range that starts and ends in the
    /// paragraph: the run goes right before the first end of such a range, and so lies
    /// inside every range open there, a comment's range around it included. A blank that a
    /// bookmark marks then names the text written into it, and a region of a protected
    /// document where editing is permitted covers it.
    ///
    /// The run takes the run properties of the paragraph mark (`w:pPr/w:rPr`), as Word
    /// formats text typed into an empty paragraph, in their order, without those that
    /// record the mark's own revisions (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`,
    /// `w:rPrChange`); a mark without other properties gives a run without any. A tab,
    /// line feed or non-breaking hyphen (U+2011) in `text` becomes a `w:tab`, `w:br` or
    /// `w:noBreakHyphen`, and a carriage return counts as a line feed, so the block reads
    /// back as `text`. Only that paragraph is parsed and written anew; every other byte of
    /// the main part stays as it was.
    ///
    /// A paragraph is empty when it has no text, hidden text included, and holds nothing
    /// but its properties, runs without text, comment references, and marks that carry
    /// none: bookmarks, comment ranges, permission ranges, proofing marks and rendered page
    /// breaks. A cell is empty when its own markup holds nothing but its properties, such
    /// marks and paragraphs, and each of its paragraphs is empty; the paragraphs after the
    /// first stay as they are. Every paragraph is checked before the first is written. A
    /// paragraph inside a block-level content control, and a cell inside a content control
    /// or custom XML around its row or around the cell, are filled like any other.
    ///
    /// The edit is refused, and the document left unchanged, when:
    ///
    /// - there is no block at `address` ([`EditError::NoSuchBlock`]), or it is a cell
    ///   without a paragraph, where Word expects one at the end of every cell
    ///   ([`EditError::MalformedBlock`]);
    /// - the block has text ([`EditError::BlockNotEmpty`]), which a fill does not
    ///   overwrite;
    /// - it is a table or a cell that holds one ([`EditError::TableBlock`]), a row
    ///   ([`EditError::RowBlock`]), or a block-level content control or a cell that holds
    ///   one ([`EditError::CutsBoundary`] with [`Boundary::ContentControl`]): the text goes
    ///   into a paragraph or a cell the caller names;
    /// - the block is, or lies in, a cell that continues a merge
    ///   ([`EditError::MergedCell`]): one that
    ///   [continues the cell above it](crate::GridPlace::continues_above), or whose
    ///   `w:hMerge` has no value or one other than `restart`. Word shows the cell where
    ///   the merge starts in its place, and not the text;
    /// - the block is, or lies in, a cell whose insertion, deletion or change of vertical
    ///   merge is tracked (`w:cellIns`, `w:cellDel`, `w:cellMerge`), or a row whose
    ///   insertion or deletion is (`w:ins`, `w:del`) ([`EditError::CutsBoundary`] with
    ///   [`Boundary::TrackedChange`]): rejecting the insertion or accepting the deletion
    ///   would remove the text with the cell or row, and deciding on the merge whether
    ///   Word shows it;
    /// - a cell to fill holds anything else besides its paragraphs, such as alternate
    ///   content, an imported document (`w:altChunk`), custom XML, a tracked change or an
    ///   element docxee does not know ([`EditError::CutsBoundary`] naming it), which the
    ///   block's text does not show;
    /// - a paragraph holds anything else: hidden text, a field, a hyperlink, a content
    ///   control, a tracked change, inline markup, ruby, alternate content, or content
    ///   that is not text, such as a picture, a symbol, a note reference or an element
    ///   docxee does not know ([`EditError::CutsBoundary`] naming it). The new text would
    ///   stand next to content that the block's text does not show;
    /// - a paragraph's mark is a tracked deletion or the source of a tracked move
    ///   ([`EditError::CutsBoundary`] with [`Boundary::TrackedChange`]): accepting the
    ///   change would join the text to the next paragraph. A mark that is a tracked
    ///   insertion or the destination of a move is filled;
    /// - the paragraph lies inside a complex field that began before it
    ///   ([`EditError::InsideBoundary`] with [`Boundary::Field`]), whose code would hide
    ///   the text or whose result Word writes anew;
    /// - the text would be hidden, by the mark's properties or the styles
    ///   ([`EditError::ChangesHiddenText`]);
    /// - `text` is empty ([`EditError::EmptyText`]) or holds a character XML does not allow
    ///   ([`EditError::InvalidCharacter`]);
    /// - the main part or the package would grow past the [`Limits`](crate::Limits) the
    ///   document was opened with ([`EditError::UnusablePart`]).
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// document.fill_text(&"t1.r3.c2".parse()?, "4 500")?;
    /// # Ok(()) }
    /// ```
    pub fn fill_text(&mut self, address: &Address, text: &str) -> Result<(), EditError> {
        self.run_alone(|document, journal| document.fill_recorded(address, text, journal))
    }

    /// Fills a block as [`Document::fill_text`] does, recording in `journal` what the edit
    /// overwrote so that a batch can undo it.
    pub(super) fn fill_recorded(
        &mut self,
        address: &Address,
        text: &str,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let text = search::line_feeds(text);
        if text.is_empty() {
            return Err(EditError::EmptyText);
        }
        check_characters(&text)?;
        let paragraphs = self.fill_paragraphs(address)?;
        self.read_ahead();
        let (&first, others) = paragraphs
            .split_first()
            .expect("a block to fill has a paragraph");
        // Every paragraph is checked before the first is written, the first one in the
        // change below, so that a refusal names what keeps the block from being filled
        // rather than a limit the write reached. The others are read in one pass.
        self.check_paragraphs(address, others, |tree, before, visibility| {
            tree.check_empty(address, before, visibility)
        })?;
        self.edit_paragraph(address, first, journal, |tree, before, visibility| {
            tree.check_empty(address, before, visibility)?;
            let run = tree.fill(&text);
            let paragraph_style = tree.paragraph_style(visibility.hiding);
            if tree.run_hidden(run, visibility, paragraph_style) {
                return Err(EditError::ChangesHiddenText {
                    address: address.clone(),
                });
            }
            Ok(text.into_owned())
        })
    }

    /// The paragraphs of the block at `address` that a fill checks, the one it writes into
    /// first: the paragraph itself, or every paragraph of a cell that holds nothing else.
    /// None of them has text, and no cell around them or the cell itself continues a
    /// merge.
    pub(super) fn fill_paragraphs(&self, address: &Address) -> Result<Vec<usize>, EditError> {
        let no_block = || EditError::NoSuchBlock {
            address: address.clone(),
        };
        let paragraphs = self.block_paragraphs(address).ok_or_else(no_block)?;
        if paragraphs
            .iter()
            .any(|&id| !self.index.paragraphs[id].text.is_empty())
        {
            return Err(EditError::BlockNotEmpty {
                address: address.clone(),
            });
        }
        let table = || EditError::TableBlock {
            address: address.clone(),
        };
        let control = || EditError::CutsBoundary {
            address: address.clone(),
            boundary: Boundary::ContentControl,
        };
        let cell = match address.steps().last() {
            Some(Step::Paragraph(_)) => false,
            Some(Step::Cell { .. }) => true,
            Some(Step::Table(_)) => return Err(table()),
            Some(Step::Row(_)) => {
                return Err(EditError::RowBlock {
                    address: address.clone(),
                });
            }
            Some(Step::ContentControl(_)) => return Err(control()),
            None => return Err(no_block()),
        };
        // A merge makes every place in the cell one Word does not show, so it is named
        // before what the cell holds.
        let cells = self.cells_along(address);
        cell::check(address, &cells)?;
        if cell && let Some(target) = cells.last() {
            let refusal = target.content.blocks.iter().find_map(|block| match block {
                BlockNode::Paragraph(_) => None,
                BlockNode::Table(_) => Some(table()),
                BlockNode::ContentControl(_) => Some(control()),
            });
            if let Some(refusal) = refusal {
                return Err(refusal);
            }
        }
        if paragraphs.is_empty() {
            return Err(EditError::MalformedBlock {
                address: address.clone(),
                message: "the cell has no paragraph to write the text into".to_owned(),
            });
        }
        Ok(paragraphs)
    }
}

impl ParagraphTree {
    /// Refuses a paragraph, which reads as `text` and has no text, that a fill may not
    /// write into: one inside a complex field that began before it, or one that holds
    /// anything a fill does not leave in place; see [`ParagraphTree::fill_boundary`].
    fn check_empty(
        &self,
        address: &Address,
        text: &ParagraphText,
        visibility: Visibility<'_>,
    ) -> Result<(), EditError> {
        if !visibility.fields.is_empty() {
            return Err(EditError::InsideBoundary {
                address: address.clone(),
                boundary: Boundary::Field,
            });
        }
        match self.fill_boundary(text) {
            Some(boundary) => Err(EditError::CutsBoundary {
                address: address.clone(),
                boundary,
            }),
            None => Ok(()),
        }
    }

    /// The first thing in this paragraph, which reads as `text` and has no text, that new
    /// text would stand next to, in document order.
    ///
    /// The paragraph's properties as its first child, runs that hold nothing but their
    /// properties, empty `w:t` elements, rendered page breaks and comment references, and
    /// marks that carry no text (bookmarks, comment ranges, permission ranges, proofing
    /// marks) stay where they are. Text in a run is hidden text, since the paragraph reads
    /// as empty; anything else names its boundary as between the ends of a replaced
    /// fragment, and an element docxee does not know is content that is not text.
    fn fill_boundary(&self, text: &ParagraphText) -> Option<Boundary> {
        let names = &self.names;
        let marks = [
            names.bookmark_start,
            names.bookmark_end,
            names.comment_range_start,
            names.comment_range_end,
            names.perm_start,
            names.perm_end,
            names.proof_err,
        ];
        let elements = self
            .xot
            .children(self.paragraph)
            .filter(|&child| self.xot.is_element(child));
        for (index, child) in elements.enumerate() {
            let name = self.name(child).expect("an element has a name");
            let boundary = if name == names.r {
                self.run_boundary(child)
            } else if index == 0 && name == names.p_pr {
                self.mark_boundary(child)
            } else if marks.contains(&name) {
                None
            } else {
                Some(self.marker(name).unwrap_or(Boundary::InlineContent))
            };
            if boundary.is_some() {
                return boundary;
            }
        }
        // Hidden text lies in runs, and a run with text is refused above; this holds for
        // whatever the walk lets through.
        text.hidden.then_some(Boundary::HiddenText)
    }

    /// The boundary that the paragraph mark's own revision makes, given the paragraph's
    /// `properties`: a mark that is a tracked deletion or the source of a tracked move
    /// joins its paragraph to the next once the change is accepted, and new text with it.
    fn mark_boundary(&self, properties: Node) -> Option<Boundary> {
        let names = &self.names;
        let mark = self.child(properties, names.r_pr)?;
        self.xot
            .children(mark)
            .any(|child| {
                self.name(child)
                    .is_some_and(|name| name == names.del || name == names.move_from)
            })
            .then_some(Boundary::TrackedChange)
    }

    /// What a run of a paragraph without text holds besides its properties, empty `w:t`
    /// elements, rendered page breaks and comment references: hidden text, or the boundary
    /// of anything else. A comment reference anchors a comment and shows no text of its
    /// own.
    fn run_boundary(&self, run: Node) -> Option<Boundary> {
        let names = &self.names;
        let kept = [
            names.r_pr,
            names.last_rendered_page_break,
            names.comment_reference,
        ];
        self.xot
            .children(run)
            .filter(|&child| self.xot.is_element(child))
            .find_map(|child| {
                let name = self.name(child).expect("an element has a name");
                if self.text_run(child).is_some() {
                    return self.has_text(child).then_some(Boundary::HiddenText);
                }
                if kept.contains(&name) {
                    return None;
                }
                Some(self.marker(name).unwrap_or(Boundary::InlineContent))
            })
    }

    /// Adds a run holding `text` to the paragraph, with a copy of the mark's run
    /// properties, and returns it: right before the first end of a bookmark or permission
    /// range that starts and ends in the paragraph, or else after everything the paragraph
    /// holds. A tab, line feed and non-breaking hyphen become elements of their own.
    fn fill(&mut self, text: &str) -> Node {
        let run = self.xot.new_element(self.names.r);
        if let Some(properties) = self.mark_properties() {
            self.xot
                .append(run, properties)
                .expect("a new run accepts properties");
        }
        for piece in joined("", text, "") {
            let node = self.new_piece(&piece);
            self.xot.append(run, node).expect("a new run accepts text");
        }
        match self.collapsed_range_end() {
            Some(end) => self
                .xot
                .insert_before(end, run)
                .expect("a run goes before a mark of its paragraph"),
            None => self
                .xot
                .append(self.paragraph, run)
                .expect("a paragraph accepts a run"),
        }
        run
    }

    /// The first `w:bookmarkEnd` or `w:permEnd` among the paragraph's children that ends a
    /// range a `w:bookmarkStart` or `w:permStart` before it started, matched by `w:id`.
    /// Such a range holds no text, since the paragraph has none.
    fn collapsed_range_end(&mut self) -> Option<Node> {
        let word = self.xot.namespace_for_name(self.names.r);
        let id = self.xot.add_name_ns("id", word);
        let names = &self.names;
        let kinds = [
            (names.bookmark_start, names.bookmark_end),
            (names.perm_start, names.perm_end),
        ];
        // Each range started so far, by the name of its end and its id.
        let mut started: Vec<(NameId, &str)> = Vec::new();
        for child in self.xot.children(self.paragraph) {
            let (Some(name), Some(value)) = (self.name(child), self.xot.get_attribute(child, id))
            else {
                continue;
            };
            if let Some(&(_, end)) = kinds.iter().find(|&&(start, _)| start == name) {
                started.push((end, value));
            } else if started.contains(&(name, value)) {
                return Some(child);
            }
        }
        None
    }

    /// A copy of the run properties of the paragraph mark, the `w:rPr` of a `w:pPr` that
    /// is the paragraph's first child, for a run: without the elements that record the
    /// mark's own revisions, and with what the `w:pPr` sets for its descendants and a run
    /// would not see: the namespaces it declares, and the prefixes its `mc:Ignorable`
    /// makes ignorable, before those of the copy's own. `None` when the mark has no other
    /// property.
    fn mark_properties(&mut self) -> Option<Node> {
        let names = &self.names;
        let paragraph_properties = self
            .first_child(self.paragraph)
            .filter(|&first| self.name(first) == Some(names.p_pr))?;
        let mark = self.child(paragraph_properties, names.r_pr)?;
        let word = self.xot.namespace_for_name(names.r_pr);
        let revisions = [
            names.ins,
            names.del,
            names.move_from,
            names.move_to,
            self.xot.add_name_ns("rPrChange", word),
        ];
        let is_revision = |tree: &Self, node| {
            tree.name(node)
                .is_some_and(|name| revisions.contains(&name))
        };
        let kept = self
            .xot
            .children(mark)
            .any(|child| self.xot.is_element(child) && !is_revision(self, child));
        if !kept {
            return None;
        }
        let copy = self.xot.clone_node(mark);
        let dropped: Vec<Node> = self
            .xot
            .children(copy)
            .filter(|&child| is_revision(self, child))
            .collect();
        for node in dropped {
            self.xot
                .remove(node)
                .expect("a child of an element can be removed");
        }
        for (prefix, namespace) in self.xot.namespace_declarations(paragraph_properties) {
            if self.xot.get_namespace(copy, prefix).is_none() {
                self.xot.set_namespace(copy, prefix, namespace);
            }
        }
        let compatibility = self.xot.namespace_for_name(self.names.alternate_content);
        let ignorable = self.xot.add_name_ns("Ignorable", compatibility);
        if let Some(outer) = self.xot.get_attribute(paragraph_properties, ignorable) {
            let mut prefixes: Vec<&str> = outer.split_whitespace().collect();
            for own in self
                .xot
                .get_attribute(copy, ignorable)
                .unwrap_or_default()
                .split_whitespace()
            {
                if !prefixes.contains(&own) {
                    prefixes.push(own);
                }
            }
            let value = prefixes.join(" ");
            self.xot.set_attribute(copy, ignorable, value);
        }
        Some(copy)
    }
}
