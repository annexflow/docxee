//! The XML of a new row: the properties of its template's row, cells and first paragraphs
//! copied without what belongs to the template alone, and an empty paragraph in each cell.
//!
//! A property is copied as its events are read, as it was written: tags with their
//! attributes, text and references as they stand, and no tree. A copy leaves out tracked
//! changes (of the row, a cell, the properties or a paragraph mark), a section break, the
//! cache of conditional formatting that the template's place in the table gave it
//! (`w:cnfStyle`), alternate content (`mc:AlternateContent`), whose other forms of a
//! property the index does not read, and the attributes of the row, cell and paragraph
//! elements, which hold ids such as `w14:paraId` and revision ids. Everything else in a
//! property is copied, elements docxee does not know included. A cell's vertical merge is
//! not copied but set from the rows around the new one, and its legacy horizontal merge is
//! left out. The prefixes a property uses, the names of its elements and attributes and
//! those that markup compatibility's attributes list, are bound as [`Scope`] decides. See
//! ADR 0012.

use std::collections::HashSet;
use std::ops::Range;

use quick_xml::XmlVersion;
use quick_xml::events::Event;

use super::scope::{
    Pins, Place, Refused, Scope, compatibility_prefixes, declaration_len, write_declaration,
};
use super::template::Template;
use crate::xml::{Namespaces, Scanned, Space};

/// Elements of the WordprocessingML namespace a copy leaves out wherever they stand in a
/// property: tracked changes, a paragraph's section break, and conditional formatting.
const LEFT_OUT: [&str; 15] = [
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "trPrChange",
    "tcPrChange",
    "pPrChange",
    "rPrChange",
    "tblPrExChange",
    "cellIns",
    "cellDel",
    "cellMerge",
    "numberingChange",
    "sectPr",
    "cnfStyle",
];

/// Children of `w:tcPr` that the schema puts before `w:vMerge` and a copy keeps.
const BEFORE_VERTICAL_MERGE: [&str; 2] = ["tcW", "gridSpan"];

/// Which property a copy is made of, for what it leaves out and marks.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// `w:tblPrEx`, or a paragraph's `w:pPr`.
    Plain,
    /// `w:trPr`, whose `w:tblHeader` a new row may leave out.
    Row,
    /// `w:tcPr`, which leaves out the cell's merges and marks where `w:vMerge` goes.
    Cell,
}

/// A place in a copied property that the new row's place decides about.
#[derive(Clone, Copy)]
enum Mark {
    /// A child of `w:tcPr` that `w:vMerge` follows.
    BeforeMerge,
    /// A `w:tblHeader` of `w:trPr`.
    Header,
}

/// A property element being copied into a template's XML as its events are read.
pub(super) struct Copying {
    kind: Kind,
    /// Where the copy starts in the output, and where its start tag ends, before `>`.
    start: usize,
    tag_end: usize,
    /// Declarations in scope at this position or past it are the property's own; those
    /// before `outside` were declared outside the template's cell, or for a row's
    /// properties all of those around it.
    own: usize,
    outside: usize,
    /// Elements open in the copy, the property included, and in a subtree left out.
    depth: usize,
    skipped: usize,
    /// Where the last start tag copied ends, after `>`: an element whose end comes there
    /// had everything in it left out, and is written as an empty element.
    opened: usize,
    /// The child of the property being copied, when its end marks a place, and where it
    /// starts.
    child: Option<(Mark, usize)>,
    /// Where the property's content starts, after its start tag; past its end for an
    /// empty element.
    content: usize,
    /// Where `w:vMerge` goes in a cell's properties: where its content starts, or after the
    /// last child that the schema puts before it.
    merge: usize,
    /// The `w:tblHeader` children of a row's properties.
    header: Vec<Range<usize>>,
    /// The declarations the property's start tag takes, and the prefixes they bind.
    declarations: String,
    declared: HashSet<String>,
}

