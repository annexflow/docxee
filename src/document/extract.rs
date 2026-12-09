//! The text of a document read in one streaming pass, for search indexes and language
//! models: paragraphs as [`Document::text`](super::Document::text) reads them, tables as
//! Markdown rows, written as the main part streams past, without an index, an outline or
//! a tree.
//!
//! The pass follows the index's rules: the block structure comes from the same
//! classification, and every paragraph is read by the index's own [`ParagraphReader`], so
//! hidden text, field codes and deleted text are left out the same way. Only what the
//! index keeps for editing (byte ranges, namespace scopes, the outline) is not built.

mod lines;

use std::io::{self, BufRead, BufReader, Write};

use quick_xml::events::Event;

use self::lines::Lines;
use super::grid::Property;
use super::index::{
    Completes, Context, IndexError, Name, ParagraphReader, Role, classify, foreign, outside_root,
};
use super::names::{FieldStates, OpenFields};
use super::styles::Hiding;
use super::{MAIN_BUFFER, check_length, corrupt_part, index_failure, main_part_name, read_hiding};
use crate::error::ExtractError;
use crate::package::Directory;
use crate::xml::{ScanError, Scanner, Space, skip_byte_order_mark};
use crate::{Limits, OpenError, XmlError};

/// What [`extract_text`] found besides the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extracted {
    hidden_text: bool,
}

impl Extracted {
    /// Whether the document holds text that Word does not show, which the text leaves out:
    /// hidden text and the code of fields, as
    /// [`Document::has_hidden_text`](super::Document::has_hidden_text) tells of the same
    /// document, and the text of a cell that continues a vertical merge, which Word covers
    /// with the cell above. A program that reads for someone else can warn that person.
    pub fn has_hidden_text(&self) -> bool {
        self.hidden_text
    }
}

