//! Blocks written from Markdown and inserted before or after a block of the document.
//!
//! The text is written by the writer of new documents (`markdown/writer.rs`), in the
//! document's own styles, and read back by the index's streaming pass (`fragment.rs`).
//! The blocks then join the outline as inserted blocks (`inserted.rs`): saving writes them
//! at their place in the original main part, and every edit reaches them as it reaches
//! the others.

mod fragment;

use super::Document;
use super::address::{Address, Step};
use super::blocks::Counts;
use super::edit::{Journal, Overwritten};
use super::index::BlockNode;
use crate::markdown::{self, Refusal};
use crate::{Boundary, EditError};

/// Where an insertion puts its blocks: next to the block it names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Position {
    /// Right before the block.
    Before,
    /// Right after the block.
    After,
}

impl Document {
    /// Writes `markdown` as blocks and inserts them before or after the block at
    /// `address`, in its container, and returns the addresses the inserted blocks have.
    ///
    /// The text is read as [`Document::from_markdown`] reads it, and written in the
    /// document's own styles: a paragraph takes the default paragraph style, and a heading
    /// the document's style of the built-in name `heading 1` to `heading 6`, found and
    /// added as [`Document::set_paragraph_style`] finds and adds it. What the styles cannot
    /// say is written on the text: bold, italic, strikethrough, code in a monospace font,
    /// the colour and underline of a link, the indent of a list item or a quote and the bar
    /// of a quote. A table spans the width of what holds it, its columns in equal shares,
    /// since the width of the page is not known. Links to the web and to mail become
    /// hyperlinks, with relationships added to the main part's relationships.
    ///
    /// The blocks are numbered with the others of their container: inserting two
    /// paragraphs before `p3` makes them `p3` and `p4`, and the block that was `p3` is
    /// `p5`. Word joins two tables that touch, and keeps a paragraph after a table that
    /// ends the body or a cell, so an empty paragraph is inserted between a table and
    /// a table next to it, and after a table that would end such a container; it is one of
    /// the blocks returned. Every other byte of the main part stays as it was, and every
    /// edit, deletion included, reaches the new blocks as it reaches the others.
    ///
    /// The insertion is refused, and the document left as it was, when:
    ///
    /// - there is no block at `address`, or it is a table cell
    ///   ([`EditError::CellBlock`]): a block goes before or after a block of a cell;
    /// - the text is too long or its tables too sparse to parse within the document's
    ///   [`Limits`](crate::Limits) ([`EditError::MarkdownTooLarge`],
    ///   [`EditError::MarkdownTablesTooSparse`]), or writes no block
    ///   ([`EditError::EmptyMarkdown`]);
    /// - the place lies inside a complex field, whose code or result the blocks would join
    ///   ([`EditError::InsideBoundary`]);
    /// - a heading's style cannot be found or added ([`EditError::NoStylesPart`],
    ///   [`EditError::StyleConflict`]), or text of the blocks would be hidden by the
    ///   document's styles ([`EditError::ChangesHiddenText`]);
    /// - the main part would grow past the document's limits ([`EditError::UnusablePart`]).
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::Position;
    /// let inserted = document.insert_markdown(
    ///     &"p2".parse()?,
    ///     Position::After,
    ///     "## Delivery\n\nGoods are delivered **within 30 days**.",
    /// )?;
    /// assert_eq!(inserted.len(), 2);
    /// # Ok(()) }
    /// ```
    pub fn insert_markdown(
        &mut self,
        address: &Address,
        position: Position,
        markdown: &str,
    ) -> Result<Vec<Address>, EditError> {
        let mut inserted = Vec::new();
        self.run_alone(|document, journal| {
            inserted = document.insert_markdown_recorded(address, position, markdown, journal)?;
            Ok(())
        })?;
        Ok(inserted)
    }

