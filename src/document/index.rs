//! Index of the main part, built in one streaming pass: the block structure, and for every
//! paragraph its byte range, the namespace bindings in scope and its text.
//!
//! The pass reads the part straight from its decompressor; neither the part nor a tree of
//! it is ever in memory whole. An edit streams out and parses the one paragraph it
//! changes, and saving streams the original bytes with the edited paragraphs spliced in.

use std::io::{self, BufRead};
use std::ops::Range;

use quick_xml::events::{BytesStart, Event};

use super::names;
use super::styles::{Hiding, attribute, on_off};
use crate::XmlError;
use crate::xml::{Binding, ScanError, Scanned, Scanner, Space, reference_char};

pub(super) struct Index {
    pub(super) body: Container,
    /// Every paragraph of the block structure, in document order.
    pub(super) paragraphs: Vec<Paragraph>,
    /// Distinct namespace scopes; most paragraphs share the one of the root.
    pub(super) scopes: Vec<Scope>,
    /// URI of the WordprocessingML namespace the document uses.
    pub(super) word: &'static str,
    /// Bytes of the part, byte order mark included.
    pub(super) length: u64,
}

/// The body, a table cell or the content of a block-level content control.
#[derive(Default)]
pub(super) struct Container {
    pub(super) blocks: Vec<BlockNode>,
}

pub(super) enum BlockNode {
    /// Index into [`Index::paragraphs`].
    Paragraph(usize),
    Table(Table),
    ContentControl(Container),
}

#[derive(Default)]
pub(super) struct Table {
    pub(super) rows: Vec<Row>,
}

#[derive(Default)]
pub(super) struct Row {
    pub(super) cells: Vec<Container>,
}

pub(super) struct Paragraph {
    /// Byte range of the `w:p` element in the original main part.
    pub(super) range: Range<usize>,
    /// Index into [`Index::scopes`].
    pub(super) scope: usize,
    /// Current text of the paragraph.
    pub(super) text: Box<str>,
    /// Whether the paragraph has hidden text, which `text` leaves out.
    pub(super) hidden: bool,
}

/// Namespace bindings in scope: prefix (empty for the default namespace) and URI, each
/// prefix once.
pub(super) type Scope = Vec<(String, String)>;

pub(super) enum IndexError {
    Xml(XmlError),
    Io(io::Error),
    NotWordDocument,
}

impl From<ScanError> for IndexError {
    fn from(error: ScanError) -> Self {
        match error {
            ScanError::Xml(error) => Self::Xml(error),
            ScanError::Io(error) => Self::Io(error),
        }
    }
}

impl From<XmlError> for IndexError {
    fn from(error: XmlError) -> Self {
        Self::Xml(error)
    }
}

impl Index {
    /// Indexes a main part read from `input`, refusing it as [`Scanner`] does. `hiding`
    /// tells which runs are hidden; their text is left out.
    pub(super) fn build(
        mut input: impl BufRead,
        max_depth: usize,
        hiding: &Hiding,
    ) -> Result<Self, IndexError> {
        const BOM: &[u8] = b"\xef\xbb\xbf";
        let offset = if input.fill_buf().map_err(IndexError::Io)?.starts_with(BOM) {
            input.consume(BOM.len());
            BOM.len()
        } else {
            0
        };
        Builder {
            offset,
            scanner: Scanner::new(input, max_depth),
            frames: Vec::new(),
            partials: Vec::new(),
            body: None,
            paragraphs: Vec::new(),
            scopes: vec![Scope::new()],
            word: None,
            text: String::new(),
            roles: Vec::new(),
            hiding,
        }
        .run()
    }
}

/// What the children of an element mean.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Context {
    Document,
    Container,
    Table,
    Row,
    /// A content control; its `w:sdtContent` holds what the given context holds.
    ContentControl(Holds),
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Holds {
    Blocks,
    Rows,
    Cells,
}

/// What closing an element completes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Completes {
    Nothing,
    Body,
    Table,
    Row,
    Cell,
    ContentControl,
}

struct Frame {
    context: Context,
    completes: Completes,
    scope: usize,
}

/// A structure under construction, innermost last.
enum Partial {
    Container(Container),
    Table(Table),
    Row(Row),
}

