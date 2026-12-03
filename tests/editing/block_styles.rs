//! The paragraph style each block of the outline reports: the style its `w:pStyle` names
//! or the default one, with its id, its name and the built-in style of that name, as
//! opened, after the edits that change it, and against the markup of every fixture and
//! corpus document.

use std::collections::HashMap;

use docxee::{Address, BlockKind, Document, Edit, ParagraphStyle};
use quick_xml::events::{BytesStart, Event};
use quick_xml::name::ResolveResult;
use quick_xml::{NsReader, XmlVersion};

use crate::compare;
use crate::fixture;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// What a block reports: its style's id, name and built-in style.
type Reported = Option<(String, Option<String>, Option<ParagraphStyle>)>;

fn heading(level: u8) -> ParagraphStyle {
    ParagraphStyle::heading(level).expect("a heading level")
}

/// Every block's address with what it reports.
fn outline(document: &Document) -> Vec<(String, Reported)> {
    document
        .blocks()
        .map(|block| {
            let style = block.style().map(|style| {
                let name = style.name().map(str::to_owned);
                (style.id().to_owned(), name, style.builtin())
            });
            (block.address().to_string(), style)
        })
        .collect()
}

/// What the block at `address` reports.
fn style(document: &Document, address: &str) -> Reported {
    let address = parse(address);
    let block = document.blocks().find(|block| block.address() == &address);
    let block = block.unwrap_or_else(|| panic!("{address} is a block"));
    block.style().map(|style| {
        let name = style.name().map(str::to_owned);
        (style.id().to_owned(), name, style.builtin())
    })
}

fn reported(id: &str, name: Option<&str>, builtin: Option<ParagraphStyle>) -> Reported {
    Some((id.to_owned(), name.map(str::to_owned), builtin))
}

/// Styles whose ids are translated, whose names are built-in in any case, custom, given
/// with aliases or in another language, missing, doubled or of another type, and one
/// without an id, whose name belongs to no other style.
const STYLES: &str = concat!(
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Standard"><w:name w:val="Normal"/></w:style>"#,
    r#"<w:style w:type="paragraph"><w:name w:val="heading 5"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Überschrift2"><w:name w:val="heading 2"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Heading3"><w:name w:val="HEADING 3"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="BodyText"><w:name w:val="Body Text"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1,H1"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Zagolovok"><w:name w:val="Заголовок 1"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Unnamed"/>"#,
    r#"<w:style w:styleId="Untyped"><w:name w:val="Quote"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="TwoNames"><w:name w:val="caption"/><w:name w:val="Title"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Spoken"><w:name x:val="Title"/></w:style>"#,
    r#"<w:style w:type="character" w:styleId="CharacterOnly"><w:name w:val="heading 4"/></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Twin"><w:name w:val="Hidden twin"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Twin"><w:name w:val="Shown twin"/></w:style>"#
);