    /// Inserts blocks as [`Document::insert_markdown`] does, recording in `journal` what
    /// the insertion added. Blocks that earlier edits of the same batch inserted after the
    /// same block keep their place before the new ones.
    pub(super) fn insert_markdown_recorded(
        &mut self,
        address: &Address,
        position: Position,
        markdown: &str,
        journal: &mut Journal,
    ) -> Result<Vec<Address>, EditError> {
        markdown::check(markdown, &self.limits).map_err(|refusal| match refusal {
            Refusal::TooLarge { size, limit } => EditError::MarkdownTooLarge { size, limit },
            Refusal::TablesTooSparse { cells, limit } => {
                EditError::MarkdownTablesTooSparse { cells, limit }
            }
        })?;
        let place = self.place(address, position, Fresh::of(self, journal))?;
        if !self.index.fields_at(place.offset).is_empty() {
            return Err(EditError::InsideBoundary {
                address: address.clone(),
                boundary: Boundary::Field,
            });
        }
        let (paragraphs, scopes, serials, main_size) = (
            self.index.paragraphs.len(),
            self.index.scopes.len(),
            self.serials,
            self.main_size,
        );
        let blocks = self.write_blocks(address, &place, markdown, journal)?;
        let count = blocks.len();
        let container = self
            .index
            .body
            .container_mut(place.parent.steps())
            .expect("the place was found in this container");
        container.blocks.splice(place.index..place.index, blocks);
        let point = self.inserted.insert(place.offset).then_some(place.offset);
        journal.push(Overwritten::Inserted(Inserted {
            parent: place.parent.clone(),
            index: place.index,
            count,
            paragraphs,
            scopes,
            serials,
            point,
            main_size,
        }));
        Ok(self.addresses(&place, count))
    }

    /// Where blocks inserted next to the block at `address` go.
    fn place(
        &self,
        address: &Address,
        position: Position,
        fresh: Fresh,
    ) -> Result<Place, EditError> {
        let no_such_block = || EditError::NoSuchBlock {
            address: address.clone(),
        };
        let (parent, step) = address.split_last().ok_or_else(no_such_block)?;
        if let Step::Cell { .. } = step {
            return Err(match self.block_paragraphs(address) {
                Some(_) => EditError::CellBlock {
                    address: address.clone(),
                },
                None => no_such_block(),
            });
        }
        let paragraphs = &self.index.paragraphs;
        let container = self
            .index
            .body
            .container(parent.steps())
            .ok_or_else(no_such_block)?;
        let blocks = &container.blocks;
        let target = container.position(step).ok_or_else(no_such_block)?;
        let block = &blocks[target];
        let range = block.range(paragraphs);
        let (index, offset) = match position {
            Position::Before => (target, range.start),
            Position::After => {
                // What the batch inserted after the block stays before the new blocks, in
                // the batch's order.
                let skipped = blocks[target + 1..]
                    .iter()
                    .take_while(|block| fresh.holds(block))
                    .count();
                (target + 1 + skipped, range.end)
            }
        };
        // Blocks inserted between the same two blocks are written at one offset, in their
        // order, as one run.
        let neighbour = [index.checked_sub(1), Some(index)]
            .into_iter()
            .flatten()
            .filter_map(|at| blocks.get(at))
            .find(|block| block.is_inserted(paragraphs));
        let offset = neighbour.map_or(offset, |block| block.range(paragraphs).start);
        let is_table = |at: Option<usize>| {
            at.and_then(|at| blocks.get(at))
                .is_some_and(|block| matches!(block, BlockNode::Table(_)))
        };
        Ok(Place {
            index,
            offset,
            scope: block.scope(paragraphs),
            table_before: is_table(index.checked_sub(1)),
            table_after: is_table(Some(index)),
            ends: index == blocks.len() && self.ends_with_paragraph(&parent),
            hiding: self.table_hiding(&parent),
            parent,
        })
    }