/// The WordprocessingML elements that shape the block structure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Name {
    Document,
    Body,
    P,
    Tbl,
    Tr,
    Tc,
    Sdt,
    SdtContent,
    CustomXml,
    Other,
}

impl Name {
    fn of(local: &str) -> Self {
        match local {
            "document" => Self::Document,
            "body" => Self::Body,
            "p" => Self::P,
            "tbl" => Self::Tbl,
            "tr" => Self::Tr,
            "tc" => Self::Tc,
            "sdt" => Self::Sdt,
            "sdtContent" => Self::SdtContent,
            "customXml" => Self::CustomXml,
            _ => Self::Other,
        }
    }
}

/// What the builder needs from a start or empty tag, owned so that the scanner's buffer is
/// free for the next event.
struct Opened {
    space: Space,
    name: Name,
    empty: bool,
    /// Namespaces the element declares, when it declares any.
    declared: Option<Vec<Binding>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    /// `w:pPr` of the paragraph: its `w:pStyle` names the paragraph style.
    ParagraphProperties,
    Run,
    /// `w:rPr` of a run: `w:vanish`, `w:specVanish` and `w:rStyle` decide whether it is
    /// hidden.
    RunProperties,
    /// `w:t` of a run; hidden text counts but is left out.
    Text {
        hidden: bool,
    },
    Other,
}

struct Builder<'h, R> {
    /// Length of a byte order mark the scanner does not see.
    offset: usize,
    scanner: Scanner<R>,
    frames: Vec<Frame>,
    partials: Vec<Partial>,
    body: Option<Container>,
    paragraphs: Vec<Paragraph>,
    scopes: Vec<Scope>,
    /// Namespace of the root element, once it is seen.
    word: Option<Space>,
    /// Text of the paragraph being read, reused between paragraphs.
    text: String,
    /// Open elements inside the paragraph being read, reused between paragraphs.
    roles: Vec<Role>,
    hiding: &'h Hiding,
}

