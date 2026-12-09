//! A row inserted before or after a row of its table: where it goes, the row written from
//! its template and read back by the index's own pass, and what a refused batch takes out.

use std::borrow::Cow;
use std::io::{self, BufReader, Read};
use std::ops::Range;

use super::copy::Shape;
use super::merge::{self, Tops};
use super::scope::{Pins, Place, Refused, Scope};
use super::template::{self, Asked, Template};
use crate::document::Document;
use crate::document::address::{Address, Step};
use crate::document::block_style::{StyleIds, too_many_ids};
use crate::document::edit::{self, Journal, Overwritten};
use crate::document::index::{
    BlockNode, CellNode, Container, Flags, Index, IndexError, InsertedRow, Paragraph, Row, RowKey,
};
use crate::document::inserted::{Fresh, Position};
use crate::{Boundary, EditError};

impl Document {
    /// Inserts a row as [`Document::insert_row`] does, recording in `journal` what the
    /// insertion added. Rows that earlier edits of the same batch inserted after the same
    /// row keep their place before the new one.
    pub(in crate::document) fn insert_row_recorded(
        &mut self,
        address: &Address,
        position: Position,
        journal: &mut Journal,
    ) -> Result<Address, EditError> {
        self.refuse_while_tracking()?;
        let Some((table, template)) = self.row_of(address) else {
            return Err(if self.has_block(address) {
                EditError::NotARow {
                    address: address.clone(),
                }
            } else {
                EditError::NoSuchBlock {
                    address: address.clone(),
                }
            });
        };
        let place = self.row_place(
            address,
            &table,
            template,
            position,
            Fresh::of(self, journal),
        )?;
        let mut written = self.new_row(address, &table, template, &place)?;
        let main_size = self.main_size + written.length as u64;
        // The styles the new paragraphs name join the document's list of them.
        let positions =
            (self.index.styles.adopt(&written.styles)).ok_or_else(|| too_many_ids(&self.main))?;

        let record = RowInsertion {
            table: table.clone(),
            index: place.index,
            paragraphs: self.index.paragraphs.len(),
            scopes: self.index.scopes.len(),
            serials: self.serials,
            point: (place.point && self.inserted.insert(place.offset)).then_some(place.offset),
            main_size: self.main_size,
            tops: place.tops,
        };
        let first_id = self.index.paragraphs.len();
        for (id, (paragraph, &source)) in
            (first_id..).zip(written.paragraphs.iter_mut().zip(&written.sources))
        {
            paragraph.style = self.index.styles.compact(id, positions[source]);
        }
        grow(&mut self.index.paragraphs, written.paragraphs.len());
        self.index.paragraphs.extend(written.paragraphs);
        self.edits.extend((first_id..).zip(written.xml));
        if !written.declared.is_empty() {
            self.index.add_scope(written.row.scope, written.declared);
        }
        self.serials += 1;
        self.main_size = main_size;
        let rows = &mut self
            .index
            .body
            .table_mut(table.steps())
            .expect("the row was found in this table")
            .rows;
        for &(row, cell) in &record.tops {
            rows[row].cells[cell].grid.extend_down();
        }
        grow(rows, 1);
        rows.insert(place.index, written.row);
        journal.push(Overwritten::RowInserted(record));
        Ok(table.child(Step::Row(place.index + 1)))
    }