/// A property copied: where it lies in the output, and the places in it a new row decides
/// about.
pub(super) struct Copied {
    pub(super) range: Range<usize>,
    pub(super) content: usize,
    pub(super) merge: usize,
    pub(super) header: Vec<Range<usize>>,
}

impl Copying {
    /// A copy of the property whose start `scanned` holds, appended to `out`. `cell` is
    /// how many declarations were in scope where the template's cell starts, before its
    /// own, for a cell's properties and paragraph; `None` for a row's.
    pub(super) fn new(kind: Kind, scanned: &Scanned<'_>, cell: Option<usize>, out: &str) -> Self {
        let own = scanned.namespaces.bound() - scanned.declared.len();
        Self {
            kind,
            start: out.len(),
            tag_end: out.len(),
            own,
            outside: cell.map_or(own, |cell| cell.min(own)),
            depth: 0,
            skipped: 0,
            opened: usize::MAX,
            child: None,
            content: out.len(),
            merge: out.len(),
            header: Vec::new(),
            declarations: String::new(),
            declared: HashSet::new(),
        }
    }

    /// Copies the next event of the property, its start first, to `out`, and returns the
    /// copy once the property ends; refuses it when `scope` does. The new row is written at
    /// `place`.
    pub(super) fn feed(
        &mut self,
        scanned: &Scanned<'_>,
        scope: &mut Scope,
        place: &Place<'_>,
        out: &mut String,
    ) -> Result<Option<Copied>, Refused> {
        match &scanned.event {
            Event::Start(element) | Event::Empty(element) => {
                let empty = matches!(scanned.event, Event::Empty(_));
                if self.skipped > 0 {
                    self.skipped += usize::from(!empty);
                    return Ok(None);
                }
                let local = element.local_name();
                let local = local.as_ref();
                let word = scanned.space.word_uri() == Some(scope.word);
                if self.depth > 0 && self.leaves_out(word, scanned.space, local) {
                    self.skipped = usize::from(!empty);
                    return Ok(None);
                }
                let mut bind = |prefix: &str| self.bind(prefix, scanned.namespaces, scope, place);
                let name = element.name().into_inner();
                bind(name.split_once(':').map_or("", |(prefix, _)| prefix))?;
                let mut attributes = element.attributes();
                attributes.with_checks(false);
                for attribute in attributes.flatten() {
                    let key = attribute.key.into_inner();
                    // An unprefixed attribute is in no namespace.
                    if let Some((prefix, _)) = key.split_once(':') {
                        bind(prefix)?;
                    }
                    let value = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .unwrap_or_default();
                    for prefix in compatibility_prefixes(key, &value, scanned.namespaces) {
                        bind(prefix)?;
                    }
                }
                let mark = if self.depth == 1 && word {
                    self.mark(local)
                } else {
                    None
                };
                let from = out.len();
                out.push('<');
                out.push_str(element);
                if self.depth == 0 {
                    self.tag_end = out.len();
                }
                out.push_str(if empty { "/>" } else { ">" });
                if self.depth == 0 {
                    self.content = out.len();
                    self.merge = out.len();
                }
                match mark {
                    Some(mark) if empty => self.marked(mark, from..out.len()),
                    Some(mark) => self.child = Some((mark, from)),
                    None => {}
                }
                if !empty {
                    self.depth += 1;
                    self.opened = out.len();
                } else if self.depth == 0 {
                    return Ok(Some(self.finish(out)));
                }
            }
            Event::End(element) => {
                if self.skipped > 0 {
                    self.skipped -= 1;
                    return Ok(None);
                }
                let emptied = out.len() == self.opened;
                if emptied {
                    out.pop();
                    out.push_str("/>");
                } else {
                    out.push_str("</");
                    out.push_str(element);
                    out.push('>');
                }
                self.depth = self.depth.saturating_sub(1);
                if self.depth == 0 && emptied {
                    self.content = out.len();
                    self.merge = out.len();
                }
                if self.depth == 1
                    && let Some((mark, from)) = self.child.take()
                {
                    self.marked(mark, from..out.len());
                }
                if self.depth == 0 {
                    return Ok(Some(self.finish(out)));
                }
            }
            event if self.skipped == 0 => write_event(event, out),
            _ => {}
        }
        Ok(None)
    }