/// A paragraph reading `text` whose properties are `properties`.
fn paragraph(properties: &str, text: &str) -> String {
    format!(r#"<w:p>{properties}<w:r><w:t>{text}</w:t></w:r></w:p>"#)
}

fn styled(id: &str, text: &str) -> String {
    paragraph(&format!(r#"<w:pPr><w:pStyle w:val="{id}"/></w:pPr>"#), text)
}

/// A paragraph reports the style its `w:pStyle` names by the id the styles part gives it,
/// its first name and the built-in style of that name; one without a `w:pStyle`, or naming
/// a style the styles part lacks as a paragraph style, reports the default paragraph style,
/// as Word shows it. Of two styles of one id, the one that decides what the paragraph hides
/// is the one reported.
#[test]
fn a_paragraph_reports_the_style_that_applies_by_id_name_and_builtin_name() {
    let normal = reported("Standard", Some("Normal"), Some(ParagraphStyle::Normal));
    let cases = [
        (paragraph("", "plain"), normal.clone()),
        (
            styled("Überschrift2", "translated id"),
            reported("Überschrift2", Some("heading 2"), Some(heading(2))),
        ),
        (
            styled("Heading3", "upper-case name"),
            reported("Heading3", Some("HEADING 3"), Some(heading(3))),
        ),
        (
            styled("BodyText", "custom"),
            reported("BodyText", Some("Body Text"), None),
        ),
        (
            styled("H1", "aliases"),
            reported("H1", Some("heading 1,H1"), None),
        ),
        (
            styled("Zagolovok", "localized"),
            reported("Zagolovok", Some("Заголовок 1"), None),
        ),
        (
            styled("Unnamed", "unnamed"),
            reported("Unnamed", None, None),
        ),
        (
            styled("Untyped", "untyped"),
            reported("Untyped", Some("Quote"), Some(ParagraphStyle::Quote)),
        ),
        (
            styled("TwoNames", "two names"),
            reported("TwoNames", Some("caption"), Some(ParagraphStyle::Caption)),
        ),
        (
            styled("Spoken", "name outside the namespace"),
            reported("Spoken", None, None),
        ),
        (styled("CharacterOnly", "character style"), normal.clone()),
        (styled("Missing", "missing"), normal.clone()),
        (styled("", "empty id"), normal.clone()),
        (
            paragraph("<w:pPr><w:pStyle/></w:pPr>", "no value"),
            normal.clone(),
        ),
        (
            styled("Twin", "shown"),
            reported("Twin", Some("Shown twin"), None),
        ),
    ];
    let body: String = cases.iter().map(|(xml, _)| xml.as_str()).collect();
    let document =
        Document::open(fixture::with_body(&body, Some(STYLES), "styles.xml")).expect("opens");
    let expected: Vec<(String, Reported)> = cases
        .iter()
        .enumerate()
        .map(|(index, (_, style))| (format!("p{}", index + 1), style.clone()))
        .collect();
    assert_eq!(outline(&document), expected);
    assert!(
        !document.has_hidden_text(),
        "the twin reported is the one that hides nothing"
    );
}

/// Without a styles part no style applies, and without a default paragraph style only a
/// style the paragraph names does.
#[test]
fn without_a_styles_part_or_a_default_style_a_paragraph_may_report_none() {
    let document = Document::open(fixture::textutil("report-en.docx")).expect("opens");
    assert!(document.blocks().all(|block| block.style().is_none()));

    let body = [
        paragraph("", "plain"),
        styled("Missing", "missing"),
        styled("BodyText", "custom"),
    ]
    .concat();
    let styles =
        r#"<w:style w:type="paragraph" w:styleId="BodyText"><w:name w:val="Body Text"/></w:style>"#;
    let document =
        Document::open(fixture::with_body(&body, Some(styles), "styles.xml")).expect("opens");
    assert_eq!(
        outline(&document),
        [
            ("p1".to_owned(), None),
            ("p2".to_owned(), None),
            (
                "p3".to_owned(),
                reported("BodyText", Some("Body Text"), None)
            ),
        ]
    );
}

/// Only a paragraph has a style; paragraphs in cells, nested tables, content controls and
/// custom XML have theirs.
#[test]
fn only_paragraphs_report_a_style_wherever_they_sit() {
    let body = concat!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="Überschrift2"/></w:pPr></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="BodyText"/></w:pPr></w:p></w:tc></w:tr></w:tbl>"#,
        r#"<w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:sdt><w:sdtContent><w:p><w:pPr><w:pStyle w:val="Untyped"/></w:pPr></w:p></w:sdtContent></w:sdt>"#,
        r#"<w:customXml w:element="clause"><w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr></w:p></w:customXml>"#
    );
    let document =
        Document::open(fixture::with_body(body, Some(STYLES), "styles.xml")).expect("opens");
    let normal = reported("Standard", Some("Normal"), Some(ParagraphStyle::Normal));
    assert_eq!(
        outline(&document),
        [
            ("t1", None),
            ("t1.r1", None),
            ("t1.r1.c1", None),
            (
                "t1.r1.c1.p1",
                reported("Überschrift2", Some("heading 2"), Some(heading(2)))
            ),
            ("t1.r1.c1.t1", None),
            ("t1.r1.c1.t1.r1", None),
            ("t1.r1.c1.t1.r1.c1", None),
            (
                "t1.r1.c1.t1.r1.c1.p1",
                reported("BodyText", Some("Body Text"), None)
            ),
            ("t1.r1.c1.p2", normal),
            ("sdt1", None),
            (
                "sdt1.p1",
                reported("Untyped", Some("Quote"), Some(ParagraphStyle::Quote))
            ),
            (
                "p1",
                reported("Heading3", Some("HEADING 3"), Some(heading(3)))
            ),
        ]
        .map(|(address, style)| (address.to_owned(), style))
    );
}

/// A strict document names its styles and their properties in the strict namespace, and
/// reads as a transitional one does.
#[test]
fn a_strict_document_reports_its_styles() {
    let body = [paragraph("", "plain"), styled("Überschrift2", "heading")].concat();
    let transitional = fixture::with_body(&body, Some(STYLES), "styles.xml");
    let parts = compare::parts(&transitional);
    let strict = |name: &str| {
        String::from_utf8(parts[name].clone())
            .expect("UTF-8")
            .replace(W, W_STRICT)
    };
    let bytes = fixture::with_part(
        &transitional,
        "word/document.xml",
        strict("word/document.xml").as_bytes(),
    );
    let bytes = fixture::with_part(
        &bytes,
        "word/styles.xml",
        strict("word/styles.xml").as_bytes(),
    );
    let mut document = Document::open(bytes).expect("opens");
    assert_eq!(
        outline(&document),
        [
            (
                "p1".to_owned(),
                reported("Standard", Some("Normal"), Some(ParagraphStyle::Normal))
            ),
            (
                "p2".to_owned(),
                reported("Überschrift2", Some("heading 2"), Some(heading(2)))
            ),
        ]
    );
    document
        .set_paragraph_style(&parse("p1"), ParagraphStyle::Subtitle)
        .expect("adds the subtitle");
    document
        .set_paragraph_style(&parse("p2"), heading(3))
        .expect("finds the heading");
    assert_eq!(
        style(&document, "p1"),
        reported("Subtitle", Some("Subtitle"), Some(ParagraphStyle::Subtitle))
    );
    assert_eq!(
        style(&document, "p2"),
        reported("Heading3", Some("HEADING 3"), Some(heading(3)))
    );
    assert_reopens_alike(&document);
}

/// Setting a style shows in the outline at once, whether the style was found by its name
/// or added, on a paragraph, a content control's paragraphs or a cell's, and the saved
/// document reports the same. An edit that changes no properties keeps the style.
#[test]
fn a_style_set_shows_at_once_and_after_reopening() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let title = reported("Title", Some("Title"), Some(ParagraphStyle::Title));
    let normal = reported("Normal", Some("Normal"), Some(ParagraphStyle::Normal));
    assert_eq!(style(&document, "p1"), title);
    assert_eq!(style(&document, "p2"), normal);

    document
        .set_paragraph_style(&parse("p2"), heading(1))
        .expect("adds the heading");
    document
        .set_paragraph_style(&parse("p3"), ParagraphStyle::Title)
        .expect("finds the title");
    document
        .set_paragraph_style(&parse("sdt1"), ParagraphStyle::Quote)
        .expect("adds the quote");
    document
        .set_paragraph_style(&parse("t1.r2.c1"), heading(1))
        .expect("finds the heading added");
    document
        .replace_text(&parse("p2"), "15 days", "30 days")
        .expect("replaces");
    let heading = reported("Heading1", Some("heading 1"), Some(heading(1)));
    let quote = reported("Quote", Some("Quote"), Some(ParagraphStyle::Quote));
    for (address, expected) in [
        ("p1", &title),
        ("p2", &heading),
        ("p3", &title),
        ("p4", &normal),
        ("sdt1.p1", &quote),
        ("sdt1.p2", &quote),
        ("t1.r2.c1.p1", &heading),
        ("t1.r2.c2.p1", &normal),
    ] {
        assert_eq!(&style(&document, address), expected, "{address}");
    }
    assert_reopens_alike(&document);
}

/// A style found by its name is reported as the styles part names it, whatever its id
/// and the case of its name.
#[test]
fn a_style_found_by_its_name_is_reported_as_the_styles_part_names_it() {
    let mut document = Document::open(fixture::with_body(
        &paragraph("", "text"),
        Some(STYLES),
        "styles.xml",
    ))
    .expect("opens");
    document
        .set_paragraph_style(&parse("p1"), heading(3))
        .expect("sets");
    assert_eq!(
        style(&document, "p1"),
        reported("Heading3", Some("HEADING 3"), Some(heading(3)))
    );
    document
        .set_paragraph_style(&parse("p1"), heading(2))
        .expect("sets");
    assert_eq!(
        style(&document, "p1"),
        reported("Überschrift2", Some("heading 2"), Some(heading(2)))
    );
}

/// A batch reaches blocks by their addresses in the base revision; the styles it sets are
/// those of the blocks it meant. A refused batch, or a refused edit, leaves every style
/// as it was: that of a paragraph it deleted, and that of one it gave a style it added.
#[test]
fn batches_set_styles_on_the_blocks_they_meant_and_undo_them_when_refused() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let before = outline(&document);
    let base = document.revision();
    for edits in [
        [
            Edit::set_paragraph_style(parse("p2"), heading(2)),
            Edit::set_paragraph_style(parse("p1"), ParagraphStyle::Quote),
            Edit::set_paragraph_style(parse("t1"), heading(2)),
        ],
        [
            Edit::delete_block(parse("p1")),
            Edit::set_paragraph_style(parse("p3"), heading(2)),
            Edit::set_paragraph_style(parse("p1"), ParagraphStyle::Quote),
        ],
    ] {
        assert!(document.apply(base, &edits).is_err());
        assert_eq!(outline(&document), before);
    }
    let refused = document.set_paragraph_style(&parse("t1.r4.c1"), heading(2));
    assert!(refused.is_err(), "the cell holds a table");
    assert_eq!(outline(&document), before);

    let text = document.block_text(&parse("p3")).expect("p3");
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p1")),
                Edit::set_paragraph_style(parse("p3"), heading(2)),
                Edit::set_paragraph_style(parse("p2"), ParagraphStyle::Title),
                Edit::set_paragraph_style(parse("t1.r1"), ParagraphStyle::Quote),
            ],
        )
        .expect("applies");
    assert_eq!(document.block_text(&parse("p2")).as_deref(), Some(&*text));
    assert_eq!(
        style(&document, "p1"),
        reported("Title", Some("Title"), Some(ParagraphStyle::Title))
    );
    assert_eq!(
        style(&document, "p2"),
        reported("Heading2", Some("heading 2"), Some(heading(2)))
    );
    let quote = reported("Quote", Some("Quote"), Some(ParagraphStyle::Quote));
    for cell in ["t1.r1.c1.p1", "t1.r1.c2.p1", "t1.r1.c3.p1"] {
        assert_eq!(style(&document, cell), quote, "{cell}");
    }
    assert_reopens_alike(&document);
}