    /// What the style of the innermost table around the container at `address` sets about
    /// hiding text, which a paragraph inserted there takes.
    fn table_hiding(&self, address: &Address) -> Option<bool> {
        let mut container = &self.index.body;
        let mut hiding = None;
        let mut steps = address.steps().iter();
        while let Some(&step) = steps.next() {
            let position = container.position(step)?;
            container = match &container.blocks[position] {
                BlockNode::Table(table) => {
                    let Some(&Step::Cell { row, column }) = steps.next() else {
                        return None;
                    };
                    hiding = table.hiding;
                    let row = table.rows.get(row.checked_sub(1)?)?;
                    row.cells.get(column.checked_sub(1)?)?
                }
                BlockNode::ContentControl(control) => &control.content,
                BlockNode::Paragraph(_) => return None,
            };
        }
        hiding
    }

    /// The addresses of the `count` blocks inserted at `place`.
    fn addresses(&self, place: &Place, count: usize) -> Vec<Address> {
        let container = self
            .index
            .body
            .container(place.parent.steps())
            .expect("the blocks were inserted in this container");
        let mut counts = Counts::default();
        container.blocks[..place.index + count]
            .iter()
            .map(|block| counts.step(block))
            .skip(place.index)
            .map(|step| {
                let mut steps = place.parent.steps().to_vec();
                steps.push(step);
                Address::from_steps(steps)
            })
            .collect()
    }

    /// Takes out blocks an insertion added, latest insertion first, and what came with
    /// them: their paragraphs, the scopes they declared and the insertion point.
    pub(super) fn uninsert(&mut self, inserted: Inserted) {
        let Inserted {
            parent,
            index,
            count,
            paragraphs,
            scopes,
            serials,
            point,
            main_size,
        } = inserted;
        self.index
            .body
            .container_mut(parent.steps())
            .expect("undone latest first, an insertion finds its container as it left it")
            .blocks
            .drain(index..index + count);
        self.index.paragraphs.truncate(paragraphs);
        self.edits.split_off(&paragraphs);
        self.index.scopes.truncate(scopes);
        self.serials = serials;
        if let Some(point) = point {
            self.inserted.remove(&point);
        }
        self.main_size = main_size;
    }
}

/// Where blocks are inserted.
struct Place {
    /// The container.
    parent: Address,
    /// The position in the container's blocks of the first one.
    index: usize,
    /// The offset of the original main part where they are written.
    offset: usize,
    /// The namespace scope they sit in.
    scope: usize,
    /// Whether a table comes right before them, or right after.
    table_before: bool,
    table_after: bool,
    /// Whether they end a container that must end with a paragraph.
    ends: bool,
    /// What the table around the container sets about hiding text.
    hiding: Option<bool>,
}

/// The blocks a batch has inserted so far: the paragraphs and tables inserted since its
/// first insertion.
#[derive(Debug, Clone, Copy)]
struct Fresh {
    paragraphs: usize,
    serials: u64,
}

impl Fresh {
    /// The blocks the batch that `journal` records has inserted.
    fn of(document: &Document, journal: &Journal) -> Self {
        journal
            .iter()
            .find_map(|overwritten| match overwritten {
                Overwritten::Inserted(inserted) => Some(Self {
                    paragraphs: inserted.paragraphs,
                    serials: inserted.serials,
                }),
                _ => None,
            })
            .unwrap_or(Self {
                paragraphs: document.index.paragraphs.len(),
                serials: document.serials,
            })
    }

    fn holds(self, block: &BlockNode) -> bool {
        match block {
            BlockNode::Paragraph(id) => *id >= self.paragraphs,
            BlockNode::Table(table) => table
                .inserted
                .as_ref()
                .is_some_and(|inserted| inserted.serial >= self.serials),
            BlockNode::ContentControl(_) => false,
        }
    }
}

/// What an insertion added, kept so that a refused batch can take it out.
pub(super) struct Inserted {
    /// The container the blocks went into.
    parent: Address,
    /// The position of the first block in the container's blocks.
    index: usize,
    count: usize,
    /// How many paragraphs and scopes the index had before, and the next serial.
    paragraphs: usize,
    scopes: usize,
    serials: u64,
    /// The insertion point, when the insertion added it.
    point: Option<usize>,
    /// The size of the main part before.
    main_size: u64,
}