    /// Where a row inserted next to row `template` of the table at `table` goes, and how
    /// it is merged.
    fn row_place(
        &self,
        address: &Address,
        table: &Address,
        template: usize,
        position: Position,
        fresh: Fresh,
    ) -> Result<RowPlace, EditError> {
        let table = self
            .index
            .body
            .table(table.steps())
            .expect("the row was found in this table");
        let rows = &table.rows;
        let row = &rows[template];
        if row.wrapped {
            return Err(EditError::WrappedRow {
                address: address.clone(),
            });
        }
        let after = (position == Position::After).then(|| RowKey::of(row));
        // An inserted table is written whole, its rows with it, and an inserted row where
        // it stands. Next to an original row, the new one is written where that row starts
        // or ends, whatever was inserted next to it before.
        let (offset, point) = if table.inserted.is_some() {
            (table.range.start, false)
        } else if after.is_some() && row.inserted.is_none() {
            (row.range.end, true)
        } else {
            (row.range.start, true)
        };
        let index = if after.is_some() {
            // What the batch inserted after the same row stays before the new one, in the
            // batch's order. Anything else stays after it: what the batch inserted before
            // the next row, and after another row it deleted since, which stood after this
            // one and still does.
            template
                + 1
                + rows[template + 1..]
                    .iter()
                    .take_while(|row| {
                        fresh.holds_row(row)
                            && row
                                .inserted
                                .as_ref()
                                .is_some_and(|inserted| inserted.after == after)
                    })
                    .count()
        } else {
            template
        };
        if !self.index.fields_at(offset).is_empty() {
            return Err(EditError::InsideBoundary {
                address: address.clone(),
                boundary: Boundary::Field,
            });
        }
        let columns: Vec<usize> = row.cells.iter().map(|cell| cell.grid.column()).collect();
        let (joined, tops) =
            merge::inserted(rows, index, &columns).ok_or_else(|| EditError::VerticalMerge {
                address: address.clone(),
            })?;
        Ok(RowPlace {
            index,
            offset,
            point,
            after,
            header: row.header && merge::keeps_header(rows, index),
            joined,
            tops,
        })
    }