/// Blocks inserted from Markdown report the styles they were written in: a heading the
/// document's style of that name, found or added, and other paragraphs the default one.
#[cfg(feature = "markdown")]
#[test]
fn inserted_blocks_report_the_styles_they_were_written_in() {
    use docxee::Position;

    let mut document = Document::open(fixture::word_like()).expect("opens");
    let inserted = document
        .insert_markdown(&parse("p1"), Position::After, "# One\n\nText\n\n## Two")
        .expect("inserts");
    let addresses: Vec<String> = inserted.iter().map(ToString::to_string).collect();
    assert_eq!(addresses, ["p2", "p3", "p4"]);
    let normal = reported("Normal", Some("Normal"), Some(ParagraphStyle::Normal));
    assert_eq!(
        style(&document, "p2"),
        reported("Heading1", Some("heading 1"), Some(heading(1)))
    );
    assert_eq!(style(&document, "p3"), normal);
    assert_eq!(
        style(&document, "p4"),
        reported("Heading2", Some("heading 2"), Some(heading(2)))
    );
    document
        .insert_markdown(&parse("t1.r1.c1.p1"), Position::Before, "### Three")
        .expect("inserts in a cell");
    assert_eq!(
        style(&document, "t1.r1.c1.p1"),
        reported("Heading3", Some("heading 3"), Some(heading(3)))
    );
    assert_reopens_alike(&document);

    // In a batch, by base addresses, and undone with the batch when it is refused.
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    let before = outline(&document);
    let refused = document.apply(
        base,
        &[
            Edit::insert_markdown(parse("p2"), Position::Before, "# Added"),
            Edit::set_paragraph_style(parse("p3"), heading(4)),
            Edit::set_paragraph_style(parse("t1"), heading(4)),
        ],
    );
    assert!(refused.is_err());
    assert_eq!(outline(&document), before);
    document
        .apply(
            base,
            &[
                Edit::insert_markdown(parse("p2"), Position::Before, "# Added"),
                Edit::set_paragraph_style(parse("p3"), heading(4)),
            ],
        )
        .expect("applies");
    assert_eq!(
        style(&document, "p2"),
        reported("Heading1", Some("heading 1"), Some(heading(1)))
    );
    assert_eq!(
        style(&document, "p4"),
        reported("Heading4", Some("heading 4"), Some(heading(4)))
    );
    assert_reopens_alike(&document);
}