/// Writes the text of the DOCX file in `archive` to `out`, reading its main part once,
/// straight from the decompressor, without opening a [`Document`](super::Document).
///
/// The package is checked within `limits` as [`Document::open_with_limits`] checks it and
/// refused with the same [`OpenError`]: part sizes and counts against the archive
/// directory, the main part found through the package relationships, its styles read for
/// what they hide, DTDs, nesting depth and attributes refused as the scan meets them.
/// `archive` is borrowed, not copied, and the main part is read through a fixed buffer,
/// so memory does not grow with the length of the document. It grows, as opening's does,
/// with:
///
/// - **the styles that say something about hiding**, not how many styles there are: while
///   the styles part is read, each style that sets `w:vanish` or names a base costs its
///   id and the id of the base it names, each about twenty bytes besides its length, and
///   for the whole pass each style that hides or shows otherwise than an id naming no
///   style costs its id and about seventeen bytes. A style that sets nothing and names no
///   base costs nothing, unless the default style of its kind sets something: then every
///   such style of that kind answers otherwise and is held for the whole pass, and the
///   styles part is read a second time, up to the last of them;
/// - **the relationships part of the main part**, about its decompressed size, as it is
///   read whole;
/// - **the largest XML event of the main part**, about twice its size, as the scanner
///   reads a tag with its attributes, a comment or the text between two tags whole;
/// - **the longest paragraph**, whose text is held besides;
/// - the depth of nesting, which the limits bound, and the complex fields open at once, a
///   byte each.
///
/// The text is the document's body:
///
/// - **A paragraph outside tables is a line**, as [`Document::text`] reads it: the text of
///   its `w:t` elements, `w:tab` as a tab, `w:br` and `w:cr` as a line feed,
///   `w:noBreakHyphen` as U+2011, without hidden text, field codes, tracked deletions or
///   text boxes. Lines are separated by a line feed, and the text does not end with one,
///   so a document without tables reads exactly as [`Document::text`] reads it.
/// - **A table is a Markdown table**, with a blank line before and after it: one line
///   `| a | b |` per row, and after the first row the delimiter row `|---|---|`. A cell's
///   paragraphs are joined with `<br>`, a line break in them (a line feed, a carriage
///   return or the two together) is written `<br>` and a `|` is escaped as `\|`.
///   Cells stay in the grid columns [`Block::grid`] gives, their properties read as the
///   index reads them: an empty cell stands for each column before a cell that no cell
///   fills, the row's `w:gridBefore` or the columns past the first that the cell before
///   spans (`w:gridSpan`). The end of a row is not padded, as Markdown readers pad short
///   rows, except the first, which is as wide as the table's `w:tblGrid` or, without
///   one, as the row with its `w:gridAfter` and last span, since a reader drops the cells
///   of a later row past the first row's width. A row writes at
///   most 63 empty cells, the width of Word's widest table, so that a few bytes of markup
///   cannot write a row of any length.
/// - **A cell that continues a vertical merge** (`w:vMerge`) below a cell of the row
///   above that starts at the same grid column is written empty, as Word covers it with
///   the cell above; its text is left out and counted as hidden. One with no such cell
///   above is a cell of its own, within the first 128 grid columns, which is as far as
///   the row above is remembered; past them, a continuation is taken to be covered, so
///   it is written empty and its text left out and counted as hidden.
/// - **A table nested in a cell is written into that cell**: each of its rows is a line
///   of the cell, its cells separated by `\|`.
///
/// The text is at most seven times as long as the main part; ADR 0009 counts what each
/// piece of markup can write. `out` receives many small writes, a cell's separators and
/// text apart, and is flushed at the end, so a file or a socket is best wrapped in a
/// [`BufWriter`](std::io::BufWriter). When an error is returned, `out` may already hold
/// the beginning of the text: some refusals, such as a part that decompresses to another
/// size than declared, come only at its end.
///
/// ```
/// # fn run(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
/// let mut text = Vec::new();
/// let extracted = docxee::extract_text(bytes, &docxee::Limits::default(), &mut text)?;
/// if extracted.has_hidden_text() {
///     eprintln!("the document holds text that Word does not show");
/// }
/// # Ok(()) }
/// ```
///
/// [`Document::open_with_limits`]: super::Document::open_with_limits
/// [`Document::text`]: super::Document::text
/// [`Block::grid`]: super::Block::grid
pub fn extract_text(
    archive: &[u8],
    limits: &Limits,
    mut out: impl Write,
) -> Result<Extracted, ExtractError> {
    let directory = Directory::read(archive, limits)?;
    let archive = directory.over(archive);
    let main = main_part_name(archive, limits)?;
    let (hiding, _) = read_hiding(archive, &main, limits)?;
    let (length, extracted) = archive
        .stream_part(&main, |input| {
            let input = BufReader::with_capacity(MAIN_BUFFER, input);
            Ok(Pass::run(input, limits, &hiding, &mut out))
        })
        .map_err(|error| corrupt_part(&main, error))?
        .map_err(|failure| match failure {
            Failure::Read(error) => ExtractError::Open(index_failure(archive, &main, error)),
            Failure::Write(error) => ExtractError::Write(error),
        })?;
    check_length(archive, &main, length)?;
    out.flush().map_err(ExtractError::Write)?;
    Ok(extracted)
}

/// Appends the text of the DOCX file in `archive` to `text`, as [`extract_text`] writes
/// it. When the document is refused, `text` is left as it was.
///
/// The text grows in `text`'s own buffer, so a caller that extracts many documents can
/// clear one string and reuse it.
///
/// ```
/// # fn run(bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
/// let mut text = String::new();
/// docxee::extract_text_to_string(bytes, &docxee::Limits::default(), &mut text)?;
/// for line in text.lines() {
///     println!("{line}");
/// }
/// # Ok(()) }
/// ```
pub fn extract_text_to_string(
    archive: &[u8],
    limits: &Limits,
    text: &mut String,
) -> Result<Extracted, OpenError> {
    let mut bytes = std::mem::take(text).into_bytes();
    let length = bytes.len();
    let result = extract_text(archive, limits, &mut bytes);
    if result.is_err() {
        bytes.truncate(length);
    }
    *text = String::from_utf8(bytes).expect("the pass writes whole strings");
    match result {
        Ok(extracted) => Ok(extracted),
        Err(ExtractError::Open(error)) => Err(error),
        Err(ExtractError::Write(error)) => unreachable!("writing to a vector failed: {error}"),
    }
}

/// Why the pass stopped.
enum Failure {
    /// The main part is refused, as opening refuses it.
    Read(IndexError),
    /// `out` refused the text.
    Write(io::Error),
}

impl From<ScanError> for Failure {
    fn from(error: ScanError) -> Self {
        Self::Read(error.into())
    }
}

impl From<IndexError> for Failure {
    fn from(error: IndexError) -> Self {
        Self::Read(error)
    }
}