impl<R: BufRead> Builder<'_, R> {
    fn run(mut self) -> Result<Index, IndexError> {
        loop {
            let start = self.position();
            let opened = {
                let scanned = self.scanner.next()?;
                match scanned.event {
                    Event::Start(ref element) | Event::Empty(ref element) => Opened {
                        space: scanned.space,
                        name: Name::of(element.local_name().as_ref()),
                        empty: matches!(scanned.event, Event::Empty(_)),
                        declared: (!scanned.declared.is_empty()).then(|| scanned.declared.to_vec()),
                    },
                    Event::End(_) => {
                        self.close();
                        continue;
                    }
                    Event::Eof => break,
                    _ => continue,
                }
            };
            self.open(opened, start)?;
        }
        let length = self.position() as u64;
        let word = self.word.and_then(Space::word_uri);
        // The vector doubled while growing; the index lives as long as the document.
        self.paragraphs.shrink_to_fit();
        match (self.body, word) {
            (Some(body), Some(word)) => Ok(Index {
                body,
                paragraphs: self.paragraphs,
                scopes: self.scopes,
                word,
                length,
            }),
            _ => Err(IndexError::NotWordDocument),
        }
    }

    /// Offset in the part, byte order mark included.
    fn position(&self) -> usize {
        self.offset + usize::try_from(self.scanner.position()).expect("a part fits in memory")
    }

    fn open(&mut self, opened: Opened, start: usize) -> Result<(), IndexError> {
        let Some(parent) = self.frames.last() else {
            if self.word.is_some() {
                return Err(XmlError::Malformed {
                    message: "more than one root element".to_owned(),
                }
                .into());
            }
            if opened.space.word_uri().is_none() || opened.name != Name::Document {
                return Err(IndexError::NotWordDocument);
            }
            self.word = Some(opened.space);
            let scope = self.scope_with(opened.declared.as_deref(), 0);
            self.push(Context::Document, Completes::Nothing, scope, opened.empty);
            return Ok(());
        };
        let (parent_context, parent_scope) = (parent.context, parent.scope);
        let word = self.word == Some(opened.space);
        if parent_context == Context::Container && word && opened.name == Name::P {
            let (text, hidden) = if opened.empty {
                (Box::default(), false)
            } else {
                self.paragraph_text()?
            };
            let end = self.position();
            let id = self.paragraphs.len();
            self.paragraphs.push(Paragraph {
                range: start..end,
                scope: parent_scope,
                text,
                hidden,
            });
            self.container().blocks.push(BlockNode::Paragraph(id));
            return Ok(());
        }
        let (context, completes) = if word {
            classify(parent_context, opened.name, self.body.is_some())
        } else {
            (Context::Other, Completes::Nothing)
        };
        let scope = if context == Context::Other {
            parent_scope
        } else {
            self.scope_with(opened.declared.as_deref(), parent_scope)
        };
        self.push(context, completes, scope, opened.empty);
        Ok(())
    }

    fn push(&mut self, context: Context, completes: Completes, scope: usize, empty: bool) {
        match completes {
            Completes::Nothing => {}
            Completes::Body | Completes::Cell | Completes::ContentControl => {
                self.partials.push(Partial::Container(Container::default()));
            }
            Completes::Table => self.partials.push(Partial::Table(Table::default())),
            Completes::Row => self.partials.push(Partial::Row(Row::default())),
        }
        self.frames.push(Frame {
            context,
            completes,
            scope,
        });
        if empty {
            self.close();
        }
    }

    fn close(&mut self) {
        let Some(frame) = self.frames.pop() else {
            return;
        };
        match frame.completes {
            Completes::Nothing => {}
            Completes::Body => {
                if let Some(Partial::Container(body)) = self.partials.pop() {
                    self.body = Some(body);
                }
            }
            Completes::Table => {
                if let Some(Partial::Table(table)) = self.partials.pop() {
                    self.container().blocks.push(BlockNode::Table(table));
                }
            }
            Completes::Row => {
                if let Some(Partial::Row(row)) = self.partials.pop() {
                    self.table().rows.push(row);
                }
            }
            Completes::Cell => {
                if let Some(Partial::Container(cell)) = self.partials.pop() {
                    self.row().cells.push(cell);
                }
            }
            Completes::ContentControl => {
                if let Some(Partial::Container(content)) = self.partials.pop() {
                    self.container()
                        .blocks
                        .push(BlockNode::ContentControl(content));
                }
            }
        }
    }

    // The innermost partial matches the context: elements between an owner and its
    // children (custom XML, row and cell content controls) push no partial of their own.

    fn container(&mut self) -> &mut Container {
        match self.partials.last_mut() {
            Some(Partial::Container(container)) => container,
            _ => unreachable!("a block context has a container innermost"),
        }
    }

    fn table(&mut self) -> &mut Table {
        match self.partials.last_mut() {
            Some(Partial::Table(table)) => table,
            _ => unreachable!("a row context has a table innermost"),
        }
    }

    fn row(&mut self) -> &mut Row {
        match self.partials.last_mut() {
            Some(Partial::Row(row)) => row,
            _ => unreachable!("a cell context has a row innermost"),
        }
    }

    /// The scope inside an element: the parent scope, or a new one when the element
    /// declares namespaces.
    fn scope_with(&mut self, declared: Option<&[Binding]>, parent: usize) -> usize {
        let Some(declared) = declared else {
            return parent;
        };
        let mut scope = self.scopes[parent].clone();
        for binding in declared {
            match scope
                .iter_mut()
                .find(|(prefix, _)| **prefix == *binding.prefix)
            {
                Some(bound) => bound.1 = binding.uri.to_string(),
                None => scope.push((binding.prefix.to_string(), binding.uri.to_string())),
            }
        }
        self.scopes.push(scope);
        self.scopes.len() - 1
    }

    /// Reads a paragraph up to its end tag and returns its text, and whether it has hidden
    /// text: `w:t` content, `w:tab` as a tab and `w:br` or `w:cr` as a line feed, for
    /// children of runs that belong to the paragraph and are not hidden, skipping subtrees
    /// that [`names::hides_text`] names.
    fn paragraph_text(&mut self) -> Result<(Box<str>, bool), ScanError> {
        let mut reader = ParagraphReader {
            word: self.word,
            hiding: self.hiding,
            text: &mut self.text,
            roles: &mut self.roles,
            paragraph_style: None,
            run: RunFormat::default(),
            hidden: false,
        };
        reader.text.clear();
        reader.roles.clear();
        let mut skipped = 0usize;
        loop {
            let Scanned { space, event, .. } = self.scanner.next()?;
            let in_text = if skipped == 0 {
                match reader.roles.last() {
                    Some(Role::Text { hidden }) => Some(*hidden),
                    _ => None,
                }
            } else {
                None
            };
            match event {
                Event::Start(element) => {
                    if skipped > 0 {
                        skipped += 1;
                    } else {
                        match reader.open(space, &element) {
                            Some(role) => reader.roles.push(role),
                            None => skipped = 1,
                        }
                    }
                }
                Event::Empty(element) => {
                    if skipped == 0 {
                        reader.open(space, &element);
                    }
                }
                Event::End(_) => {
                    if skipped > 0 {
                        skipped -= 1;
                    } else if reader.roles.pop().is_none() {
                        return Ok((reader.text.as_str().into(), reader.hidden));
                    }
                }
                Event::Text(chunk) => match in_text {
                    Some(false) => reader.text.push_str(&chunk.xml10_content()),
                    Some(true) => reader.hidden |= !chunk.is_empty(),
                    None => {}
                },
                Event::CData(chunk) => match in_text {
                    Some(false) => reader.text.push_str(&chunk),
                    Some(true) => reader.hidden |= !chunk.is_empty(),
                    None => {}
                },
                Event::GeneralRef(reference) => match in_text {
                    Some(false) => reader.text.push(reference_char(&reference)?),
                    Some(true) => reader.hidden = true,
                    None => {}
                },
                _ => {}
            }
        }
    }
}