    /// The row to insert at `place`, written from row `template` of the table at `table`
    /// and read back by the index, once the part it would make is known to stay within
    /// the document's limits.
    fn new_row(
        &mut self,
        address: &Address,
        table: &Address,
        template: usize,
        place: &RowPlace,
    ) -> Result<Written, EditError> {
        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message,
        };
        let refused = |refused: Refused| match refused {
            Refused::Row(message) => malformed(message),
            Refused::Limits(message) => EditError::UnusablePart {
                name: self.main.clone(),
                message,
            },
        };
        let table = self
            .index
            .body
            .table(table.steps())
            .expect("the row was found in this table");
        let row = &table.rows[template];
        if row.cells.is_empty() {
            return Err(malformed("the row has no cell to copy".to_owned()));
        }
        let bindings = self.index.bindings(row.scope);
        let bindings = Place::new(&bindings);
        // The first paragraph of each cell of an original row: read from the row's bytes,
        // or copied from the XML an edit wrote, once the row's own copies are made, with
        // what the row's bytes hold around it. An inserted row is read whole from the XML
        // saving writes for it.
        let mut asked = Vec::new();
        let mut edited = Vec::new();
        if row.inserted.is_none() {
            asked.reserve_exact(row.cells.len());
            for cell in &row.cells {
                let first = cell.content.blocks.iter().find_map(|block| match block {
                    BlockNode::Paragraph(id) => Some(*id),
                    _ => None,
                });
                asked.push(match first {
                    Some(id) => {
                        let at = self.index.paragraphs[id].range.start - row.range.start;
                        if self.edits.contains_key(&id) {
                            edited.push(id);
                            Asked::Edited(at)
                        } else {
                            Asked::Properties(at)
                        }
                    }
                    None => Asked::Nothing,
                });
            }
        }
        // An original row's bytes never change: a run of copies of it streams the part
        // once.
        let mut read = None;
        let template = match &self.row_template {
            Some(cache)
                if row.inserted.is_none()
                    && cache.start == row.range.start
                    && cache.asked == asked =>
            {
                &cache.template
            }
            _ => &*read.insert(
                self.read_template(row, &bindings, &asked)
                    .map_err(refused)?,
            ),
        };
        if template.cells.len() != row.cells.len() {
            return Err(malformed(
                "the row's cells read differently from its bytes".to_owned(),
            ));
        }
        let mut scope = Cow::Borrowed(&template.scope);
        let edited = edited
            .into_iter()
            .zip(&template.edited)
            .map(|(id, around)| {
                let scope_id = self.index.paragraphs[id].scope;
                // The bindings declared in the cell go last, as the copy of a property
                // read from the row's bytes counts them.
                let inside = self
                    .index
                    .declared_inside(scope_id, row.scope, around.row_scopes)
                    .ok_or_else(|| {
                        malformed("an edited paragraph is not in its row's scope".to_owned())
                    })?;
                let (mut in_scope, declared): (Vec<_>, Vec<_>) = self
                    .index
                    .bindings(scope_id)
                    .into_iter()
                    .partition(|(prefix, _)| !inside.contains(prefix.as_str()));
                let outside = in_scope.len();
                in_scope.extend(declared);
                let properties = template::paragraph(
                    &self.edits[&id],
                    &self.limits,
                    (&in_scope, outside),
                    &bindings,
                    scope.to_mut(),
                    around.compatibility,
                )
                .map_err(refused)?;
                Ok((around.cell, properties))
            })
            .collect::<Result<Vec<_>, EditError>>()?;
        let pins = &scope.pins;
        let declared: Vec<(Box<str>, Box<str>)> = pins
            .declared(&bindings)
            .map(|(prefix, uri)| (prefix.into(), uri.into()))
            .collect();
        let (mut wrapped, close) = wrapper(self.index.word, &bindings, pins);
        let start = wrapped.len();
        let shape = Shape {
            place: &bindings,
            pins,
            header: place.header,
            joined: &place.joined,
        };
        wrapped.reserve_exact(shape.room(template, &edited) + close.len());
        shape.write(template, &edited, &mut wrapped);
        let end = wrapped.len();
        let main_size = self.main_size + (end - start) as u64;
        self.check_size(&self.main, main_size, self.total_size(main_size, None))?;
        wrapped.push_str(&close);
        let written = self
            .read_back(
                &wrapped,
                start..end,
                bindings.bindings(),
                Back {
                    template: row,
                    hiding: table.hiding,
                    place,
                    declared,
                },
            )
            .map_err(|message| malformed(format!("the new row does not read back: {message}")))?;
        // Kept only once a copy of it was made.
        if let Some(template) = read
            && row.inserted.is_none()
        {
            self.row_template = Some(TemplateCache {
                start: row.range.start,
                asked,
                template,
            });
        }
        Ok(written)
    }

    /// The template of a new row, read from `row` with `place` in scope: an original row's
    /// bytes, where `asked` tells what is read of each cell's first paragraph, or the XML
    /// saving writes for an inserted row, with every cell's first paragraph as it is now.
    fn read_template(
        &self,
        row: &Row,
        place: &Place<'_>,
        asked: &[Asked],
    ) -> Result<Template, Refused> {
        let scope = |bytes| Scope::new(self.index.word, place, self.limits.max_attributes(), bytes);
        if row.inserted.is_some() {
            let (bytes, first) = self
                .inserted_row_xml(row)
                .map_err(|error| Refused::Row(error.to_string()))?;
            let scope = scope(bytes.len());
            return template::read(bytes.as_slice(), &self.limits, place, scope, &first);
        }
        let range = row.range.clone();
        let scope = scope(range.len());
        self.package
            .stream_part(&self.main, |input| {
                edit::skip(input, range.start as u64)?;
                let bytes = BufReader::new(input.take(range.len() as u64));
                Ok(template::read(bytes, &self.limits, place, scope, asked))
            })
            .map_err(|error| Refused::Row(error.to_string()))?
    }

    /// The XML saving writes for an inserted row, and the offset in it where each cell's
    /// first paragraph starts.
    fn inserted_row_xml(&self, row: &Row) -> io::Result<(Vec<u8>, Vec<Asked>)> {
        let pieces = row.inserted.as_ref().map_or(&[][..], |row| &row.pieces);
        if pieces.len() != row.cells.len() + 1 {
            return Err(io::Error::other("an inserted row has no XML for its cells"));
        }
        let mut bytes = Vec::with_capacity(self.row_length(row));
        let mut first = Vec::with_capacity(row.cells.len());
        for (cell, piece) in row.cells.iter().zip(pieces) {
            bytes.extend_from_slice(piece.as_bytes());
            let mut at = Asked::Nothing;
            for block in &cell.content.blocks {
                if at == Asked::Nothing && matches!(block, BlockNode::Paragraph(_)) {
                    at = Asked::Properties(bytes.len());
                }
                self.write_block(block, &mut bytes)?;
            }
            first.push(at);
        }
        bytes.extend_from_slice(pieces[row.cells.len()].as_bytes());
        Ok((bytes, first))
    }

    /// Reads the new row at `range` of `wrapped`, where [`wrapper`] puts it, back as the
    /// index reads a row of a table with the bindings of its place in scope, and checks
    /// that its cells sit on the grid where the template's do.
    fn read_back(
        &self,
        wrapped: &str,
        range: Range<usize>,
        place_bindings: &[(String, String)],
        back: Back<'_>,
    ) -> Result<Written, String> {
        let Back {
            template,
            hiding,
            place,
            declared,
        } = back;
        let mut fragment = Index::build_within(
            wrapped.as_bytes(),
            &self.limits,
            &self.hiding,
            place_bindings,
        )
        .map_err(index_error)?;
        let Some(BlockNode::Table(table)) = fragment.body.blocks.first() else {
            return Err("it is not read as a table's row".to_owned());
        };
        let [row] = table.rows.as_slice() else {
            return Err("it is not read as one row".to_owned());
        };
        if row.range != range || row.cells.len() != template.cells.len() {
            return Err("it is not read as the row written".to_owned());
        }
        if row.header != place.header {
            return Err("it repeats as a header where it should not, or the reverse".to_owned());
        }
        // The row's paragraphs are in the scope its `w:tr` declares, added to the index
        // with the row.
        let scope = if declared.is_empty() {
            template.scope
        } else {
            self.index.scopes.len()
        };
        let at = place.offset;
        let first_id = self.index.paragraphs.len();
        let mut written = Written {
            row: Row::default(),
            paragraphs: Vec::with_capacity(row.cells.len()),
            sources: Vec::with_capacity(row.cells.len()),
            styles: StyleIds::default(),
            xml: Vec::with_capacity(row.cells.len()),
            declared,
            length: 0,
        };
        let mut pieces: Vec<Box<str>> = Vec::with_capacity(row.cells.len() + 1);
        let mut from = range.start;
        let mut cells = Vec::with_capacity(row.cells.len());
        for ((cell, model), &joined) in row.cells.iter().zip(&template.cells).zip(&place.joined) {
            let [BlockNode::Paragraph(id)] = cell.content.blocks.as_slice() else {
                return Err("a cell does not hold one paragraph".to_owned());
            };
            let paragraph = &fragment.paragraphs[*id];
            if !paragraph.text.is_empty() || paragraph.hidden() {
                return Err("a cell's paragraph is not empty".to_owned());
            }
            if cell.grid.column() != model.grid.column()
                || cell.grid.column_span() != model.grid.column_span()
                || cell.grid.row_span() != 1
                || cell.continues != joined
            {
                return Err("a cell does not sit on the grid where its template does".to_owned());
            }
            pieces.push(wrapped[from..paragraph.range.start].into());
            from = paragraph.range.end;
            written
                .xml
                .push(wrapped[paragraph.range.clone()].to_owned());
            written.paragraphs.push(Paragraph {
                range: at..at,
                scope,
                text: Box::default(),
                flags: Flags::new(false, hiding, paragraph.changes()),
                fields: 0,
                style: 0,
            });
            written.sources.push(fragment.style_position(*id));
            cells.push(CellNode {
                content: Container {
                    blocks: vec![BlockNode::Paragraph(first_id + cells.len())],
                },
                grid: if joined {
                    cell.grid.joined()
                } else {
                    cell.grid
                },
                markup: cell.markup,
                continues: joined,
            });
        }
        pieces.push(wrapped[from..range.end].into());
        written.length = pieces.iter().map(|piece| piece.len()).sum::<usize>()
            + written.xml.iter().map(String::len).sum::<usize>();
        written.row = Row {
            range: at..at,
            scope: template.scope,
            wrapped: false,
            header: row.header,
            changes: row.changes,
            inserted: Some(Box::new(InsertedRow {
                serial: self.serials,
                after: place.after,
                pieces: pieces.into_boxed_slice(),
            })),
            cells,
        };
        written.styles = std::mem::take(&mut fragment.styles);
        Ok(written)
    }

    /// Takes out a row an insertion added, and what came with it: its paragraphs, the
    /// scope it declared, the insertion point and the rows it added to merges.
    pub(in crate::document) fn uninsert_row(&mut self, inserted: RowInsertion) {
        let RowInsertion {
            table,
            index,
            paragraphs,
            scopes,
            serials,
            point,
            main_size,
            tops,
        } = inserted;
        let rows = &mut self
            .index
            .body
            .table_mut(table.steps())
            .expect("undone latest first, an insertion finds its table as it left it")
            .rows;
        rows.remove(index);
        for (row, cell) in tops {
            rows[row].cells[cell].grid.shrink();
        }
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

/// Where a new row goes and how it is merged.
struct RowPlace {
    /// The position the row takes among the table's rows.
    index: usize,
    /// The offset of the original main part where it is written.
    offset: usize,
    /// Whether the offset is an insertion point of its own, rather than an inserted
    /// table's.
    point: bool,
    /// The row it goes after, its template, or `None` when it goes before it.
    after: Option<RowKey>,
    /// Whether it keeps its template's `w:tblHeader`.
    header: bool,
    /// Whether each of its cells continues the cell above it.
    joined: Vec<bool>,
    /// The cells at the top of the merges it continues.
    tops: Tops,
}

/// A new row as the index read it back.
struct Written {
    row: Row,
    /// Its paragraphs, which join the index's, and their XML.
    paragraphs: Vec<Paragraph>,
    xml: Vec<String>,
    /// The style ids its paragraphs name, as its reading back numbers them, and the
    /// position there of each paragraph's, which become the document's when it is
    /// inserted.
    styles: StyleIds,
    sources: Vec<usize>,
    /// The declarations of its `w:tr`, which its cells' paragraphs are inside.
    declared: Vec<(Box<str>, Box<str>)>,
    /// Bytes of the row as saving writes it.
    length: usize,
}

/// What a new row is read back against: the row it was copied from and its table's hiding,
/// where it goes, and what its `w:tr` declares.
struct Back<'a> {
    template: &'a Row,
    hiding: Option<bool>,
    place: &'a RowPlace,
    declared: Vec<(Box<str>, Box<str>)>,
}