/// One pass over the main part, writing its text as it is read.
struct Pass<'a, R> {
    /// Length of a byte order mark the scanner does not see.
    offset: u64,
    scanner: Scanner<R>,
    hiding: &'a Hiding,
    lines: Lines<'a>,
    /// Open elements, innermost last.
    frames: Vec<Frame>,
    /// Namespace of the root element, once it is seen.
    word: Option<Space>,
    /// Whether the body has been read: a later `w:body` is not part of the document, as
    /// the index reads it.
    body_read: bool,
    /// What the style of each open table sets about hiding text, innermost last.
    styles: Vec<Option<bool>>,
    /// Complex fields open at this point, which a paragraph hands on to the next. None
    /// is stored: each open field costs a byte.
    fields: OpenFields<FieldStates>,
    /// Text and open elements of the paragraph being read, reused between paragraphs.
    text: String,
    roles: Vec<Role>,
    /// Whether a paragraph had hidden text.
    hidden: bool,
}

struct Frame {
    context: Context,
    completes: Completes,
    /// Whose properties the element's children are.
    properties: Properties,
}

/// Properties whose children the pass reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Properties {
    None,
    /// The first `w:tcPr` of a cell, before its first block.
    Cell,
    /// The first `w:trPr` of a row, before its first cell.
    Row,
    /// `w:tblGrid` of a table.
    Grid,
}

/// What the pass needs from a start or empty tag, owned so that the scanner's buffer is
/// free for the next event.
struct Opened {
    space: Space,
    name: Name,
    empty: bool,
    value: Value,
}

/// What the pass reads from an element's `w:val`, read while the attribute is still
/// borrowed from the scanner's buffer, so that a long value is never copied.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Value {
    /// The element is not one whose value the pass reads.
    Unread,
    /// What the style a `w:tblStyle` names sets about hiding text.
    TableStyle(Option<bool>),
    /// What a property of a row or cell says, read as the index reads it.
    Property(Property),
}

impl<'a, R: BufRead> Pass<'a, R> {
    /// Writes the text of the main part read from `input` to `out`, and returns the
    /// length of the part, byte order mark included, with what was found besides the
    /// text.
    fn run(
        mut input: R,
        limits: &Limits,
        hiding: &'a Hiding,
        out: &'a mut dyn Write,
    ) -> Result<(u64, Extracted), Failure> {
        let offset = skip_byte_order_mark(&mut input)?;
        let mut pass = Self {
            offset,
            scanner: Scanner::new(input, limits),
            hiding,
            lines: Lines::new(out),
            frames: Vec::new(),
            word: None,
            body_read: false,
            styles: Vec::new(),
            fields: OpenFields::new(),
            text: String::new(),
            roles: Vec::new(),
            hidden: false,
        };
        pass.read()?;
        if !pass.body_read || pass.word.is_none() {
            return Err(IndexError::NotWordDocument.into());
        }
        let length = pass.offset + pass.scanner.position();
        Ok((
            length,
            Extracted {
                hidden_text: pass.hidden,
            },
        ))
    }

    /// Reads the part to its end.
    fn read(&mut self) -> Result<(), Failure> {
        loop {
            let opened = {
                let scanned = self.scanner.next()?;
                match scanned.event {
                    Event::Start(ref element) | Event::Empty(ref element) => {
                        let local = element.local_name();
                        let name = Name::of(local.as_ref());
                        let value = || scanned.namespaces.attribute(element, scanned.space, "val");
                        let value = match name {
                            Name::TblStyle => {
                                Value::TableStyle(self.hiding.table_style(value().as_deref()))
                            }
                            Name::GridBefore | Name::GridAfter | Name::GridSpan | Name::VMerge => {
                                Property::read(local.as_ref(), value())
                                    .map_or(Value::Unread, Value::Property)
                            }
                            _ => Value::Unread,
                        };
                        Opened {
                            space: scanned.space,
                            name,
                            empty: matches!(scanned.event, Event::Empty(_)),
                            value,
                        }
                    }
                    Event::End(_) => {
                        self.close()?;
                        continue;
                    }
                    Event::Eof => return Ok(()),
                    Event::Text(ref text)
                        if self.frames.is_empty() && !text.trim_ascii().is_empty() =>
                    {
                        return Err(outside_root().into());
                    }
                    Event::CData(_) | Event::GeneralRef(_) if self.frames.is_empty() => {
                        return Err(outside_root().into());
                    }
                    _ => continue,
                }
            };
            self.open(opened)?;
        }
    }