/// What a run's own properties say about hiding it.
#[derive(Default)]
struct RunFormat {
    /// `w:vanish` or `w:specVanish` on the run.
    direct: Option<bool>,
    /// What the run's character style sets.
    style: Option<bool>,
}

/// State of the paragraph being read.
struct ParagraphReader<'a> {
    word: Option<Space>,
    hiding: &'a Hiding,
    text: &'a mut String,
    roles: &'a mut Vec<Role>,
    /// What the paragraph's `w:pStyle` sets; `None` until one is seen, and then the
    /// default paragraph style applies.
    paragraph_style: Option<Option<bool>>,
    run: RunFormat,
    /// Whether hidden text was left out.
    hidden: bool,
}

impl ParagraphReader<'_> {
    /// The role of an element opened inside the paragraph, or `None` when its subtree does
    /// not matter. Properties update the paragraph and run state; a tab or break of a
    /// visible run appends its character.
    fn open(&mut self, space: Space, element: &BytesStart<'_>) -> Option<Role> {
        let word = self.word == Some(space);
        let local = element.local_name();
        let local = local.as_ref();
        let parent = self.roles.last().copied();
        match parent {
            Some(Role::ParagraphProperties) => {
                if !(word && local == "pStyle") {
                    return None;
                }
                let id = attribute(element, "val");
                self.paragraph_style = Some(self.hiding.paragraph_style(id.as_deref()));
                return Some(Role::Other);
            }
            Some(Role::RunProperties) => {
                if !word {
                    return None;
                }
                match local {
                    "vanish" => self.run.direct = Some(on_off(element)),
                    "specVanish" if on_off(element) => self.run.direct = Some(true),
                    "rStyle" => {
                        let id = attribute(element, "val");
                        self.run.style = id.and_then(|id| self.hiding.character_style(&id));
                    }
                    _ => return None,
                }
                return Some(Role::Other);
            }
            _ => {}
        }
        if word && local == "pPr" && parent.is_none() {
            return Some(Role::ParagraphProperties);
        }
        if word && local == "rPr" && parent == Some(Role::Run) {
            return Some(Role::RunProperties);
        }
        if names::hides_text(word, space == Space::Compatibility, local) {
            return None;
        }
        if !word {
            return Some(Role::Other);
        }
        if local == "r" {
            self.run = RunFormat::default();
            return Some(Role::Run);
        }
        if parent == Some(Role::Run) {
            let hidden = self.run_hidden();
            match local {
                "t" => return Some(Role::Text { hidden }),
                "tab" | "br" | "cr" if hidden => self.hidden = true,
                "tab" => self.text.push('\t'),
                "br" | "cr" => self.text.push('\n'),
                _ => {}
            }
        }
        Some(Role::Other)
    }

    fn run_hidden(&self) -> bool {
        let paragraph = self
            .paragraph_style
            .unwrap_or_else(|| self.hiding.paragraph_style(None));
        self.hiding
            .hidden(self.run.direct, self.run.style, paragraph)
    }
}

