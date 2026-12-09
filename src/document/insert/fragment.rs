//! The blocks of an insertion: Markdown written as XML in the document's styles, read back
//! by the index's streaming pass, and turned into inserted blocks.

use std::cell::RefCell;

use super::Place;
use crate::EditError;
use crate::document::Document;
use crate::document::address::Address;
use crate::document::block_style::too_many_ids;
use crate::document::builtin_styles::ParagraphStyle;
use crate::document::edit::Journal;
use crate::document::index::{
    BlockNode, CellNode, Container, Flags, Index, IndexError, InsertedRow, InsertedTable,
    Paragraph, Row, Table,
};
use crate::document::names::FieldState;
use crate::document::paragraph::{ParagraphTree, Visibility};
use crate::document::relationships;
use crate::markdown::{self, Layout, Settings, Writer, Written};
use crate::xml::Space;

/// The namespace of the attributes that name a relationship, and the type of a hyperlink's
/// relationship: transitional first, then strict.
const RELATIONSHIPS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships",
    "http://purl.oclc.org/ooxml/officeDocument/relationships",
];
const HYPERLINK: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink",
];

impl Document {
    /// Writes `markdown` as the blocks to insert at `place` and adds what they need, the
    /// heading styles they take and the relationships of their links, recording it in
    /// `journal`. Their paragraphs join the index and the blocks are returned for the
    /// container; when the insertion is refused, the index is left as it was.
    pub(super) fn write_blocks(
        &mut self,
        address: &Address,
        place: &Place,
        markdown: &str,
        journal: &mut Journal,
    ) -> Result<Vec<BlockNode>, EditError> {
        let strict = usize::from(Space::WordStrict.word_uri() == Some(self.index.word));
        let (relationships_part, _) = relationships::part_of(&self.main);
        let first_link = self
            .batch_relationships(&relationships_part, journal)?
            .largest_number()
            .max(self.index.relationship_ids)
            .checked_add(1)
            .ok_or_else(|| EditError::UnusablePart {
                name: relationships_part.clone(),
                message: "its relationship ids leave none for a link".to_owned(),
            })?;
        let layout = Layout {
            strict: strict == 1,
            relative_tables: true,
        };
        // The blocks are written into a document of their own, which the index reads back.
        let (word, r) = (self.index.word, RELATIONSHIPS[strict]);
        let head = format!(r#"<w:document xmlns:w="{word}" xmlns:r="{r}"><w:body>"#);
        let written = self.write_markdown(address, markdown, &head, layout, first_link, journal)?;
        let mut wrapped = written.xml;
        if wrapped.len() == head.len() {
            return Err(EditError::EmptyMarkdown);
        }
        // Word joins tables that touch, and keeps a paragraph after a table that ends the
        // body or a cell.
        if wrapped[head.len()..].starts_with("<w:tbl") && place.table_before {
            wrapped.insert_str(head.len(), "<w:p/>");
        }
        if wrapped.ends_with("</w:tbl>") && (place.table_after || place.ends) {
            wrapped.push_str("<w:p/>");
        }
        wrapped.push_str("</w:body></w:document>");
        if !written.links.is_empty() {
            let targets: Vec<(String, String)> = (first_link..)
                .zip(&written.links)
                .map(|(number, url)| (format!("rId{number}"), markdown::encode_target(url)))
                .collect();
            self.add_relationships(
                &relationships_part,
                HYPERLINK[strict],
                &targets,
                true,
                journal,
            )?;
        }

        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message: format!("the blocks written from Markdown do not read back: {message}"),
        };
        let fragment = Index::build(wrapped.as_bytes(), &self.limits, &self.hiding)
            .map_err(|error| malformed(index_error(error)))?;

        // The blocks sit in the scope of the block they are inserted next to, and declare
        // the prefixes they use where it does not bind them.
        let bindings = self.index.bindings(place.scope);
        let bound = |prefix: &str, uri: &str| {
            bindings
                .iter()
                .any(|(bound, to)| bound == prefix && to == uri)
        };
        let mut declared: Vec<(Box<str>, Box<str>)> = Vec::new();
        if !bound("w", word) {
            declared.push(("w".into(), word.into()));
        }
        if !written.links.is_empty() && !bound("r", r) {
            declared.push(("r".into(), r.into()));
        }
        let mut builder = Builder {
            fragment: &fragment,
            wrapped: &wrapped,
            place,
            inner_scope: if declared.is_empty() {
                place.scope
            } else {
                self.index.scopes.len()
            },
            declarations: declared
                .iter()
                .map(|(prefix, uri)| format!(r#" xmlns:{prefix}="{uri}""#))
                .collect(),
            first_id: self.index.paragraphs.len(),
            first_serial: self.serials,
            paragraphs: Vec::with_capacity(fragment.paragraphs.len()),
            sources: Vec::with_capacity(fragment.paragraphs.len()),
            xml: Vec::with_capacity(fragment.paragraphs.len()),
            top: Vec::new(),
            serials: 0,
            length: 0,
        };
        let blocks = fragment
            .body
            .blocks
            .iter()
            .map(|block| builder.block(block, true))
            .collect::<Result<Vec<_>, _>>()
            .map_err(malformed)?;
        let Builder {
            mut paragraphs,
            sources,
            xml: paragraph_xml,
            top,
            serials,
            length,
            ..
        } = builder;

        // A paragraph inserted right in a cell takes what the cell's table sets about
        // hiding text, which the fragment, read outside any table, did not.
        if place.hiding.is_some() {
            for &at in &top {
                let tree =
                    ParagraphTree::parse(&paragraph_xml[at], &bindings, word).map_err(malformed)?;
                let text = tree.text(Visibility {
                    hiding: &self.hiding,
                    table: place.hiding,
                    fields: FieldState::none(),
                });
                paragraphs[at].text = text.text.into_boxed_str();
                paragraphs[at].flags = paragraphs[at]
                    .flags
                    .with_text(text.hidden, paragraphs[at].changes());
            }
        }
        if paragraphs.iter().any(|paragraph| paragraph.hidden()) {
            return Err(EditError::ChangesHiddenText {
                address: address.clone(),
            });
        }
        let main_size = self.main_size + length as u64;
        self.check_size(&self.main, main_size, self.total_size(main_size, None))?;

        let first_id = self.index.paragraphs.len();
        // The styles the blocks name join the document's list of them.
        let positions =
            (self.index.styles.adopt(&fragment.styles)).ok_or_else(|| too_many_ids(&self.main))?;
        for (id, (paragraph, source)) in (first_id..).zip(paragraphs.iter_mut().zip(sources)) {
            let position = positions[fragment.style_position(source)];
            paragraph.style = self.index.styles.compact(id, position);
        }
        self.index.paragraphs.append(&mut paragraphs);
        self.edits.extend((first_id..).zip(paragraph_xml));
        if !declared.is_empty() {
            self.index.add_scope(place.scope, declared);
        }
        self.serials += serials;
        self.main_size = main_size;
        Ok(blocks)
    }

    /// Writes `markdown` as XML in the document's styles after `head`, adding the heading
    /// styles it uses. The writer stops at the first refusal, or once the blocks pass the
    /// limit of a part.
    fn write_markdown(
        &mut self,
        address: &Address,
        markdown: &str,
        head: &str,
        layout: Layout,
        first_link: u64,
        journal: &mut Journal,
    ) -> Result<Written, EditError> {
        let limit = self.limits.max_part_bytes();
        let main = self.main.clone();
        let failure = RefCell::new(None);
        let written = {
            let mut heading = |level| {
                let style = ParagraphStyle::heading(level).expect("headings run from 1 to 6");
                match self.style_id(address, style, Some(&mut *journal)) {
                    Ok(id) => id.unwrap_or_default(),
                    Err(error) => {
                        failure.borrow_mut().get_or_insert(error);
                        String::new()
                    }
                }
            };
            let settings = Settings {
                layout,
                first_link,
                heading: &mut heading,
            };
            let mut writer = Writer::new(head, settings);
            for event in markdown::events(markdown) {
                writer.event(event);
                if failure.borrow().is_some() {
                    break;
                }
                if (writer.len() - head.len()) as u64 > limit {
                    failure.borrow_mut().get_or_insert(EditError::UnusablePart {
                        name: main,
                        message: format!(
                            "the inserted blocks alone would be more than the limit of {limit} bytes for a part"
                        ),
                    });
                    break;
                }
            }
            writer.finish()
        };
        match failure.into_inner() {
            Some(error) => Err(error),
            None => Ok(written),
        }
    }
}

/// Turns the blocks of the fragment into inserted blocks of the document.
struct Builder<'a> {
    fragment: &'a Index,
    /// The fragment's XML, wrapped in a document.
    wrapped: &'a str,
    place: &'a Place,
    /// The scope inside a block that declares prefixes: a new one, or the place's when
    /// none declares any.
    inner_scope: usize,
    /// The declarations a block written right in the place carries.
    declarations: String,
    /// The id the first paragraph takes, and the serial the first table or row.
    first_id: usize,
    first_serial: u64,
    paragraphs: Vec<Paragraph>,
    /// The paragraph of the fragment each paragraph was read as.
    sources: Vec<usize>,
    /// The XML of each paragraph.
    xml: Vec<String>,
    /// Positions in `paragraphs` of those written right in the place.
    top: Vec<usize>,
    /// Serials the tables and rows took.
    serials: u64,
    /// Bytes of the blocks as saving writes them.
    length: usize,
}

impl Builder<'_> {
    /// The inserted block for `block` of the fragment; `top` for one written right in the
    /// place rather than in a cell of an inserted table.
    fn block(&mut self, block: &BlockNode, top: bool) -> Result<BlockNode, String> {
        let at = self.place.offset;
        let scope = if top {
            self.place.scope
        } else {
            self.inner_scope
        };
        match block {
            BlockNode::Paragraph(id) => {
                let paragraph = &self.fragment.paragraphs[*id];
                let mut xml = self.wrapped[paragraph.range.clone()].to_owned();
                if top {
                    declare(&mut xml, "<w:p", &self.declarations)?;
                    self.top.push(self.paragraphs.len());
                }
                self.length += xml.len();
                self.paragraphs.push(Paragraph {
                    range: at..at,
                    scope,
                    text: paragraph.text.clone(),
                    flags: Flags::new(
                        paragraph.hidden(),
                        if top {
                            self.place.hiding
                        } else {
                            paragraph.table()
                        },
                        paragraph.changes(),
                    ),
                    fields: 0,
                    // Set once the blocks are taken, in the document's list of styles.
                    style: 0,
                });
                self.sources.push(*id);
                self.xml.push(xml);
                Ok(BlockNode::Paragraph(
                    self.first_id + self.paragraphs.len() - 1,
                ))
            }
            BlockNode::Table(table) => {
                let (Some(first), Some(last)) = (table.rows.first(), table.rows.last()) else {
                    return Err("a table holds no row".to_owned());
                };
                let mut head = self.wrapped[table.range.start..first.range.start].to_owned();
                if top {
                    declare(&mut head, "<w:tbl", &self.declarations)?;
                }
                let tail = &self.wrapped[last.range.end..table.range.end];
                self.length += head.len() + tail.len();
                let serial = self.serial();
                // What lies between two rows is written with the second.
                let mut from = first.range.start;
                let mut rows = Vec::with_capacity(table.rows.len());
                for row in &table.rows {
                    rows.push(self.row(row, from)?);
                    from = row.range.end;
                }
                Ok(BlockNode::Table(Box::new(Table {
                    range: at..at,
                    scope,
                    rows,
                    hiding: table.hiding,
                    changes: table.changes,
                    inserted: Some(Box::new(InsertedTable {
                        serial,
                        head: head.into_boxed_str(),
                        tail: tail.into(),
                    })),
                })))
            }
            BlockNode::ContentControl(_) => Err("a content control was written".to_owned()),
        }
    }
}