    /// Whether an element inside the property is left out with what it holds.
    fn leaves_out(&self, word: bool, space: Space, local: &str) -> bool {
        if word {
            LEFT_OUT.contains(&local)
                || self.kind == Kind::Cell && matches!(local, "vMerge" | "hMerge")
        } else {
            space == Space::Compatibility && local == "AlternateContent"
        }
    }

    /// What a child of the property in the WordprocessingML namespace marks.
    fn mark(&self, local: &str) -> Option<Mark> {
        match self.kind {
            Kind::Cell if BEFORE_VERTICAL_MERGE.contains(&local) => Some(Mark::BeforeMerge),
            Kind::Row if local == "tblHeader" => Some(Mark::Header),
            _ => None,
        }
    }

    fn marked(&mut self, mark: Mark, range: Range<usize>) {
        match mark {
            Mark::BeforeMerge => self.merge = range.end,
            Mark::Header => self.header.push(range),
        }
    }

    /// Binds `prefix`, used in the property, inside the new row as it is bound where the
    /// property stands: through its own declarations, the place, the row's pins, or a
    /// declaration on its start tag, which counts against the row's bytes. The default
    /// namespace that nothing declares counts as bound outside to none.
    fn bind(
        &mut self,
        prefix: &str,
        namespaces: &Namespaces,
        scope: &mut Scope,
        place: &Place<'_>,
    ) -> Result<(), Refused> {
        if matches!(prefix, "xml" | "xmlns") || self.declared.contains(prefix) {
            return Ok(());
        }
        let (outside, uri) = match namespaces.binding(prefix) {
            Some((at, _)) if at >= self.own => return Ok(()),
            Some((at, uri)) => (at < self.outside, uri),
            None if prefix.is_empty() => (true, ""),
            // Unbound: a list of markup compatibility names a prefix nothing declares.
            None => return Ok(()),
        };
        if scope.declares(place, prefix, uri, outside)? {
            let before = self.declarations.len();
            write_declaration(prefix, uri, &mut self.declarations);
            scope.write(self.declarations.len() - before)?;
            self.declared.insert(prefix.to_owned());
        }
        Ok(())
    }

    /// The copy, its declarations put into its start tag.
    fn finish(&mut self, out: &mut String) -> Copied {
        let shift = self.declarations.len();
        if shift > 0 {
            out.insert_str(self.tag_end, &self.declarations);
        }
        Copied {
            range: self.start..out.len(),
            content: self.content + shift,
            merge: self.merge + shift,
            header: self
                .header
                .drain(..)
                .map(|range| range.start + shift..range.end + shift)
                .collect(),
        }
    }
}

/// Appends an event as the XML it was read from: tags with their attributes as written,
/// text and references unexpanded.
fn write_event(event: &Event<'_>, out: &mut String) {
    let (before, text, after): (&str, &str, &str) = match event {
        Event::Start(element) => ("<", element, ">"),
        Event::Empty(element) => ("<", element, "/>"),
        Event::End(element) => ("</", element, ">"),
        Event::Text(chunk) => ("", chunk, ""),
        Event::CData(chunk) => ("<![CDATA[", chunk, "]]>"),
        Event::GeneralRef(reference) => ("&", reference, ";"),
        Event::Comment(comment) => ("<!--", comment, "-->"),
        Event::PI(instruction) => ("<?", instruction, "?>"),
        _ => return,
    };
    out.push_str(before);
    out.push_str(text);
    out.push_str(after);
}

/// How a new row is written.
pub(super) struct Shape<'a> {
    /// The bindings where it is written, and those its markup and copies rely on.
    pub(super) place: &'a Place<'a>,
    pub(super) pins: &'a Pins,
    /// Whether the row keeps its template's `w:tblHeader`.
    pub(super) header: bool,
    /// Whether each cell continues the cell above it.
    pub(super) joined: &'a [bool],
}

