//! The template of a new row: the properties of an existing row and of its cells, and of
//! the first paragraph of each cell, read from the row's streamed bytes as the index reads
//! them.
//!
//! The properties are copied as they are read, without what a copy leaves out, into one
//! string for the row, and each declares there the prefixes it needs inside the new row
//! that the row does not pin; the bindings in scope are not kept. The content of the cells
//! is skipped, so a template holds a few times the row's own bytes at most and a few
//! offsets per cell, however many namespaces the document declares.
//!
//! An element the copy leaves out around a property, the row, a cell, custom XML or a
//! content control around cells or a paragraph, must not carry an attribute of markup
//! compatibility: it tells a reader how to read the namespaces of what it holds, and the
//! copy would read otherwise without it.

use std::io::BufRead;
use std::ops::Range;

use quick_xml::events::Event;

use super::copy::{Copied, Copying, Kind};
use super::scope::{Place, Refused, Scope, carries_compatibility};
use crate::Limits;
use crate::xml::{ScanError, Scanner};

/// What a new row copies from its template: properties as the copy writes them, each a
/// range of one string, empty when the template has none, and the namespaces they need.
pub(super) struct Template {
    pub(super) xml: String,
    /// The row's first `w:tblPrEx` and `w:trPr`, before its first cell.
    pub(super) exceptions: Range<usize>,
    pub(super) properties: Range<usize>,
    /// Where the content of the row's properties starts, and their `w:tblHeader`
    /// children, which a copy may leave out.
    pub(super) content: usize,
    pub(super) header: Vec<Range<usize>>,
    pub(super) cells: Vec<CellTemplate>,
    /// What the template reads around the paragraphs an edit wrote, by cell.
    pub(super) edited: Vec<Edited>,
    /// What the copies pinned and wrote.
    pub(super) scope: Scope,
}

/// What a new cell copies from the cell of the template at its position.
#[derive(Default)]
pub(super) struct CellTemplate {
    /// The cell's first `w:tcPr`, before its first block, and where `w:vMerge` goes in it.
    pub(super) properties: Range<usize>,
    pub(super) merge: usize,
    /// The `w:pPr` of the paragraph asked for, when it is its first child.
    pub(super) paragraph: Range<usize>,
}

/// What a cell's paragraph asked for is, by its offset from the start of the row's XML.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Asked {
    /// None: a new cell takes no paragraph properties.
    Nothing,
    /// The paragraph whose properties a new cell takes.
    Properties(usize),
    /// The place of a paragraph whose properties an edit wrote, which the template reads
    /// around it rather than in it.
    Edited(usize),
}

/// What the template read around the place of a paragraph an edit wrote.
pub(super) struct Edited {
    /// The cell's position in the row.
    pub(super) cell: usize,
    /// How many elements around the cell in the row declare namespaces: the scopes next
    /// to the row's place in the paragraph's chain of scopes that lie outside the cell.
    pub(super) row_scopes: usize,
    /// Whether an element around the place carries an attribute of markup compatibility.
    pub(super) compatibility: bool,
}

/// Where a copied element goes.
#[derive(Clone, Copy)]
enum Slot {
    Exceptions,
    RowProperties,
    CellProperties(usize),
    Paragraph(usize),
}

impl Slot {
    fn kind(self) -> Kind {
        match self {
            Self::Exceptions | Self::Paragraph(_) => Kind::Plain,
            Self::RowProperties => Kind::Row,
            Self::CellProperties(_) => Kind::Cell,
        }
    }
}

/// An element open around what is read: what its children mean, whether it or one around
/// it carries an attribute of markup compatibility, and whether it declares namespaces.
#[derive(Clone, Copy)]
struct Open {
    context: Context,
    around: bool,
    declares: bool,
}

/// What the children of an open element mean, as the index reads them.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Context {
    /// The row, or custom XML or a content control's content around its cells; `direct`
    /// for the row itself.
    Row { direct: bool },
    /// A content control around cells.
    Control,
    /// A cell's content, or custom XML inside it; `direct` for the cell itself.
    Cell { direct: bool },
    /// The paragraph asked for, before its first child.
    Paragraph,
    /// The paragraph asked for, after its first child: nothing more is read.
    Rest,
}

/// Reads the template from the row's element in `input`, which stands at `place`, where
/// the new row goes, with its bindings in scope around it, as [`Scanner`] reads a part.
/// `paragraphs` tells for each cell what is read of the paragraph a new cell takes, by its
/// offset from the start of `input`. `scope` starts the copy's namespaces.
pub(super) fn read(
    input: impl BufRead,
    limits: &Limits,
    place: &Place<'_>,
    scope: Scope,
    paragraphs: &[Asked],
) -> Result<Template, Refused> {
    let mut template = read_events(input, limits, place, scope, paragraphs)?;
    // A template may be kept for the next copy: without room to grow.
    template.xml.shrink_to_fit();
    template.cells.shrink_to_fit();
    Ok(template)
}