/// A new row's paragraphs report the style of the first paragraph of each of their
/// template's cells, as the template has it when the row is copied, alone or in a batch;
/// a refused batch takes the row out again.
#[test]
fn a_new_row_reports_the_styles_its_template_names() {
    use docxee::Position;

    let mut document = Document::open(fixture::word_like()).expect("opens");
    let first = reported("Heading1", Some("heading 1"), Some(heading(1)));
    let normal = reported("Normal", Some("Normal"), Some(ParagraphStyle::Normal));
    let quote = reported("Quote", Some("Quote"), Some(ParagraphStyle::Quote));
    document
        .set_paragraph_style(&parse("t1.r2.c1"), heading(1))
        .expect("adds the heading");
    let row = document
        .insert_row(&parse("t1.r2"), Position::After)
        .expect("inserts");
    assert_eq!(row, parse("t1.r3"));
    assert_eq!(style(&document, "t1.r3.c1.p1"), first);
    assert_eq!(style(&document, "t1.r3.c2.p1"), normal);
    assert_reopens_alike(&document);

    let base = document.revision();
    let before = outline(&document);
    let refused = document.apply(
        base,
        &[
            Edit::set_paragraph_style(parse("t1.r3.c2"), ParagraphStyle::Quote),
            Edit::insert_row(parse("t1.r3"), Position::Before),
            Edit::set_paragraph_style(parse("t1"), heading(4)),
        ],
    );
    assert!(refused.is_err());
    assert_eq!(outline(&document), before);
    document
        .apply(
            base,
            &[
                Edit::set_paragraph_style(parse("t1.r3.c2"), ParagraphStyle::Quote),
                Edit::insert_row(parse("t1.r3"), Position::Before),
            ],
        )
        .expect("applies");
    for (address, expected) in [
        ("t1.r3.c1.p1", &first),
        ("t1.r3.c2.p1", &quote),
        ("t1.r4.c1.p1", &first),
        ("t1.r4.c2.p1", &quote),
    ] {
        assert_eq!(&style(&document, address), expected, "{address}");
    }
    assert_reopens_alike(&document);
}

