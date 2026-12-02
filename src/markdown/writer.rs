//! CommonMark events written straight into the body of a WordprocessingML document.
//!
//! The writer holds the containers open around the current block and the paragraph being
//! written, never a tree of the text: a paragraph opens on its first text and is written
//! as the text arrives. Quotes and list items become indentation and a table is written
//! row by row, so the XML is as deep for a nested quote as for a plain paragraph.

use std::collections::HashMap;

use pulldown_cmark::{Event, HeadingLevel, Tag, TagEnd};

use super::run::{Look, Runs};
use super::table::Table;
use crate::ParagraphStyle;

/// The indentation of one level of quote or list item, in twentieths of a point: a
/// quarter of an inch.
const INDENT: u32 = 360;
/// The deepest level indented: deeper content stays there, so that a hostile nesting
/// cannot push the text off the page.
const MAX_INDENT_LEVEL: u32 = 8;
/// The longest link address written as a hyperlink; a longer link keeps only its text.
/// Every use of a link looks its address up, and the bound keeps a text that uses one long
/// address many times linear in time.
const MAX_LINK_BYTES: usize = 2048;
/// What a relationship adds to the relationships part besides its address, at most.
const RELATIONSHIP_BYTES: usize = 160;
/// The number of the first link's relationship id: the styles part takes `rId1`.
pub(super) const FIRST_LINK: usize = 2;
/// The bar left of a quoted paragraph: grey, as GitHub draws it. Indentation alone made a
/// quote look like the rest of a list item.
const QUOTE_BAR: &str = r#"<w:left w:val="single" w:sz="18" w:space="8" w:color="A6A6A6"/>"#;
/// The line of a thematic break.
const RULE_LINE: &str = r#"<w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/>"#;

/// What the writer leaves: the main part's XML, the link addresses in the order of their
/// relationship ids, and the heading levels the text uses.
#[derive(Debug)]
pub(super) struct Written {
    pub(super) xml: String,
    pub(super) links: Vec<String>,
    pub(super) headings: [bool; 6],
}

/// The writer of a body, fed one event at a time.
#[derive(Debug)]
pub(super) struct Writer {
    out: String,
    /// The length of what `out` held before the first block.
    start: usize,
    containers: Vec<Container>,
    /// Quotes and list items open around the current block.
    level: u32,
    /// Quotes open around the current block.
    quotes: u32,
    paragraph: Option<Paragraph>,
    /// Inline marks open in the paragraph, the innermost last.
    marks: Vec<Mark>,
    /// Whether one of them is a hyperlink, which may not hold another.
    in_link: bool,
    table: Option<Table>,
    links: Links,
    headings: [bool; 6],
}

impl Writer {
    /// A writer whose output starts with `start`: the part's text before its first block.
    pub(super) fn new(start: &str) -> Self {
        Self {
            out: start.to_owned(),
            start: start.len(),
            containers: Vec::new(),
            level: 0,
            quotes: 0,
            paragraph: None,
            marks: Vec::new(),
            in_link: false,
            table: None,
            links: Links::default(),
            headings: [false; 6],
        }
    }

    /// Bytes of XML written so far.
    pub(super) fn len(&self) -> usize {
        self.out.len()
    }

    /// Bytes the relationships of the links take, at most.
    pub(super) fn links_len(&self) -> usize {
        self.links.bytes
    }