fn read_events(
    input: impl BufRead,
    limits: &Limits,
    place: &Place<'_>,
    scope: Scope,
    paragraphs: &[Asked],
) -> Result<Template, Refused> {
    let mut scanner = Scanner::within(input, limits, place.bindings());
    let mut template = Template {
        xml: String::new(),
        exceptions: 0..0,
        properties: 0..0,
        content: 0,
        header: Vec::new(),
        cells: Vec::new(),
        edited: Vec::new(),
        scope,
    };
    let mut contexts: Vec<Open> = Vec::new();
    // Elements open inside a subtree that is skipped.
    let mut skipped = 0usize;
    let mut copying: Option<(Slot, Copying)> = None;
    // Whether the cell being read has had a block before its properties, how many
    // declarations were in scope where it starts, and how many elements around it declare.
    let mut blocks = false;
    let mut cell_bound = 0usize;
    let mut row_scopes = 0usize;
    loop {
        let start = usize::try_from(scanner.position()).expect("a part fits in memory");
        let scanned = scanner.next().map_err(message)?;
        if let Some((slot, copy)) = &mut copying {
            let slot = *slot;
            if let Some(copied) =
                copy.feed(&scanned, &mut template.scope, place, &mut template.xml)?
            {
                template.put(slot, copied);
                copying = None;
            }
            if matches!(scanned.event, Event::Eof) {
                break;
            }
            continue;
        }
        let cell = template.cells.len().checked_sub(1);
        if skipped == 0
            && let Some(cell) = cell
            && paragraphs.get(cell) == Some(&Asked::Edited(start))
            && let Some(open) = contexts.last()
            && matches!(open.context, Context::Cell { .. })
        {
            // An edited paragraph, or one inserted, stands here, among the cell's blocks.
            template.edited.push(Edited {
                cell,
                row_scopes,
                compatibility: open.around,
            });
        }
        let (element, empty) = match &scanned.event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(_) => {
                if skipped > 0 {
                    skipped -= 1;
                } else {
                    contexts.pop();
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        if skipped > 0 {
            skipped += usize::from(!empty);
            continue;
        }
        let local = element.local_name();
        let local = if scanned.space.word_uri() == Some(template.scope.word) {
            local.as_ref()
        } else {
            ""
        };
        let parent = contexts.last().map(|open| open.context);
        let around = contexts.last().is_some_and(|open| open.around);
        let (context, slot) = match (parent, local) {
            (None, "tr") => (Some(Context::Row { direct: true }), None),
            (Some(Context::Row { direct: true }), "tblPrEx")
                if cell.is_none() && template.exceptions.is_empty() =>
            {
                (None, Some(Slot::Exceptions))
            }
            (Some(Context::Row { direct: true }), "trPr")
                if cell.is_none() && template.properties.is_empty() =>
            {
                (None, Some(Slot::RowProperties))
            }
            (Some(Context::Row { .. }), "tc") => {
                template.cells.push(CellTemplate::default());
                blocks = false;
                cell_bound = scanned.namespaces.bound() - scanned.declared.len();
                row_scopes = contexts.iter().filter(|open| open.declares).count();
                (Some(Context::Cell { direct: true }), None)
            }
            (Some(Context::Row { .. }), "sdt") => (Some(Context::Control), None),
            (Some(Context::Row { .. }), "customXml") => {
                (Some(Context::Row { direct: false }), None)
            }
            (Some(Context::Control), "sdtContent") => (Some(Context::Row { direct: false }), None),
            (Some(Context::Cell { direct: true }), "tcPr") => {
                let first =
                    !blocks && cell.is_some_and(|cell| template.cells[cell].properties.is_empty());
                (
                    None,
                    first.then(|| Slot::CellProperties(cell.unwrap_or_default())),
                )
            }
            (Some(Context::Cell { .. }), "p") => {
                blocks = true;
                let asked = cell
                    .is_some_and(|cell| paragraphs.get(cell) == Some(&Asked::Properties(start)));
                (asked.then_some(Context::Paragraph), None)
            }
            // Custom XML holds blocks, as the index reads it, but is not one: a cell's
            // properties after an empty one still count.
            (Some(Context::Cell { .. }), "customXml") => {
                (Some(Context::Cell { direct: false }), None)
            }
            (Some(Context::Cell { .. }), "tbl" | "sdt") => {
                blocks = true;
                (None, None)
            }
            (Some(Context::Paragraph), local) => {
                // Properties count only as the first child; the rest is skipped.
                if let Some(open) = contexts.last_mut() {
                    open.context = Context::Rest;
                }
                (
                    None,
                    (local == "pPr")
                        .then_some(cell.map(Slot::Paragraph))
                        .flatten(),
                )
            }
            _ => (None, None),
        };
        if let Some(slot) = slot {
            if around {
                return Err(Refused::Row(COMPATIBILITY.to_owned()));
            }
            let cell = match slot {
                Slot::Exceptions | Slot::RowProperties => None,
                Slot::CellProperties(_) | Slot::Paragraph(_) => Some(cell_bound),
            };
            let mut copy = Copying::new(slot.kind(), &scanned, cell, &template.xml);
            match copy.feed(&scanned, &mut template.scope, place, &mut template.xml)? {
                Some(copied) => template.put(slot, copied),
                None => copying = Some((slot, copy)),
            }
        } else if empty {
            // An empty paragraph asked for has no properties.
        } else if let Some(context) = context {
            contexts.push(Open {
                context,
                around: around || carries_compatibility(element, scanned.namespaces),
                declares: !scanned.declared.is_empty(),
            });
        } else {
            skipped = 1;
        }
    }
    let edited = paragraphs
        .iter()
        .filter(|asked| matches!(asked, Asked::Edited(_)))
        .count();
    if template.edited.len() != edited {
        return Err(Refused::Row(
            "an edited paragraph of the row is not where its bytes put it".to_owned(),
        ));
    }
    Ok(template)
}

/// Why a template is refused when an element a copy leaves out around a property carries
/// an attribute of markup compatibility.
const COMPATIBILITY: &str = "an element around its properties that a copy leaves out carries \
                             an attribute of markup compatibility, which would no longer \
                             apply to them";

/// Copies the properties of the paragraph in `xml`, its `w:pPr` when that is its first
/// child, as a new row's paragraph takes them at `place`; `bindings` are in scope around
/// the paragraph, the first `outside` of them declared outside its cell, and `scope` binds
/// what the copy uses. The copy is empty when there are none, and refused when markup
/// compatibility, on the paragraph or around it as `around` tells, would apply to them.
pub(super) fn paragraph(
    xml: &str,
    limits: &Limits,
    (bindings, outside): (&[(String, String)], usize),
    place: &Place<'_>,
    scope: &mut Scope,
    around: bool,
) -> Result<String, Refused> {
    let mut scanner = Scanner::within(xml.as_bytes(), limits, bindings);
    let mut out = String::new();
    let mut copying: Option<Copying> = None;
    let mut opened = false;
    let mut around = around;
    loop {
        let scanned = scanner.next().map_err(message)?;
        if let Some(copy) = &mut copying {
            if copy.feed(&scanned, scope, place, &mut out)?.is_some() {
                return Ok(out);
            }
            continue;
        }
        match &scanned.event {
            Event::Start(element) if !opened => {
                opened = true;
                around = around || carries_compatibility(element, scanned.namespaces);
            }
            Event::Start(element) | Event::Empty(element) if opened => {
                if scanned.space.word_uri() != Some(scope.word)
                    || element.local_name().as_ref() != "pPr"
                {
                    return Ok(out);
                }
                if around {
                    return Err(Refused::Row(COMPATIBILITY.to_owned()));
                }
                let mut copy = Copying::new(Kind::Plain, &scanned, Some(outside), &out);
                if copy.feed(&scanned, scope, place, &mut out)?.is_some() {
                    return Ok(out);
                }
                copying = Some(copy);
            }
            Event::Empty(_) | Event::End(_) | Event::Eof => return Ok(out),
            _ => {}
        }
    }
}

impl Template {
    fn put(&mut self, slot: Slot, copied: Copied) {
        match slot {
            Slot::Exceptions => self.exceptions = copied.range,
            Slot::RowProperties => {
                self.properties = copied.range;
                self.content = copied.content;
                self.header = copied.header;
            }
            Slot::CellProperties(cell) => {
                let cell = &mut self.cells[cell];
                cell.properties = copied.range;
                cell.merge = copied.merge;
            }
            Slot::Paragraph(cell) => self.cells[cell].paragraph = copied.range,
        }
    }
}

fn message(error: ScanError) -> Refused {
    Refused::Row(match error {
        ScanError::Xml(error) => error.to_string(),
        ScanError::Io(error) => error.to_string(),
    })
}