/// Every paragraph of every fixture and corpus document reports the style its markup
/// names, read here with another parser: the `w:val` of the first `w:pStyle` of a `w:pPr`
/// that is the paragraph's first child, when the styles part has a paragraph style of
/// that id, and otherwise the default paragraph style, with the first `w:name` of either.
#[test]
fn every_paragraph_reports_the_style_its_markup_names() {
    let mut named = 0;
    for (name, bytes) in fixture::all() {
        let Ok(document) = Document::open(bytes.as_slice()) else {
            continue;
        };
        let parts = compare::parts(&bytes);
        let main = document.main_part_name().to_owned();
        let styles = styles_part(&parts, &main).map(|part| read_styles(&parts[&part]));
        let written = written_styles(&parts[&main]);
        let reported: Vec<Option<(String, Option<String>)>> = document
            .blocks()
            .filter(|block| block.kind() == BlockKind::Paragraph)
            .map(|block| {
                block
                    .style()
                    .map(|style| (style.id().to_owned(), style.name().map(str::to_owned)))
            })
            .collect();
        assert_eq!(reported.len(), written.len(), "{name}: paragraphs");
        for (index, (reported, written)) in reported.iter().zip(&written).enumerate() {
            let expected = styles
                .as_ref()
                .and_then(|styles| styles.applied(written.as_deref()));
            assert_eq!(
                reported, &expected,
                "{name}: paragraph {index}, {written:?}"
            );
        }
        named += written.iter().flatten().count();
    }
    assert!(named > 0, "some paragraph names a style");
}