    pub(super) fn event(&mut self, event: Event<'_>) {
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::InlineHtml(html) if is_line_break(&html) => {
                self.paragraph().runs.line_break();
            }
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                self.text(&text, false);
            }
            Event::Code(text) => self.text(&text, true),
            Event::SoftBreak => self.text(" ", false),
            Event::HardBreak => self.paragraph().runs.line_break(),
            Event::Rule => {
                self.start_block();
                self.out.push_str("<w:p><w:pPr><w:pBdr>");
                if self.quotes > 0 {
                    self.out.push_str(QUOTE_BAR);
                }
                self.out.push_str(RULE_LINE);
                self.out.push_str("</w:pBdr>");
                let indent = self.indent();
                push_indent(&mut self.out, indent);
                self.out.push_str("</w:pPr></w:p>");
            }
            _ => {}
        }
    }

    /// Closes what is open and returns what was written. A body that is empty or ends with
    /// a table gets an empty paragraph, which Word expects there.
    pub(super) fn finish(mut self) -> Written {
        self.close_paragraph();
        if self.out.len() == self.start || self.out.ends_with("</w:tbl>") {
            self.out.push_str("<w:p/>");
        }
        Written {
            xml: self.out,
            links: self.links.addresses,
            headings: self.headings,
        }
    }

    fn start(&mut self, tag: Tag<'_>) {
        match tag {
            Tag::Paragraph | Tag::HtmlBlock => self.begin_paragraph(None),
            Tag::Heading { level, .. } => self.begin_paragraph(Some(heading_level(level))),
            Tag::BlockQuote(_) => {
                self.start_block();
                self.push_container(Container::Quote);
            }
            Tag::CodeBlock(_) => {
                self.start_block();
                let mut paragraph = self.new_paragraph();
                paragraph.look.mono = true;
                paragraph.write_start(&mut self.out, &mut self.headings);
                self.paragraph = Some(paragraph);
            }
            Tag::List(start) => {
                self.start_block();
                self.push_container(Container::List { next: start });
            }
            Tag::Item => {
                self.start_block();
                let marker = match self.containers.last_mut() {
                    Some(Container::List { next: Some(next) }) => {
                        let marker = Marker::Number(*next);
                        *next = next.saturating_add(1);
                        marker
                    }
                    _ => Marker::Bullet,
                };
                self.push_container(Container::Item {
                    marker: Some(marker),
                });
            }
            Tag::Table(alignments) => {
                self.start_block();
                // Word joins two tables that touch into one.
                if self.out.ends_with("</w:tbl>") {
                    self.out.push_str("<w:p/>");
                }
                let indent = self.indent();
                self.table = Some(Table::start(&mut self.out, &alignments, indent));
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some(table) = &mut self.table {
                    table.start_row(&mut self.out, matches!(tag, Tag::TableHead));
                }
            }
            Tag::TableCell => self.start_cell(),
            Tag::Emphasis => self.push_mark(|look| look.italic = true),
            Tag::Strong => self.push_mark(|look| look.bold = true),
            Tag::Strikethrough => self.push_mark(|look| look.strike = true),
            Tag::Link { dest_url, .. } => self.start_link(&dest_url),
            Tag::Image { .. } => self.push_mark(|_| {}),
            _ => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock | TagEnd::Heading(_) | TagEnd::CodeBlock => {
                self.close_paragraph();
            }
            TagEnd::BlockQuote(_) | TagEnd::List(_) => {
                self.close_paragraph();
                self.pop_container();
            }
            TagEnd::Item => {
                self.close_paragraph();
                // An item without text still shows its marker.
                self.flush_marker();
                self.pop_container();
            }
            TagEnd::Table => {
                if let Some(table) = self.table.take() {
                    table.end(&mut self.out);
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some(table) = &mut self.table {
                    table.end_row(&mut self.out);
                }
            }
            TagEnd::TableCell => {
                self.close_paragraph();
                if let Some(table) = &mut self.table {
                    table.end_cell(&mut self.out);
                }
            }
            TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Image => {
                self.marks.pop();
            }
            TagEnd::Link => self.end_link(),
            _ => {}
        }
    }

    fn text(&mut self, text: &str, code: bool) {
        self.paragraph();
        let mut look = self.look();
        look.mono |= code;
        let (out, paragraph) = self.written_paragraph();
        paragraph.runs.push(out, text, look);
    }

    /// The paragraph text goes into: the open one, or a new one, as in an item of a tight
    /// list, whose text comes without a paragraph around it.
    fn paragraph(&mut self) -> &mut Paragraph {
        if self.paragraph.is_none() {
            self.begin_paragraph(None);
        }
        self.paragraph.as_mut().expect("a paragraph was just begun")
    }

    /// The paragraph text goes into, written up to its content, and the output.
    fn written_paragraph(&mut self) -> (&mut String, &mut Paragraph) {
        self.paragraph();
        let paragraph = self.paragraph.as_mut().expect("a paragraph was just begun");
        paragraph.write_start(&mut self.out, &mut self.headings);
        (&mut self.out, paragraph)
    }

    /// Begins a paragraph or a heading; the marker of the item it starts goes first.
    fn begin_paragraph(&mut self, heading: Option<u8>) {
        self.close_paragraph();
        let mut paragraph = self.new_paragraph();
        paragraph.heading = heading;
        if let Some(marker) = self.take_marker() {
            paragraph.write_start(&mut self.out, &mut self.headings);
            let text = match marker {
                Marker::Bullet => "\u{2022} ".to_owned(),
                Marker::Number(number) => format!("{number}. "),
            };
            paragraph.runs.push(&mut self.out, &text, paragraph.look);
        }
        self.paragraph = Some(paragraph);
    }

    fn close_paragraph(&mut self) {
        let Some(mut paragraph) = self.paragraph.take() else {
            return;
        };
        paragraph.runs.close(&mut self.out);
        for mark in self.marks.drain(..).rev() {
            if mark.link.is_some() {
                self.out.push_str("</w:hyperlink>");
            }
        }
        self.in_link = false;
        if paragraph.written {
            paragraph.runs.finish(&mut self.out);
            self.out.push_str("</w:p>");
        }
    }

    /// Ends the paragraph before a block that is not one, and writes the marker of an item
    /// that starts with such a block in a paragraph of its own.
    fn start_block(&mut self) {
        self.close_paragraph();
        self.flush_marker();
    }

    fn flush_marker(&mut self) {
        if matches!(
            self.containers.last(),
            Some(Container::Item { marker: Some(_) })
        ) {
            self.begin_paragraph(None);
            self.close_paragraph();
        }
    }

    fn take_marker(&mut self) -> Option<Marker> {
        match self.containers.last_mut() {
            Some(Container::Item { marker }) => marker.take(),
            _ => None,
        }
    }

    fn push_container(&mut self, container: Container) {
        if matches!(container, Container::Quote | Container::Item { .. }) {
            self.level = self.level.saturating_add(1);
        }
        if matches!(container, Container::Quote) {
            self.quotes = self.quotes.saturating_add(1);
        }
        self.containers.push(container);
    }

    fn pop_container(&mut self) {
        let container = self.containers.pop();
        if matches!(container, Some(Container::Quote | Container::Item { .. })) {
            self.level = self.level.saturating_sub(1);
        }
        if matches!(container, Some(Container::Quote)) {
            self.quotes = self.quotes.saturating_sub(1);
        }
    }

    fn indent(&self) -> u32 {
        self.level.min(MAX_INDENT_LEVEL) * INDENT
    }

    /// A paragraph at the current indentation, with the bar of a quote when one is open.
    fn new_paragraph(&self) -> Paragraph {
        Paragraph::new(self.indent(), self.quotes > 0)
    }

    fn start_cell(&mut self) {
        self.close_paragraph();
        let Some(table) = &mut self.table else {
            return;
        };
        let (align, header) = table.start_cell(&mut self.out);
        // A table in a quote is indented as a whole, and its cells take no bar.
        let mut paragraph = Paragraph::new(0, false);
        paragraph.align = align;
        paragraph.look.bold = header;
        // A cell holds a paragraph even when it is empty.
        paragraph.write_start(&mut self.out, &mut self.headings);
        self.paragraph = Some(paragraph);
    }

    /// The look of text at this point: the innermost mark's, or the paragraph's.
    fn look(&self) -> Look {
        match (self.marks.last(), &self.paragraph) {
            (Some(mark), _) => mark.look,
            (None, Some(paragraph)) => paragraph.look,
            (None, None) => Look::default(),
        }
    }

    fn push_mark(&mut self, change: impl FnOnce(&mut Look)) {
        self.paragraph();
        let mut look = self.look();
        change(&mut look);
        self.marks.push(Mark { look, link: None });
    }

    /// Opens a hyperlink, or a plain mark for a link that cannot be one: an address of
    /// another scheme or too long, or a link inside another.
    fn start_link(&mut self, url: &str) {
        if self.in_link || url.len() > MAX_LINK_BYTES || !is_allowed_link(url) {
            return self.push_mark(|_| {});
        }
        self.in_link = true;
        let index = self.links.index(url);
        let (out, paragraph) = self.written_paragraph();
        paragraph.runs.close(out);
        out.push_str(r#"<w:hyperlink r:id="rId"#);
        out.push_str(&(index + FIRST_LINK).to_string());
        out.push_str(r#"" w:history="1">"#);
        let from = out.len();
        let mut look = self.look();
        look.link = true;
        self.marks.push(Mark {
            look,
            link: Some(Link { index, from }),
        });
    }

    /// Closes a hyperlink; one without text shows its address.
    fn end_link(&mut self) {
        let Some(Mark {
            look,
            link: Some(link),
        }) = self.marks.pop()
        else {
            return;
        };
        self.in_link = false;
        let Some(paragraph) = &mut self.paragraph else {
            return;
        };
        if self.out.len() == link.from {
            paragraph
                .runs
                .push(&mut self.out, &self.links.addresses[link.index], look);
        }
        paragraph.runs.close(&mut self.out);
        self.out.push_str("</w:hyperlink>");
    }
}

/// A container open around the current block.
#[derive(Debug)]
enum Container {
    Quote,
    /// A list, with the number of its next item when it is ordered.
    List {
        next: Option<u64>,
    },
    /// A list item, with its marker until a paragraph takes it.
    Item {
        marker: Option<Marker>,
    },
}

#[derive(Debug, Clone, Copy)]
enum Marker {
    Bullet,
    Number(u64),
}

/// The paragraph being written.
#[derive(Debug)]
struct Paragraph {
    /// Whether `<w:p>` and its properties are written: a paragraph is written on its first
    /// text, so that one without text leaves nothing behind.
    written: bool,
    look: Look,
    heading: Option<u8>,
    /// Whether it is in a quote, and takes the quote's bar.
    quoted: bool,
    indent: u32,
    align: Option<&'static str>,
    runs: Runs,
}

impl Paragraph {
    fn new(indent: u32, quoted: bool) -> Self {
        Self {
            written: false,
            look: Look::default(),
            heading: None,
            quoted,
            indent,
            align: None,
            runs: Runs::default(),
        }
    }

    /// Writes `<w:p>` and the paragraph's properties unless they are written, and records
    /// the heading level used.
    fn write_start(&mut self, out: &mut String, headings: &mut [bool; 6]) {
        if self.written {
            return;
        }
        self.written = true;
        out.push_str("<w:p>");
        let style = self
            .heading
            .and_then(ParagraphStyle::heading)
            .map(ParagraphStyle::usual_id);
        if style.is_none() && !self.quoted && self.indent == 0 && self.align.is_none() {
            return;
        }
        out.push_str("<w:pPr>");
        if let (Some(id), Some(level)) = (style, self.heading) {
            headings[usize::from(level) - 1] = true;
            out.push_str(r#"<w:pStyle w:val=""#);
            out.push_str(id);
            out.push_str(r#""/>"#);
        }
        if self.quoted {
            out.push_str("<w:pBdr>");
            out.push_str(QUOTE_BAR);
            out.push_str("</w:pBdr>");
        }
        push_indent(out, self.indent);
        if let Some(align) = self.align {
            out.push_str(r#"<w:jc w:val=""#);
            out.push_str(align);
            out.push_str(r#""/>"#);
        }
        out.push_str("</w:pPr>");
    }
}

/// An inline mark: the look of the text inside it, and for a hyperlink, where it is.
#[derive(Debug)]
struct Mark {
    look: Look,
    link: Option<Link>,
}

#[derive(Debug)]
struct Link {
    /// The index of its address among the links.
    index: usize,
    /// Where its content starts in the output.
    from: usize,
}

/// Link addresses, each given one relationship however often the text uses it.
#[derive(Debug, Default)]
struct Links {
    addresses: Vec<String>,
    indexes: HashMap<String, usize>,
    /// The bytes their relationships take, at most.
    bytes: usize,
}

impl Links {
    fn index(&mut self, url: &str) -> usize {
        if let Some(&index) = self.indexes.get(url) {
            return index;
        }
        let index = self.addresses.len();
        self.addresses.push(url.to_owned());
        self.indexes.insert(url.to_owned(), index);
        // Escaped for an attribute, an address grows at most sixfold (`"` is `&quot;`).
        self.bytes += 6 * url.len() + RELATIONSHIP_BYTES;
        index
    }
}

fn push_indent(out: &mut String, indent: u32) {
    if indent > 0 {
        out.push_str(r#"<w:ind w:left=""#);
        out.push_str(&indent.to_string());
        out.push_str(r#""/>"#);
    }
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// Whether inline HTML is a line break: `<br>`, `<br/>` or `<br />`, in any case. Models
/// write it in table cells, where Markdown has no other way to break a line; any other
/// HTML stays text.
fn is_line_break(html: &str) -> bool {
    html.get(..3)
        .is_some_and(|tag| tag.eq_ignore_ascii_case("<br"))
        && matches!(html[3..].trim_start(), ">" | "/>")
}

/// Whether a link goes to the web or to mail: any other scheme, such as `file:` or
/// `javascript:`, keeps only its text.
fn is_allowed_link(url: &str) -> bool {
    let url = url.trim_start();
    ["http://", "https://", "mailto:"].iter().any(|scheme| {
        url.get(..scheme.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(scheme))
    })
}