/// The context of a WordprocessingML element and what closing it completes.
fn classify(parent: Context, name: Name, has_body: bool) -> (Context, Completes) {
    match (parent, name) {
        (Context::Document, Name::Body) if !has_body => (Context::Container, Completes::Body),
        (Context::Container, Name::Tbl) => (Context::Table, Completes::Table),
        (Context::Container, Name::Sdt) => (
            Context::ContentControl(Holds::Blocks),
            Completes::ContentControl,
        ),
        (Context::Table, Name::Tr) => (Context::Row, Completes::Row),
        (Context::Table, Name::Sdt) => (Context::ContentControl(Holds::Rows), Completes::Nothing),
        (Context::Row, Name::Tc) => (Context::Container, Completes::Cell),
        (Context::Row, Name::Sdt) => (Context::ContentControl(Holds::Cells), Completes::Nothing),
        (Context::Container | Context::Table | Context::Row, Name::CustomXml) => {
            (parent, Completes::Nothing)
        }
        (Context::ContentControl(holds), Name::SdtContent) => (
            match holds {
                Holds::Blocks => Context::Container,
                Holds::Rows => Context::Table,
                Holds::Cells => Context::Row,
            },
            Completes::Nothing,
        ),
        _ => (Context::Other, Completes::Nothing),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::paragraph::ParagraphTree;

    const WORD_LIKE: &str = include_str!("../../tests/fixtures/word-like/word/document.xml");
    const WORD_LIKE_STYLES: &str = include_str!("../../tests/fixtures/word-like/word/styles.xml");

    fn styles() -> Hiding {
        Hiding::read(WORD_LIKE_STYLES.as_bytes(), 256).expect("styles read")
    }

    /// The edit path finds a fragment in the streamed text and edits the tree: both must
    /// read every paragraph the same way.
    #[test]
    fn streamed_text_equals_tree_text_for_every_paragraph() {
        let hiding = styles();
        let index = Index::build(WORD_LIKE.as_bytes(), 256, &hiding)
            .ok()
            .expect("indexes");
        assert_eq!(index.paragraphs.len(), 27);
        for paragraph in &index.paragraphs {
            let xml = &WORD_LIKE[paragraph.range.clone()];
            let tree = ParagraphTree::parse(xml, &index.scopes[paragraph.scope], index.word)
                .expect("parses");
            let read = tree.text(&hiding);
            assert_eq!(read.text.as_str(), &*paragraph.text, "{xml}");
            assert_eq!(read.hidden, paragraph.hidden, "{xml}");
        }
    }

    #[test]
    fn ranges_cover_whole_elements_after_a_byte_order_mark() {
        let xml = concat!(
            "\u{feff}<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:p><w:r><w:t>one</w:t></w:r></w:p><w:p/></w:body></w:document>"
        );
        let index = Index::build(xml.as_bytes(), 256, &Hiding::default())
            .ok()
            .expect("indexes");
        let ranges: Vec<&str> = index
            .paragraphs
            .iter()
            .map(|paragraph| &xml[paragraph.range.clone()])
            .collect();
        assert_eq!(ranges, ["<w:p><w:r><w:t>one</w:t></w:r></w:p>", "<w:p/>"]);
    }

    #[test]
    fn namespaces_declared_below_the_root_reach_the_paragraphs_under_them() {
        let xml = concat!(
            "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\">",
            "<w:body><w:tbl xmlns:x=\"urn:x\"><w:tr><w:tc><w:p x:a=\"1\"/></w:tc></w:tr></w:tbl>",
            "<w:p/></w:body></w:document>"
        );
        let index = Index::build(xml.as_bytes(), 256, &Hiding::default())
            .ok()
            .expect("indexes");
        let scope = |id: usize| &index.scopes[index.paragraphs[id].scope];
        assert!(
            scope(0)
                .iter()
                .any(|(prefix, uri)| prefix == "x" && uri == "urn:x")
        );
        assert!(!scope(1).iter().any(|(prefix, _)| prefix == "x"));
    }
}