/// The paragraph styles of a styles part, read with quick-xml.
struct ReadStyles {
    /// Every paragraph style with an id, the last of an id, with its first name.
    names: HashMap<String, Option<String>>,
    /// The id of the first paragraph style that is the default, `None` when it has none.
    default: Option<String>,
}

impl ReadStyles {
    fn applied(&self, id: Option<&str>) -> Option<(String, Option<String>)> {
        let id = id
            .filter(|id| self.names.contains_key(*id))
            .or(self.default.as_deref())?;
        Some((id.to_owned(), self.names.get(id)?.clone()))
    }
}

fn read_styles(xml: &[u8]) -> ReadStyles {
    let mut reader = NsReader::from_str(std::str::from_utf8(xml).expect("UTF-8"));
    let mut names = HashMap::new();
    // The id of the first paragraph style that is the default, once there is one.
    let mut default: Option<Option<String>> = None;
    let mut path: Vec<String> = Vec::new();
    // The style being read: its id, if a paragraph style, and whether it has had a name.
    let mut current: Option<(Option<String>, bool)> = None;
    loop {
        let (resolved, event) = reader.read_resolved_event().expect("styles parse");
        let (element, empty) = match &event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(_) => {
                path.pop();
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let local = word_local(&resolved, element);
        let value = |name: &str| word_attribute(&reader, element, name);
        match (path.join("/").as_str(), local.as_str()) {
            ("styles", "style") => {
                let paragraph = matches!(value("type").as_deref(), None | Some("paragraph"));
                let id = value("styleId").filter(|_| paragraph);
                if let Some(id) = &id {
                    names.insert(id.clone(), None);
                }
                let on = value("default")
                    .is_some_and(|on| !matches!(on.as_str(), "0" | "false" | "off"));
                if paragraph && on && default.is_none() {
                    default = Some(id.clone());
                }
                current = Some((id, false));
            }
            ("styles/style", "name") => {
                if let Some((Some(id), named)) = &mut current
                    && !*named
                {
                    *named = true;
                    names.insert(id.clone(), value("val"));
                }
            }
            _ => {}
        }
        if !empty {
            path.push(local);
        }
    }
    ReadStyles {
        names,
        default: default.flatten(),
    }
}

/// The `w:pStyle` each paragraph of the outline names, in document order: every `w:p` of
/// the first body that no other `w:p` holds, and that only tables, rows, cells, content
/// controls and custom XML hold.
fn written_styles(xml: &[u8]) -> Vec<Option<String>> {
    let mut reader = NsReader::from_str(std::str::from_utf8(xml).expect("UTF-8"));
    let mut written = Vec::new();
    let mut path: Vec<String> = Vec::new();
    let mut bodies = 0;
    // The paragraph being read: its depth, and whether its first child has been seen.
    let mut paragraph: Option<(usize, bool)> = None;
    let mut properties: Option<usize> = None;
    loop {
        let (resolved, event) = reader.read_resolved_event().expect("the main part parses");
        let (element, empty) = match &event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(_) => {
                let depth = path.len();
                path.pop();
                if properties == Some(depth) {
                    properties = None;
                }
                if paragraph.is_some_and(|(at, _)| at == depth) {
                    paragraph = None;
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let local = word_local(&resolved, element);
        let depth = path.len() + 1;
        match &mut paragraph {
            None if local == "p" && bodies == 1 && in_blocks(&path) => {
                written.push(None);
                paragraph = Some((depth, false));
            }
            Some((at, first)) if depth == *at + 1 => {
                if !std::mem::replace(first, true) && local == "pPr" && !empty {
                    properties = Some(depth);
                }
            }
            Some(_) if properties.is_some_and(|at| depth == at + 1) && local == "pStyle" => {
                properties = None;
                *written.last_mut().expect("a paragraph") = word_attribute(&reader, element, "val");
            }
            _ => {}
        }
        if local == "body" && path.len() == 1 {
            bodies += 1;
        }
        if empty {
            if paragraph.is_some_and(|(at, _)| at == depth) {
                paragraph = None;
            }
        } else {
            path.push(local);
        }
    }
    written
}

/// Whether a `w:p` under `path` is a block: under the body, through tables, rows, cells,
/// content controls and custom XML only.
fn in_blocks(path: &[String]) -> bool {
    path.len() >= 2
        && path[1] == "body"
        && path[2..].iter().all(|local| {
            matches!(
                local.as_str(),
                "tbl" | "tr" | "tc" | "sdt" | "sdtContent" | "customXml"
            )
        })
}

/// The local name of a WordprocessingML element, transitional or strict, and an empty
/// string for any other.
fn word_local(resolved: &ResolveResult<'_>, element: &BytesStart<'_>) -> String {
    if is_word(resolved) {
        element.local_name().as_ref().to_owned()
    } else {
        String::new()
    }
}

fn is_word(resolved: &ResolveResult<'_>) -> bool {
    matches!(resolved, ResolveResult::Bound(namespace) if namespace.0 == W || namespace.0 == W_STRICT)
}

/// The value of the WordprocessingML attribute `local` of `element`.
fn word_attribute(
    reader: &NsReader<&[u8]>,
    element: &BytesStart<'_>,
    local: &str,
) -> Option<String> {
    element.attributes().flatten().find_map(|attribute| {
        let (resolved, name) = reader.resolver().resolve_attribute(attribute.key);
        (is_word(&resolved) && name.as_ref() == local).then(|| {
            attribute
                .normalized_value(XmlVersion::Implicit1_0)
                .expect("an attribute value")
                .into_owned()
        })
    })
}

/// The name of the styles part the relationships of part `main` name.
fn styles_part(parts: &std::collections::BTreeMap<String, Vec<u8>>, main: &str) -> Option<String> {
    let (directory, file) = main.rsplit_once('/').unwrap_or(("", main));
    let relationships = format!("{directory}/_rels/{file}.rels");
    let xml = std::str::from_utf8(parts.get(&relationships)?).expect("UTF-8");
    let mut reader = NsReader::from_str(xml);
    loop {
        match reader.read_event().expect("relationships parse") {
            Event::Start(element) | Event::Empty(element)
                if element.local_name().as_ref() == "Relationship" =>
            {
                let value = |name: &str| {
                    element.attributes().flatten().find_map(|attribute| {
                        (attribute.key.as_ref() == name).then(|| {
                            attribute
                                .normalized_value(XmlVersion::Implicit1_0)
                                .expect("a value")
                                .into_owned()
                        })
                    })
                };
                if value("Type").is_some_and(|kind| kind.ends_with("/styles")) {
                    let target = value("Target")?;
                    return Some(match target.strip_prefix('/') {
                        Some(absolute) => absolute.to_owned(),
                        None => format!("{directory}/{target}"),
                    });
                }
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// Saves `document`, opens it again and checks that every block reports what it did.
fn assert_reopens_alike(document: &Document) {
    let saved = document.save().expect("saves");
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(document));
}

fn parse(text: &str) -> Address {
    text.parse().expect("an address")
}
