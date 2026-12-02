//! Block structure of the body: what an address points at, and block text.

use super::Document;
use super::address::{Address, Step};
use super::index::{BlockNode, Container, Table};

/// A block of the document with its address and current text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    address: Address,
    kind: BlockKind,
    text: String,
}

impl Block {
    /// The address of the block in the version of the document it was read from.
    pub fn address(&self) -> &Address {
        &self.address
    }

    /// What kind of block this is.
    pub fn kind(&self) -> BlockKind {
        self.kind
    }

    /// Text of the block: one line per paragraph it contains, in document order.
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// The kinds of addressable blocks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum BlockKind {
    /// A paragraph (`w:p`).
    Paragraph,
    /// A table (`w:tbl`).
    Table,
    /// A table cell (`w:tc`).
    Cell,
    /// A block-level content control (`w:sdt`).
    ContentControl,
}

/// What an address resolves to.
enum Target<'a> {
    Paragraph(usize),
    Table(&'a Table),
    /// A cell or the content of a content control.
    Container(&'a Container),
}

impl Document {
    /// Every addressable block in document order: each container comes before the blocks
    /// inside it, so the text of a paragraph in a table also appears in the text of its
    /// cell and of its table.
    pub fn blocks(&self) -> Vec<Block> {
        let mut blocks = Vec::new();
        self.outline(&self.index.body, &Address::body(), &mut blocks);
        blocks
    }

    /// Text of the body: one line per paragraph, including paragraphs in tables and
    /// content controls, in document order.
    ///
    /// A line holds the text of the paragraph's `w:t` elements, with `w:tab` as a tab and
    /// `w:br` or `w:cr` as a line feed. Text in tracked deletions, text boxes, headers,
    /// footers, notes and comments is not part of it.
    pub fn text(&self) -> String {
        let mut paragraphs = Vec::new();
        container_paragraphs(&self.index.body, &mut paragraphs);
        self.lines(&paragraphs)
    }

    /// Text of the block at `address`, or `None` if there is no such block.
    pub fn block_text(&self, address: &Address) -> Option<String> {
        self.block_paragraphs(address)
            .map(|paragraphs| self.lines(&paragraphs))
    }

    /// Paragraphs that make up the block at `address`, in document order.
    pub(super) fn block_paragraphs(&self, address: &Address) -> Option<Vec<usize>> {
        let mut paragraphs = Vec::new();
        match self.resolve(address)? {
            Target::Paragraph(id) => paragraphs.push(id),
            Target::Table(table) => table_paragraphs(table, &mut paragraphs),
            Target::Container(container) => container_paragraphs(container, &mut paragraphs),
        }
        Some(paragraphs)
    }

    fn resolve(&self, address: &Address) -> Option<Target<'_>> {
        let mut current: Option<Target<'_>> = None;
        for step in address.steps() {
            current = Some(match *step {
                Step::Cell { row, column } => {
                    let Some(Target::Table(table)) = current else {
                        return None;
                    };
                    let row = table.rows.get(row.checked_sub(1)?)?;
                    Target::Container(row.cells.get(column.checked_sub(1)?)?)
                }
                step => {
                    let container = match current {
                        None => &self.index.body,
                        Some(Target::Container(container)) => container,
                        Some(Target::Paragraph(_) | Target::Table(_)) => return None,
                    };
                    numbered(container)
                        .find_map(|(candidate, block)| (candidate == step).then_some(block))
                        .map(|block| match block {
                            BlockNode::Paragraph(id) => Target::Paragraph(*id),
                            BlockNode::Table(table) => Target::Table(table),
                            BlockNode::ContentControl(content) => Target::Container(content),
                        })?
                }
            });
        }
        current
    }

    fn outline(&self, container: &Container, prefix: &Address, blocks: &mut Vec<Block>) {
        for (step, block) in numbered(container) {
            let address = prefix.child(step);
            match block {
                BlockNode::Paragraph(id) => blocks.push(Block {
                    address,
                    kind: BlockKind::Paragraph,
                    text: self.index.paragraphs[*id].text.to_string(),
                }),
                BlockNode::Table(table) => {
                    let mut paragraphs = Vec::new();
                    table_paragraphs(table, &mut paragraphs);
                    blocks.push(Block {
                        address: address.clone(),
                        kind: BlockKind::Table,
                        text: self.lines(&paragraphs),
                    });
                    for (row_index, row) in table.rows.iter().enumerate() {
                        for (column_index, cell) in row.cells.iter().enumerate() {
                            let address = address.child(Step::Cell {
                                row: row_index + 1,
                                column: column_index + 1,
                            });
                            self.push_container(cell, address, BlockKind::Cell, blocks);
                        }
                    }
                }
                BlockNode::ContentControl(content) => {
                    self.push_container(content, address, BlockKind::ContentControl, blocks);
                }
            }
        }
    }

    fn push_container(
        &self,
        container: &Container,
        address: Address,
        kind: BlockKind,
        blocks: &mut Vec<Block>,
    ) {
        let mut paragraphs = Vec::new();
        container_paragraphs(container, &mut paragraphs);
        blocks.push(Block {
            address: address.clone(),
            kind,
            text: self.lines(&paragraphs),
        });
        self.outline(container, &address, blocks);
    }

    fn lines(&self, paragraphs: &[usize]) -> String {
        let texts = paragraphs
            .iter()
            .map(|&id| &*self.index.paragraphs[id].text);
        let length = texts.clone().map(|text| text.len() + 1).sum::<usize>();
        let mut lines = String::with_capacity(length);
        for (index, text) in texts.enumerate() {
            if index > 0 {
                lines.push('\n');
            }
            lines.push_str(text);
        }
        lines
    }
}

/// Blocks of a container with their steps: each kind is numbered from 1.
fn numbered(container: &Container) -> impl Iterator<Item = (Step, &BlockNode)> {
    let (mut paragraphs, mut tables, mut controls) = (0, 0, 0);
    container.blocks.iter().map(move |block| {
        let step = match block {
            BlockNode::Paragraph(_) => {
                paragraphs += 1;
                Step::Paragraph(paragraphs)
            }
            BlockNode::Table(_) => {
                tables += 1;
                Step::Table(tables)
            }
            BlockNode::ContentControl(_) => {
                controls += 1;
                Step::ContentControl(controls)
            }
        };
        (step, block)
    })
}

fn container_paragraphs(container: &Container, paragraphs: &mut Vec<usize>) {
    for block in &container.blocks {
        match block {
            BlockNode::Paragraph(id) => paragraphs.push(*id),
            BlockNode::Table(table) => table_paragraphs(table, paragraphs),
            BlockNode::ContentControl(content) => container_paragraphs(content, paragraphs),
        }
    }
}

fn table_paragraphs(table: &Table, paragraphs: &mut Vec<usize>) {
    for row in &table.rows {
        for cell in &row.cells {
            container_paragraphs(cell, paragraphs);
        }
    }
}