/// The template last read from the bytes of an original row, kept for the next copy of
/// the same row.
pub(in crate::document) struct TemplateCache {
    /// Where the row starts in the original part.
    start: usize,
    /// What was read of each cell's first paragraph; a paragraph edited since is read
    /// from its edit instead.
    asked: Vec<Asked>,
    template: Template,
}

/// What a row insertion added, kept so that a refused batch can take it out.
pub(in crate::document) struct RowInsertion {
    /// The table the row went into.
    table: Address,
    /// The row's position among the table's rows.
    index: usize,
    /// How many paragraphs and scopes the index had before, and the next serial.
    paragraphs: usize,
    scopes: usize,
    serials: u64,
    /// The insertion point, when the insertion added it.
    point: Option<usize>,
    /// The size of the main part before.
    main_size: u64,
    /// The cells at the top of the merges the row continues.
    tops: Tops,
}

impl RowInsertion {
    /// What the batch had inserted before this row.
    pub(in crate::document) fn fresh(&self) -> Fresh {
        Fresh {
            paragraphs: self.paragraphs,
            serials: self.serials,
        }
    }
}

/// The document a new row is read back in, as the XML before the row and after it: a
/// table in a body whose prefix neither the place nor the row binds. The bindings of the
/// place are given to the reader as in scope rather than declared here, so that however
/// many there are, they do not count against the limit on the wrapper's attributes.
fn wrapper(word: &str, place: &Place<'_>, pins: &Pins) -> (String, String) {
    let outer = (0u32..)
        .map(|number| format!("docxee{number}"))
        .find(|prefix| !place.binds(prefix) && !pins.holds(prefix))
        .expect("some prefix is unused");
    let before = format!(r#"<{outer}:document xmlns:{outer}="{word}"><{outer}:body><{outer}:tbl>"#);
    let after = format!("</{outer}:tbl><{outer}:p/></{outer}:body></{outer}:document>");
    (before, after)
}

fn index_error(error: IndexError) -> String {
    match error {
        IndexError::Xml(error) => error.to_string(),
        IndexError::Io(error) => error.to_string(),
        IndexError::NotWordDocument => "it is not in a document's body".to_owned(),
        IndexError::TooManyStyleIds { .. } => {
            "it names more distinct style ids than docxee numbers".to_owned()
        }
        IndexError::BlockInsideChange { element } => {
            format!("it holds a w:{element} inside a tracked change between blocks")
        }
    }
}

/// Makes room for `additional` more items in a vector the index holds shrunk to fit: an
/// eighth more than it holds rather than as much again, so that one new row in a long
/// document or table does not keep room for a second one. Room is still made for many
/// items at once, so a batch of rows costs each row a constant share of the copying.
fn grow<T>(items: &mut Vec<T>, additional: usize) {
    if items.capacity() - items.len() < additional {
        items.reserve_exact(additional.max(items.len() / 8));
    }
}