impl Shape<'_> {
    /// Room for what [`Shape::write`] appends, so that the row is written without the room
    /// a growing string doubles into: enough unless its cells' properties have a long
    /// prefix for a vertical merge to take.
    pub(super) fn room(&self, template: &Template, edited: &[(usize, String)]) -> usize {
        let pins: usize = self
            .pins
            .declared(self.place)
            .map(|(prefix, uri)| declaration_len(prefix, uri))
            .sum();
        let merges = self.joined.iter().filter(|&&joined| joined).count();
        "<w:tr></w:tr>".len()
            + pins
            + template.xml.len()
            + edited.iter().map(|(_, xml)| xml.len()).sum::<usize>()
            + template.cells.len() * "<w:tc><w:p></w:p></w:tc>".len()
            + merges * "<w:tcPr><w:vMerge/></w:tcPr>".len()
    }

    /// Appends the new row's XML to `out`: the template's properties, and in each cell an
    /// empty paragraph with the properties of the template cell's first paragraph, or with
    /// those `edited` holds for the cell, by its position, copied from its edit.
    pub(super) fn write(&self, template: &Template, edited: &[(usize, String)], out: &mut String) {
        out.push_str("<w:tr");
        for (prefix, uri) in self.pins.declared(self.place) {
            write_declaration(prefix, uri, out);
        }
        out.push('>');
        let xml = template.xml.as_str();
        out.push_str(&xml[template.exceptions.clone()]);
        let properties = template.properties.clone();
        if self.header || template.header.is_empty() {
            out.push_str(&xml[properties]);
        } else {
            // Without the `w:tblHeader` elements, and empty when nothing else is left.
            let content = out.len() + template.content - properties.start;
            let mut from = properties.start;
            for header in &template.header {
                out.push_str(&xml[from..header.start]);
                from = header.end;
            }
            out.push_str(&xml[from..properties.end]);
            if out[content..].starts_with("</") {
                out.truncate(content - 1);
                out.push_str("/>");
            }
        }
        let mut edited = edited.iter().peekable();
        for (position, (cell, &joined)) in template.cells.iter().zip(self.joined).enumerate() {
            out.push_str("<w:tc>");
            let properties = &xml[cell.properties.clone()];
            match (properties.is_empty(), joined) {
                (true, true) => out.push_str("<w:tcPr><w:vMerge/></w:tcPr>"),
                (false, true) => {
                    continue_merge(properties, cell.merge - cell.properties.start, out)
                }
                (_, false) => out.push_str(properties),
            }
            let paragraph = match edited.next_if(|(at, _)| *at == position) {
                Some((_, properties)) => properties.as_str(),
                None => &xml[cell.paragraph.clone()],
            };
            if paragraph.is_empty() {
                out.push_str("<w:p/>");
            } else {
                out.push_str("<w:p>");
                out.push_str(paragraph);
                out.push_str("</w:p>");
            }
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
    }
}

/// Appends a cell's copied properties with `w:vMerge` at `at`, where the schema orders it,
/// in the namespace of the properties' own prefix; an empty element is opened for it.
fn continue_merge(properties: &str, at: usize, out: &mut String) {
    let name = properties[1..]
        .split(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
        .next()
        .unwrap_or_default();
    let merge = match name.split_once(':') {
        Some((prefix, _)) => format!("<{prefix}:vMerge/>"),
        None => "<vMerge/>".to_owned(),
    };
    match properties
        .strip_suffix("/>")
        .filter(|_| at == properties.len())
    {
        Some(open) => {
            out.push_str(open);
            out.push('>');
            out.push_str(&merge);
            out.push_str("</");
            out.push_str(name);
            out.push('>');
        }
        None => {
            out.push_str(&properties[..at]);
            out.push_str(&merge);
            out.push_str(&properties[at..]);
        }
    }
}