impl Builder<'_> {
    /// The inserted row for `row` of a table of the fragment, written from `from`.
    fn row(&mut self, row: &Row, from: usize) -> Result<Row, String> {
        let at = self.place.offset;
        let paragraphs = &self.fragment.paragraphs;
        let mut from = from;
        let mut pieces: Vec<Box<str>> = Vec::with_capacity(row.cells.len() + 1);
        let mut cells = Vec::with_capacity(row.cells.len());
        for cell in &row.cells {
            let blocks = &cell.content.blocks;
            let (Some(first), Some(last)) = (blocks.first(), blocks.last()) else {
                return Err("a cell holds no block".to_owned());
            };
            pieces.push(self.wrapped[from..first.range(paragraphs).start].into());
            from = last.range(paragraphs).end;
            let blocks = blocks
                .iter()
                .map(|block| self.block(block, false))
                .collect::<Result<_, _>>()?;
            cells.push(CellNode {
                content: Container { blocks },
                grid: cell.grid,
                markup: cell.markup,
                continues: cell.continues,
            });
        }
        pieces.push(self.wrapped[from..row.range.end].into());
        self.length += pieces.iter().map(|piece| piece.len()).sum::<usize>();
        // The rows sit in the table, inside the declarations it carries.
        Ok(Row {
            range: at..at,
            scope: self.inner_scope,
            wrapped: row.wrapped,
            header: row.header,
            changes: row.changes,
            inserted: Some(Box::new(InsertedRow {
                serial: self.serial(),
                after: None,
                pieces: pieces.into_boxed_slice(),
            })),
            cells,
        })
    }

    /// The serial the next inserted table or row takes.
    fn serial(&mut self) -> u64 {
        self.serials += 1;
        self.first_serial + self.serials - 1
    }
}

/// Puts `declarations` into the start tag at the start of `xml`, whose name `start` holds.
fn declare(xml: &mut String, start: &str, declarations: &str) -> Result<(), String> {
    if !xml.starts_with(start) {
        return Err(format!("a block does not start with {start}"));
    }
    xml.insert_str(start.len(), declarations);
    Ok(())
}

fn index_error(error: IndexError) -> String {
    match error {
        IndexError::Xml(error) => error.to_string(),
        IndexError::Io(error) => error.to_string(),
        IndexError::NotWordDocument => "they are not in a document's body".to_owned(),
        IndexError::TooManyStyleIds { .. } => {
            "they name more distinct style ids than docxee numbers".to_owned()
        }
        IndexError::BlockInsideChange { element } => {
            format!("they hold a w:{element} inside a tracked change between blocks")
        }
    }
}