    fn open(&mut self, opened: Opened) -> Result<(), Failure> {
        let Some(parent) = self.frames.last() else {
            if self.word.is_some() {
                return Err(IndexError::Xml(XmlError::Malformed {
                    message: "more than one root element".to_owned(),
                })
                .into());
            }
            if opened.space.word_uri().is_none() || opened.name != Name::Document {
                return Err(IndexError::NotWordDocument.into());
            }
            self.word = Some(opened.space);
            return self.push(
                Context::Document,
                Completes::Nothing,
                Properties::None,
                opened.empty,
            );
        };
        let (context, completes, properties) =
            (parent.context, parent.completes, parent.properties);
        let word = self.word == Some(opened.space);
        if context == Context::Container && word && opened.name == Name::P {
            return self.paragraph(opened.empty);
        }
        if !word {
            return self.push(
                foreign(context),
                Completes::Nothing,
                Properties::None,
                opened.empty,
            );
        }
        if context == Context::TableProperties
            && let Value::TableStyle(hides) = opened.value
            && let Some(style) = self.styles.last_mut()
        {
            *style = hides;
        }
        match (properties, opened.name, opened.value) {
            (Properties::Grid, Name::GridCol, _) => self.lines.grid_column(),
            (
                Properties::Row,
                _,
                Value::Property(property @ (Property::GridBefore(_) | Property::GridAfter(_))),
            )
            | (
                Properties::Cell,
                _,
                Value::Property(property @ (Property::GridSpan(_) | Property::VerticalMerge(_))),
            ) => self.lines.set(property),
            _ => {}
        }
        // The same properties count as for the index: the first `w:trPr` of a row before
        // its first cell, and the first `w:tcPr` of a cell before its first block.
        let properties = match opened.name {
            Name::TrPr if completes == Completes::Row && self.lines.reads_row_properties() => {
                Properties::Row
            }
            Name::TcPr if completes == Completes::Cell && self.lines.reads_cell_properties() => {
                Properties::Cell
            }
            Name::TblGrid if completes == Completes::Table => Properties::Grid,
            _ => Properties::None,
        };
        let (context, completes) = classify(context, opened.name, self.body_read)?;
        self.push(context, completes, properties, opened.empty)
    }

    /// Reads a paragraph whose start tag was just read, up to its end tag, and writes it.
    fn paragraph(&mut self, empty: bool) -> Result<(), Failure> {
        if empty {
            self.text.clear();
        } else {
            let table = self.styles.last().copied().flatten();
            let mut reader = ParagraphReader::new(
                self.word,
                self.hiding,
                &mut self.text,
                &mut self.roles,
                &mut self.fields,
                table,
            );
            // New pictures are not numbered here, so their ids do not matter.
            let mut drawing_ids = 0;
            self.hidden |= reader.read(&mut self.scanner, &mut drawing_ids)?;
        }
        self.hidden |= !self.text.is_empty() && self.lines.leaves_out();
        self.lines.paragraph(&self.text).map_err(Failure::Write)
    }

    fn push(
        &mut self,
        context: Context,
        completes: Completes,
        properties: Properties,
        empty: bool,
    ) -> Result<(), Failure> {
        match completes {
            Completes::Table => {
                self.styles.push(self.hiding.table_style(None));
                self.lines.table_start();
            }
            Completes::Row => self.lines.row_start().map_err(Failure::Write)?,
            Completes::Cell => self.lines.cell_start().map_err(Failure::Write)?,
            Completes::Nothing | Completes::Body | Completes::ContentControl => {}
        }
        self.frames.push(Frame {
            context,
            completes,
            properties,
        });
        if empty {
            self.close()?;
        }
        Ok(())
    }

    fn close(&mut self) -> Result<(), Failure> {
        let Some(frame) = self.frames.pop() else {
            return Ok(());
        };
        match frame.completes {
            Completes::Body => self.body_read = true,
            Completes::Table => {
                self.styles.pop();
                self.lines.table_end();
            }
            Completes::Row => self.lines.row_end().map_err(Failure::Write)?,
            Completes::Cell => self.lines.cell_end().map_err(Failure::Write)?,
            Completes::ContentControl => self.lines.content_control_end(),
            Completes::Nothing => {}
        }
        Ok(())
    }
}
