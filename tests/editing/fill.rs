//! Filling an empty paragraph or cell with text: where the run goes, what it is formatted
//! as, what an empty block may hold, and what is refused.

use std::ops::Range;

use docxee::{Address, BatchError, BlockKind, Document, Edit, EditError, Limits, ParagraphStyle};
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::compare::{self, Status};
use crate::fixture;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// Styles that hide text: a character style and a paragraph style.
const HIDING_STYLES: &str = concat!(
    r#"<w:style w:type="character" w:styleId="Secret"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>"#,
);

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(HIDING_STYLES), "styles.xml")).expect("opens")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}

fn main_xml(docx: &[u8]) -> String {
    let bytes = compare::parts(docx)
        .remove("word/document.xml")
        .expect("a main part");
    String::from_utf8(bytes).expect("UTF-8")
}

/// What lies inside the body of a document made by [`fixture::with_body`].
fn body(xml: &str) -> &str {
    let start = xml.find("<w:body>").expect("a body") + "<w:body>".len();
    let end = xml.find("</w:body>").expect("the body ends");
    &xml[start..end]
}

fn saved_body(document: &Document) -> String {
    body(&main_xml(&document.save().expect("saves"))).to_owned()
}

/// The code of a refusal, after checking that it left the document as it was.
fn refused(document: &mut Document, address: &str, text: &str) -> &'static str {
    let revision = document.revision();
    let error = document
        .fill_text(&parse(address), text)
        .expect_err("refused");
    assert!(!document.is_edited(), "{error}");
    assert_eq!(document.revision(), revision);
    if let Some(at) = error.address() {
        assert_eq!(at, &parse(address));
    }
    error.code()
}

/// The text of every paragraph block, by address, as a reader of the document sees it.
fn paragraphs(document: &Document) -> Vec<(String, String)> {
    document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Paragraph)
        .map(|block| (block.address().to_string(), block.text().into_owned()))
        .collect()
}

/// The common example: an empty paragraph, bare or with properties, takes a run at its
/// end; every other byte of the package stays, and the document reads back the text.
#[test]
fn an_empty_paragraph_takes_a_run_at_its_end_and_nothing_else_changes() {
    let bytes = fixture::with_body(
        concat!(
            r#"<w:p><w:r><w:t>Name:</w:t></w:r></w:p><w:p/>"#,
            r#"<w:p w:rsidR="00A1"><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#,
            r#"<w:p><w:r><w:t>Signed.</w:t></w:r></w:p>"#,
        ),
        Some(""),
        "styles.xml",
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document.fill_text(&parse("p2"), "Ann Lee").expect("fills");
    document.fill_text(&parse("p3"), "Kazan").expect("fills");
    let saved = document.save().expect("saves");
    assert_eq!(
        body(&main_xml(&saved)),
        concat!(
            r#"<w:p><w:r><w:t>Name:</w:t></w:r></w:p><w:p><w:r><w:t>Ann Lee</w:t></w:r></w:p>"#,
            r#"<w:p w:rsidR="00A1"><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>Kazan</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>Signed.</w:t></w:r></w:p>"#,
        )
    );
    for (name, status) in compare::compare(&bytes, &saved) {
        if name != "word/document.xml" {
            assert_eq!(status, Status::Same, "{name}");
        }
    }
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(reopened.text(), "Name:\nAnn Lee\nKazan\nSigned.");
    assert_eq!(reopened.text(), document.text());
}

/// A cell takes the text in its first paragraph, whether the address names the cell or
/// that paragraph; the other empty paragraphs of the cell stay as they are.
#[test]
fn a_cell_takes_the_text_in_its_first_paragraph() {
    let mut document = open(concat!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="0"/></w:tcPr><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Date</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:p><w:pPr><w:jc w:val="right"/></w:pPr></w:p><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Place</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:p/>"#,
    ));
    document
        .fill_text(&parse("t1.r1.c2"), "Ann")
        .expect("fills");
    document
        .fill_text(&parse("t1.r2.c2"), "1 December")
        .expect("fills");
    document
        .fill_text(&parse("t1.r3.c2.p1"), "Kazan")
        .expect("fills");
    assert_eq!(
        document.block_text(&parse("t1.r1.c2")).as_deref(),
        Some("Ann")
    );
    assert_eq!(
        document.block_text(&parse("t1.r2.c2")).as_deref(),
        Some("1 December\n")
    );
    assert_eq!(
        saved_body(&document),
        concat!(
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc>"#,
            r#"<w:tc><w:tcPr><w:tcW w:w="0"/></w:tcPr><w:p><w:r><w:t>Ann</w:t></w:r></w:p></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>Date</w:t></w:r></w:p></w:tc>"#,
            r#"<w:tc><w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>1 December</w:t></w:r></w:p><w:p/></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:p><w:r><w:t>Place</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>Kazan</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
            r#"<w:p/>"#,
        )
    );
}

/// The run is formatted as the paragraph mark, as Word formats text typed into an empty
/// paragraph, but the elements that record the mark's own revisions stay with the mark:
/// copied, they would make the text a tracked insertion or a formatting change nobody
/// made. A mark that is the destination of a move, with nothing else, gives a run without
/// properties.
#[test]
fn the_run_takes_the_marks_properties_without_its_revisions() {
    let mut document = open(concat!(
        r#"<w:p><w:pPr><w:jc w:val="left"/><w:rPr>"#,
        r#"<w:ins w:id="1" w:author="A" w:date="2026-12-01T00:00:00Z"/>"#,
        r#"<w:rFonts w:ascii="Arial"/><w:b/><w:sz w:val="28"/><x:glow/>"#,
        r#"<w:rPrChange w:id="2" w:author="A"><w:rPr/></w:rPrChange>"#,
        r#"</w:rPr></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:moveTo w:id="3" w:author="A"/></w:rPr></w:pPr></w:p>"#,
    ));
    document.fill_text(&parse("p1"), "Total").expect("fills");
    document.fill_text(&parse("p2"), "Plain").expect("fills");
    assert_eq!(
        saved_body(&document),
        concat!(
            r#"<w:p><w:pPr><w:jc w:val="left"/><w:rPr>"#,
            r#"<w:ins w:id="1" w:author="A" w:date="2026-12-01T00:00:00Z"/>"#,
            r#"<w:rFonts w:ascii="Arial"/><w:b/><w:sz w:val="28"/><x:glow/>"#,
            r#"<w:rPrChange w:id="2" w:author="A"><w:rPr/></w:rPrChange>"#,
            r#"</w:rPr></w:pPr>"#,
            r#"<w:r><w:rPr><w:rFonts w:ascii="Arial"/><w:b/><w:sz w:val="28"/><x:glow/></w:rPr><w:t>Total</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:rPr><w:moveTo w:id="3" w:author="A"/></w:rPr></w:pPr>"#,
            r#"<w:r><w:t>Plain</w:t></w:r></w:p>"#,
        )
    );
}

/// Text that would be hidden, by the mark's own properties, its character style, the
/// paragraph's style, the table's style or the document defaults, is refused: the caller
/// would write text that no reader sees.
#[test]
fn text_the_mark_or_the_styles_would_hide_is_refused() {
    let mut document = open(concat!(
        r#"<w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:specVanish/></w:rPr></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:rPr><w:rStyle w:val="Secret"/></w:rPr></w:pPr></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Hidden"/></w:pPr></w:p>"#,
    ));
    for address in ["p1", "p2", "p3", "p4"] {
        assert_eq!(
            refused(&mut document, address, "Visible"),
            "changes_hidden_text",
            "{address}"
        );
    }
    let table =
        r#"<w:style w:type="table" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>"#;
    let defaults =
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#;
    for (styles, body) in [
        (
            table,
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="Hidden"/></w:tblPr><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#,
        ),
        (
            defaults,
            r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#,
        ),
    ] {
        let bytes = fixture::with_body(body, Some(styles), "styles.xml");
        let mut document = Document::open(bytes).expect("opens");
        assert_eq!(
            refused(&mut document, "t1.r1.c1", "Visible"),
            "changes_hidden_text",
            "{styles}"
        );
        // Outside the table only the document defaults hide the text.
        let outside = document
            .fill_text(&parse("p1"), "Visible")
            .map_err(|error| error.code());
        let hidden = if styles == defaults {
            Err("changes_hidden_text")
        } else {
            Ok(())
        };
        assert_eq!(outside, hidden, "{styles}");
    }
}

/// A block with text is refused, also when its only text is a space, a tab or a line
/// break, or sits in a cell's second paragraph: a fill does not overwrite text.
#[test]
fn a_block_with_text_is_refused() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:t>Draft</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve"> </w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:tab/></w:r></w:p>"#,
        r#"<w:p><w:r><w:br w:type="page"/></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p/><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
    ));
    for address in ["p1", "p2", "p3", "p4", "t1.r1.c1", "t1"] {
        assert_eq!(
            refused(&mut document, address, "New"),
            "block_not_empty",
            "{address}"
        );
    }
}

/// A fill writes into a paragraph the caller names or the first paragraph of a cell
/// that holds only paragraphs: a table, a row, a block-level content control and a cell
/// that holds a table or a content control are refused, though a paragraph inside a
/// content control is filled. A cell without a paragraph is refused rather than
/// panicking.
#[test]
fn tables_content_controls_and_cells_that_hold_them_are_refused() {
    let mut document = open(concat!(
        r#"<w:tbl><w:tr><w:tc><w:p/></w:tc>"#,
        r#"<w:tc><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/></w:tc>"#,
        r#"<w:tc><w:sdt><w:sdtPr/><w:sdtContent><w:p/></w:sdtContent></w:sdt><w:p/></w:tc>"#,
        r#"<w:tc><w:p/><w:sdt><w:sdtPr/><w:sdtContent><w:p/></w:sdtContent></w:sdt></w:tc>"#,
        r#"<w:tc><w:tcPr/></w:tc></w:tr></w:tbl>"#,
        r#"<w:sdt><w:sdtPr/><w:sdtContent><w:p/></w:sdtContent></w:sdt><w:p/>"#,
    ));
    let cases = [
        ("t1", "table_block"),
        ("t1.r1", "row_block"),
        ("t1.r1.c2", "table_block"),
        ("t1.r1.c3", "cuts_content_control"),
        ("t1.r1.c4", "cuts_content_control"),
        ("sdt1", "cuts_content_control"),
        ("t1.r1.c5", "malformed_block"),
        ("p2", "no_such_block"),
    ];
    for (address, code) in cases {
        assert_eq!(refused(&mut document, address, "x"), code, "{address}");
    }
    document
        .fill_text(&parse("sdt1.p1"), "Inside")
        .expect("fills");
    document
        .fill_text(&parse("t1.r1.c2.t1.r1.c1"), "Nested")
        .expect("fills");
    assert_eq!(
        document.block_text(&parse("sdt1")).as_deref(),
        Some("Inside")
    );
    assert_eq!(
        document.block_text(&parse("t1.r1.c2")).as_deref(),
        Some("Nested\n")
    );
}

/// A cell is empty only when each of its paragraphs is: content without text after an
/// empty first paragraph refuses the cell. Every paragraph is checked before the first
/// is written, so the refusal names that content even when writing the first paragraph
/// would pass the limits. Addressed on its own, that paragraph is filled.
#[test]
fn a_cell_with_content_after_its_first_paragraph_is_refused() {
    let bytes = fixture::with_body(
        concat!(
            r#"<w:tbl><w:tr><w:tc><w:p/><w:p><w:r><w:sym w:font="Symbol" w:char="F0B7"/></w:r></w:p>"#,
            r#"</w:tc></w:tr></w:tbl><w:p/>"#,
        ),
        Some(""),
        "styles.xml",
    );
    // Filling `<w:p/>` with one character adds 28 bytes, with ten 37.
    let limits = Limits::default().with_max_part_bytes(main_xml(&bytes).len() as u64 + 30);
    let mut document = Document::open_with_limits(bytes, &limits).expect("opens");
    assert_eq!(
        refused(&mut document, "t1.r1.c1", &"x".repeat(10)),
        "cuts_inline_content"
    );
    document
        .fill_text(&parse("t1.r1.c1.p1"), "x")
        .expect("fills");
}

/// A cell is checked from its own markup, not only from the outline: alternate content
/// (which may hold a table), an imported document, custom XML around its blocks, a
/// tracked change, properties out of place and an element docxee does not know hold
/// content or structure that the cell's text does not show, and refuse the cell. Each
/// cell's first paragraph, addressed on its own, is filled: only a cell's fill looks at
/// what the cell holds besides that paragraph.
#[test]
fn a_cell_that_holds_more_than_paragraphs_and_marks_is_refused() {
    let cases = [
        (
            concat!(
                r#"<w:p/><mc:AlternateContent><mc:Choice Requires="x">"#,
                r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>hidden</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
                r#"</mc:Choice><mc:Fallback><w:p/></mc:Fallback></mc:AlternateContent>"#,
            ),
            "cuts_alternate_content",
        ),
        (
            concat!(
                r#"<w:p/><w:altChunk xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
                r#"r:id="rIdChunk"/>"#,
            ),
            "cuts_inline_content",
        ),
        (r#"<x:unknown/><w:p/>"#, "cuts_inline_content"),
        (r#"<w:p/><w:tcPr/>"#, "cuts_inline_content"),
        (r#"<w:tcPr/><w:tcPr/><w:p/>"#, "cuts_inline_content"),
        (
            r#"<w:customXml w:element="field"><w:p/></w:customXml>"#,
            "cuts_markup",
        ),
        (
            r#"<w:moveToRangeStart w:id="1" w:name="m"/><w:p/><w:moveToRangeEnd w:id="1"/>"#,
            "cuts_tracked_change",
        ),
    ];
    for (cell, code) in cases {
        let mut document = open(&format!(
            "<w:tbl><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl><w:p/>"
        ));
        assert_eq!(refused(&mut document, "t1.r1.c1", "x"), code, "{cell}");
        document
            .fill_text(&parse("t1.r1.c1.p1"), "x")
            .expect("fills the paragraph");
    }
}

/// A cell whose own markup holds its properties, marks that carry no text, an XML comment
/// and empty paragraphs is filled in its first paragraph, and the rest stays.
#[test]
fn a_cell_with_properties_and_marks_around_its_paragraphs_is_filled() {
    let before = concat!(
        r#"<w:tcPr><w:tcW w:w="0"/><w:tcPrChange w:id="1" w:author="A"><w:tcPr><w:hMerge/></w:tcPr></w:tcPrChange></w:tcPr>"#,
        r#"<w:bookmarkStart w:id="0" w:name="cell"/><w:permStart w:id="2" w:edGrp="everyone"/>"#,
        r#"<w:commentRangeStart w:id="3"/><w:proofErr w:type="gramStart"/><!--blank-->"#,
    );
    let after = concat!(
        r#"<w:p/><w:proofErr w:type="gramEnd"/><w:commentRangeEnd w:id="3"/>"#,
        r#"<w:permEnd w:id="2"/><w:bookmarkEnd w:id="0"/>"#,
    );
    let mut document = open(&format!(
        "<w:tbl><w:tr><w:tc>{before}<w:p/>{after}</w:tc></w:tr></w:tbl><w:p/>"
    ));
    document
        .fill_text(&parse("t1.r1.c1"), "Ann")
        .expect("fills");
    assert_eq!(
        saved_body(&document),
        format!(
            r#"<w:tbl><w:tr><w:tc>{before}<w:p><w:r><w:t>Ann</w:t></w:r></w:p>{after}</w:tc></w:tr></w:tbl><w:p/>"#
        )
    );
}

/// Word shows a cell that continues a merge as part of the cell where the merge starts,
/// and not its content: a cell whose `w:vMerge` continues the cell above it, or whose
/// `w:hMerge` has no value or `continue`, is refused, addressed itself or through a block
/// inside it, however deep. The cells where merges start, a continuation with no cell
/// above it, a `w:hMerge` among a tracked change's old properties and an `hMerge` in
/// another namespace are filled.
#[test]
fn a_cell_that_continues_a_merge_is_refused() {
    let inner = r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let mut document = open(&format!(
        concat!(
            r#"<w:tbl><w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>"#,
            r#"<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr>{inner}</w:tc>"#,
            r#"<w:tc><w:tcPr><w:vMerge w:val="continue"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#,
            r#"<w:tbl><w:tr><w:tc><w:tcPr><w:hMerge w:val="restart"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:tcW w:w="0"/><w:hMerge/></w:tcPr>{inner}</w:tc>"#,
            r#"<w:tc><w:tcPr><w:hMerge w:val="continue"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:tcPrChange w:id="1" w:author="A"><w:tcPr><w:hMerge/></w:tcPr></w:tcPrChange></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><x:hMerge xmlns:x="urn:x"/></w:tcPr><w:p/></w:tc>"#,
            r#"</w:tr></w:tbl><w:p/>"#,
        ),
        inner = inner
    ));
    for address in [
        "t1.r2.c1",
        "t1.r2.c1.p1",
        "t1.r2.c1.t1.r1.c1",
        "t1.r2.c2",
        "t2.r1.c2.p1",
        "t2.r1.c2.t1.r1.c1",
        "t2.r1.c2.t1.r1.c1.p1",
        "t2.r1.c3",
    ] {
        assert_eq!(
            refused(&mut document, address, "x"),
            "merged_cell",
            "{address}"
        );
    }
    for address in ["t1.r1.c1", "t1.r1.c2", "t2.r1.c1", "t2.r1.c4", "t2.r1.c5"] {
        document
            .fill_text(&parse(address), "x")
            .unwrap_or_else(|error| panic!("{address}: {error}"));
    }
}

/// A cell or row whose insertion, deletion or merge is tracked is refused, with every cell
/// and paragraph inside it: rejecting the insertion or accepting the deletion would remove
/// the text with it, and deciding on the merge whether Word shows the text. Only the cell's
/// and row's own properties count: the record of earlier properties in `w:tcPrChange` or
/// `w:trPrChange`, rows inserted or deleted in a table nested in the cell, and elements of
/// the same local names in another namespace do not.
#[test]
fn a_cell_or_row_whose_insertion_deletion_or_merge_is_tracked_is_refused() {
    let nested = r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#;
    let tracked_rows = concat!(
        r#"<w:tbl><w:tr><w:trPr><w:del w:id="9" w:author="A"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:trPr><w:ins w:id="10" w:author="A"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#,
        r#"</w:tbl><w:p/>"#,
    );
    let mut document = open(&format!(
        concat!(
            r#"<w:tbl><w:tr>"#,
            r#"<w:tc><w:tcPr><w:cellDel w:id="1" w:author="A"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:cellMerge w:id="2" w:author="A" w:vMerge="rest"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:cellIns w:id="3" w:author="A"/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:tc><w:tcPr><w:tcPrChange w:id="4" w:author="A"><w:tcPr>"#,
            r#"<w:cellDel w:id="5" w:author="A"/></w:tcPr></w:tcPrChange></w:tcPr><w:p/></w:tc>"#,
            r#"</w:tr>"#,
            r#"<w:tr><w:trPr><w:del w:id="6" w:author="A"/></w:trPr>"#,
            r#"<w:tc><w:p/></w:tc><w:tc><w:p/>{nested}</w:tc></w:tr>"#,
            r#"<w:tr><w:trPr><w:ins w:id="7" w:author="A"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#,
            r#"<w:tr><w:trPr><w:trPrChange w:id="8" w:author="A"><w:trPr>"#,
            r#"<w:del w:id="9" w:author="A"/></w:trPr></w:trPrChange></w:trPr>"#,
            r#"<w:tc><w:p/>{tracked_rows}</w:tc><w:tc><w:p/></w:tc></w:tr>"#,
            r#"<w:tr><w:trPr><x:del xmlns:x="urn:x"/></w:trPr>"#,
            r#"<w:tc><w:tcPr><x:cellIns xmlns:x="urn:x"/></w:tcPr><w:p/></w:tc></w:tr>"#,
            r#"</w:tbl><w:p/>"#,
        ),
        nested = nested,
        tracked_rows = tracked_rows,
    ));
    for address in [
        "t1.r1.c1",
        "t1.r1.c1.p1",
        "t1.r1.c2",
        "t1.r1.c2.p1",
        "t1.r1.c3",
        "t1.r1.c3.p1",
        "t1.r2.c1",
        "t1.r2.c1.p1",
        "t1.r2.c2.p1",
        "t1.r2.c2.t1.r1.c1",
        "t1.r2.c2.t1.r1.c1.p1",
        "t1.r3.c1",
        "t1.r3.c1.p1",
        "t1.r4.c1.t1.r1.c1",
        "t1.r4.c1.t1.r2.c1",
    ] {
        assert_eq!(
            refused(&mut document, address, "x"),
            "cuts_tracked_change",
            "{address}"
        );
    }
    let error = document
        .apply(
            document.revision(),
            &[Edit::fill_text(parse("t1.r2.c1"), "x")],
        )
        .expect_err("refused in a batch");
    assert_eq!(error.code(), "cuts_tracked_change");
    assert!(!document.is_edited());
    for address in ["t1.r1.c4", "t1.r4.c1.p1", "t1.r4.c2", "t1.r5.c1"] {
        document
            .fill_text(&parse(address), address)
            .unwrap_or_else(|error| panic!("{address}: {error}"));
    }
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(reopened.text(), document.text());
    assert_eq!(
        reopened.block_text(&parse("t1.r4.c2")).as_deref(),
        Some("t1.r4.c2")
    );
}

/// Cells are counted as the index counts them, through a content control or custom XML
/// around them, so the markup checked is the markup of the cell addressed, and a content
/// control around a cell does not keep it from being filled.
#[test]
fn a_cell_is_checked_where_the_index_finds_it() {
    let mut document = open(concat!(
        r#"<w:tbl><w:tr><w:sdt><w:sdtPr/><w:sdtContent>"#,
        r#"<w:tc><w:p/><x:mark/></w:tc><w:tc><w:p/></w:tc></w:sdtContent></w:sdt>"#,
        r#"<w:customXml w:element="c"><w:tc><w:tcPr><w:hMerge/></w:tcPr><w:p/></w:tc></w:customXml>"#,
        r#"<w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#,
    ));
    assert_eq!(
        refused(&mut document, "t1.r1.c1", "x"),
        "cuts_inline_content"
    );
    assert_eq!(refused(&mut document, "t1.r1.c3", "x"), "merged_cell");
    for address in ["t1.r1.c2", "t1.r1.c4"] {
        document
            .fill_text(&parse(address), address)
            .unwrap_or_else(|error| panic!("{address}: {error}"));
    }
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(
        reopened.block_text(&parse("t1.r1")).as_deref(),
        Some("\nt1.r1.c2\n\nt1.r1.c4")
    );
}

/// A cell's markup is read from the original part, where a table that an earlier edit
/// deleted from the cell still stands: the outline, not the bytes, says what the cell
/// holds now, alone or in a batch.
#[test]
fn a_cell_emptied_by_deleting_its_table_is_filled() {
    let body = concat!(
        r#"<w:tbl><w:tr><w:tc><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:p/>"#,
    );
    let mut document = open(body);
    assert_eq!(refused(&mut document, "t1.r1.c1", "x"), "table_block");
    document
        .delete_block(&parse("t1.r1.c1.t1"))
        .expect("deletes");
    document
        .fill_text(&parse("t1.r1.c1"), "Alone")
        .expect("fills");
    let expected =
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Alone</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    assert_eq!(saved_body(&document), expected);

    let mut document = open(body);
    document
        .apply(
            document.revision(),
            &[
                Edit::delete_block(parse("t1.r1.c1.t1")),
                Edit::fill_text(parse("t1.r1.c1"), "Alone"),
            ],
        )
        .expect("applies");
    assert_eq!(saved_body(&document), expected);
}

/// Marks that carry no text stay where they are, before the new run, and so do the
/// paragraph's properties, a run without text, a comment reference and an XML comment: a
/// fill moves nothing. A comment's range that starts and ends in the paragraph stays
/// before the text too, and so does the reference: the comment keeps its place and does
/// not come to cover text written after it was made. A bookmark that starts here and
/// ends in a later paragraph, or ends here, holds the run or not as it lies.
#[test]
fn marks_that_carry_no_text_stay_before_the_new_run() {
    let marks = concat!(
        r#"<w:pPr><w:jc w:val="left"/></w:pPr>"#,
        r#"<w:bookmarkEnd w:id="7"/>"#,
        r#"<w:commentRangeStart w:id="1"/><w:commentRangeEnd w:id="1"/>"#,
        r#"<w:proofErr w:type="spellStart"/>"#,
        r#"<w:r w:rsidR="00B2"><w:rPr><w:i/></w:rPr><w:lastRenderedPageBreak/><w:t/></w:r>"#,
        r#"<w:r><w:rPr><w:rStyle w:val="CommentReference"/></w:rPr><w:commentReference w:id="1"/></w:r>"#,
        r#"<!--to fill--><w:bookmarkStart w:id="8" w:name="open"/>"#,
    );
    let mut document = open(&format!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="earlier"/></w:p><w:p>{marks}</w:p><w:p><w:bookmarkEnd w:id="8"/></w:p>"#
    ));
    document.fill_text(&parse("p2"), "Value").expect("fills");
    assert_eq!(
        saved_body(&document),
        format!(
            r#"<w:p><w:bookmarkStart w:id="7" w:name="earlier"/></w:p><w:p>{marks}<w:r><w:t>Value</w:t></w:r></w:p><w:p><w:bookmarkEnd w:id="8"/></w:p>"#
        )
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(reopened.text(), "\nValue\n");
}

/// A bookmark or permission range that starts and ends in the paragraph, with no text
/// between, takes the run inside it, right before its end: a blank that a bookmark marks
/// then names the text written into it, and a region where a protected document permits
/// editing covers it. With several such ranges the run goes before the first end, inside
/// every range open there. Ends are matched to starts by kind and `w:id`.
#[test]
fn a_range_that_starts_and_ends_in_the_paragraph_takes_the_run() {
    // `|` is where the run goes.
    let cases = [
        r#"<w:bookmarkStart w:id="0" w:name="Name"/>|<w:bookmarkEnd w:id="0"/>"#,
        concat!(
            r#"<w:pPr><w:jc w:val="left"/></w:pPr><w:permStart w:id="2" w:edGrp="everyone"/>"#,
            r#"<w:proofErr w:type="spellStart"/>|<w:permEnd w:id="2"/><w:proofErr w:type="spellEnd"/>"#,
        ),
        // Nested: inside both.
        concat!(
            r#"<w:bookmarkStart w:id="0" w:name="Outer"/><w:bookmarkStart w:id="1" w:name="Inner"/>"#,
            r#"|<w:bookmarkEnd w:id="1"/><w:bookmarkEnd w:id="0"/>"#,
        ),
        // One after the other: inside the first.
        concat!(
            r#"<w:bookmarkStart w:id="0" w:name="First"/>|<w:bookmarkEnd w:id="0"/>"#,
            r#"<w:bookmarkStart w:id="1" w:name="Second"/><w:bookmarkEnd w:id="1"/>"#,
        ),
        // A comment range around the bookmark covers the run with it.
        concat!(
            r#"<w:commentRangeStart w:id="5"/><w:bookmarkStart w:id="0" w:name="Name"/>"#,
            r#"|<w:bookmarkEnd w:id="0"/><w:commentRangeEnd w:id="5"/>"#,
        ),
        // An end whose id or kind matches no start before it is a mark like any other.
        concat!(
            r#"<w:bookmarkStart w:id="3" w:name="Other"/><w:bookmarkEnd w:id="4"/>"#,
            r#"<w:permEnd w:id="3"/><w:permStart w:id="6" w:edGrp="everyone"/>"#,
            r#"<w:bookmarkStart w:id="6" w:name="Late"/>|<w:bookmarkEnd w:id="6"/>"#,
        ),
    ];
    for case in cases {
        let mut document = open(&format!("<w:p>{}</w:p>", case.replace('|', "")));
        document.fill_text(&parse("p1"), "Ann").expect("fills");
        let expected = case.replace('|', r#"<w:r><w:t>Ann</w:t></w:r>"#);
        assert_eq!(
            saved_body(&document),
            format!("<w:p>{expected}</w:p>"),
            "{case}"
        );
        assert_eq!(document.text(), "Ann");
    }
}

/// A paragraph that holds anything but text-free marks is refused with the boundary of the
/// first thing it holds: the new text would stand next to content the caller does not see
/// in the block's text. Hidden text counts, and so does an element docxee does not know.
#[test]
fn a_paragraph_that_holds_more_than_marks_is_refused() {
    let cases = [
        (
            r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>"#,
            "cuts_hidden_text",
        ),
        (
            concat!(
                r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r>"#,
                r#"<w:hyperlink w:anchor="top"><w:r><w:t/></w:r></w:hyperlink>"#,
            ),
            "cuts_hidden_text",
        ),
        (
            r#"<w:r><w:rPr><w:rStyle w:val="Secret"/></w:rPr><w:tab/></w:r>"#,
            "cuts_hidden_text",
        ),
        (
            concat!(
                r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>"#,
                r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            ),
            "cuts_field",
        ),
        (r#"<w:fldSimple w:instr=" DATE "/>"#, "cuts_field"),
        (
            r#"<w:hyperlink w:anchor="top"><w:r><w:t/></w:r></w:hyperlink>"#,
            "cuts_hyperlink",
        ),
        (
            r#"<w:sdt><w:sdtPr/><w:sdtContent><w:r><w:t/></w:r></w:sdtContent></w:sdt>"#,
            "cuts_content_control",
        ),
        (
            r#"<w:ins w:id="1" w:author="A"><w:r><w:t/></w:r></w:ins>"#,
            "cuts_tracked_change",
        ),
        (
            r#"<w:del w:id="1" w:author="A"><w:r><w:delText>gone</w:delText></w:r></w:del>"#,
            "cuts_tracked_change",
        ),
        (
            r#"<w:moveToRangeStart w:id="1" w:name="m"/><w:moveToRangeEnd w:id="1"/>"#,
            "cuts_tracked_change",
        ),
        (
            r#"<w:pPr><w:rPr><w:del w:id="1" w:author="A"/></w:rPr></w:pPr>"#,
            "cuts_tracked_change",
        ),
        (
            r#"<w:pPr><w:rPr><w:b/><w:moveFrom w:id="1" w:author="A"/></w:rPr></w:pPr>"#,
            "cuts_tracked_change",
        ),
        (
            r#"<w:smartTag w:uri="urn:u" w:element="e"><w:r><w:t/></w:r></w:smartTag>"#,
            "cuts_markup",
        ),
        (
            r#"<w:r><w:ruby><w:rubyPr/><w:rt/><w:rubyBase/></w:ruby></w:r>"#,
            "cuts_ruby",
        ),
        (
            r#"<mc:AlternateContent><mc:Choice Requires="x"/><mc:Fallback/></mc:AlternateContent>"#,
            "cuts_alternate_content",
        ),
        (
            r#"<w:r><w:sym w:font="Wingdings" w:char="F0FC"/></w:r>"#,
            "cuts_inline_content",
        ),
        (
            r#"<w:r><w:footnoteReference w:id="1"/></w:r>"#,
            "cuts_inline_content",
        ),
        (r#"<w:r><w:t/><x:mark/></w:r>"#, "cuts_inline_content"),
        (r#"<x:mark/>"#, "cuts_inline_content"),
        (
            r#"<w:bookmarkStart w:id="0" w:name="a"/><w:pPr/>"#,
            "cuts_inline_content",
        ),
    ];
    for (content, code) in cases {
        let mut document = open(&format!("<w:p>{content}</w:p>"));
        assert_eq!(refused(&mut document, "p1", "x"), code, "{content}");
    }
}

/// A paragraph inside a complex field that began in an earlier paragraph lies in the
/// field's code, which would hide the text, or in its result, which Word writes anew.
#[test]
fn a_paragraph_inside_a_field_that_began_before_it_is_refused() {
    for separate in ["", r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#] {
        let mut document = open(&format!(
            concat!(
                r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>QUOTE</w:instrText></w:r>{}</w:p>"#,
                r#"<w:p/>"#,
                r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p/>"#,
            ),
            separate
        ));
        assert_eq!(refused(&mut document, "p2", "x"), "inside_boundary");
        document.fill_text(&parse("p4"), "after").expect("fills");
    }
}

/// The new elements take the prefix the paragraph binds to WordprocessingML, which need
/// not be `w`, or none where it is the default namespace; a namespace the paragraph's
/// properties declare is declared on the copy of the mark's properties, where it is used.
#[test]
fn the_new_run_is_written_in_the_paragraphs_prefixes() {
    let main_part = format!(
        concat!(
            r#"<x:document xmlns:x="{w}" xmlns:w="urn:not-word"><x:body>"#,
            r#"<x:p><x:pPr xmlns:v="urn:v"><x:rPr><x:b/><v:glow/></x:rPr></x:pPr></x:p>"#,
            r#"<x:tbl><x:tr><x:tc><p xmlns="{w}"/></x:tc></x:tr></x:tbl><x:p/>"#,
            r#"</x:body></x:document>"#
        ),
        w = W
    );
    let bytes = fixture::with_part(
        &fixture::with_body("", Some(""), "styles.xml"),
        "word/document.xml",
        main_part.as_bytes(),
    );
    let mut document = Document::open(bytes).expect("opens");
    document.fill_text(&parse("p1"), "Bold").expect("fills");
    document
        .fill_text(&parse("t1.r1.c1"), "Cell")
        .expect("fills");
    let saved = document.save().expect("saves");
    let main = main_xml(&saved);
    for expected in [
        r#"<x:r><x:rPr xmlns:v="urn:v"><x:b/><v:glow/></x:rPr><x:t>Bold</x:t></x:r></x:p>"#,
        format!(r#"<p xmlns="{W}"><r><t>Cell</t></r></p>"#).as_str(),
    ] {
        assert!(main.contains(expected), "{expected} in {main}");
    }
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(reopened.text(), "Bold\nCell\n");
}

/// The copy of the mark's properties keeps what its own `w:rPr` declares, and takes from
/// the `w:pPr` around it the namespaces it declares and the prefixes its `mc:Ignorable`
/// makes ignorable, before the copy's own: under the run, the `w:pPr` is no longer an
/// ancestor, and a prefix ignorable at the mark would not be ignorable on the run.
#[test]
fn the_copy_of_the_mark_keeps_its_namespaces_and_ignorable_prefixes() {
    let mut document = open(concat!(
        r#"<w:p><w:pPr xmlns:a1="urn:a1" mc:Ignorable="a1">"#,
        r#"<w:rPr xmlns:b1="urn:b1" mc:Ignorable="b1 a1"><a1:glow/><b1:shade/><w:b/></w:rPr>"#,
        r#"</w:pPr></w:p>"#,
        r#"<w:p><w:pPr mc:Ignorable="x"><w:rPr><x:glow/></w:rPr></w:pPr></w:p>"#,
    ));
    document.fill_text(&parse("p1"), "One").expect("fills");
    document.fill_text(&parse("p2"), "Two").expect("fills");
    let saved = document.save().expect("saves");
    let main = main_xml(&saved);
    for expected in [
        concat!(
            r#"</w:pPr><w:r><w:rPr xmlns:b1="urn:b1" xmlns:a1="urn:a1" mc:Ignorable="a1 b1">"#,
            r#"<a1:glow/><b1:shade/><w:b/></w:rPr><w:t>One</w:t></w:r></w:p>"#,
        ),
        r#"</w:pPr><w:r><w:rPr mc:Ignorable="x"><x:glow/></w:rPr><w:t>Two</w:t></w:r></w:p>"#,
    ] {
        assert!(main.contains(expected), "{expected} in {main}");
    }
    assert_eq!(
        Document::open(saved).expect("reopens").text(),
        "One
Two"
    );
}

/// A cell of a table that an earlier call inserted from Markdown is filled as any other:
/// its paragraph lives among the inserted blocks, not in the original main part.
#[cfg(feature = "markdown")]
#[test]
fn a_cell_of_an_inserted_table_is_filled() {
    let mut document = open(r#"<w:p><w:r><w:t>Form</w:t></w:r></w:p>"#);
    document
        .insert_markdown(
            &parse("p1"),
            docxee::Position::After,
            "| Field | Value |\n|---|---|\n| Name |  |",
        )
        .expect("inserts");
    assert_eq!(document.block_text(&parse("t1.r2.c2")).as_deref(), Some(""));
    document
        .fill_text(&parse("t1.r2.c2"), "Ann Lee")
        .expect("fills");
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(
        reopened.block_text(&parse("t1.r2.c2")).as_deref(),
        Some("Ann Lee")
    );
    assert_eq!(reopened.text(), document.text());
}

/// A strict document gets its run in the strict namespace.
#[test]
fn a_strict_document_is_filled_in_its_namespace() {
    let bytes = fixture::with_body(
        r#"<w:p><w:pPr><w:rPr><w:i/></w:rPr></w:pPr></w:p>"#,
        Some(""),
        "styles.xml",
    );
    let strict = main_xml(&bytes).replace(W, W_STRICT);
    let bytes = fixture::with_part(&bytes, "word/document.xml", strict.as_bytes());
    let mut document = Document::open(bytes).expect("opens");
    document.fill_text(&parse("p1"), "Strict").expect("fills");
    let saved = document.save().expect("saves");
    let profile = compare::profile(main_xml(&saved).as_bytes());
    for element in ["r", "rPr", "i", "t"] {
        assert_eq!(
            profile.elements.get(&format!("{{{W_STRICT}}}{element}")),
            Some(&if element == "r" || element == "t" {
                1
            } else {
                2
            }),
            "{element}"
        );
    }
    assert!(!profile.elements.keys().any(|name| name.contains(W)));
    assert_eq!(Document::open(saved).expect("reopens").text(), "Strict");
}

/// Tabs, line feeds and non-breaking hyphens become elements and spaces are preserved,
/// so the block reads back exactly as the text given; a carriage return counts as a line
/// feed, as in a replacement.
#[test]
fn tabs_line_feeds_and_spaces_read_back_as_given() {
    let mut document = open("<w:p/>");
    document
        .fill_text(&parse("p1"), " Name:\tAnn  Lee\r\nline two\u{2011}x ")
        .expect("fills");
    let expected = " Name:\tAnn  Lee\nline two\u{2011}x ";
    assert_eq!(document.block_text(&parse("p1")).as_deref(), Some(expected));
    assert_eq!(
        saved_body(&document),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve"> Name:</w:t><w:tab/>"#,
            r#"<w:t xml:space="preserve">Ann  Lee</w:t><w:br/><w:t>line two</w:t>"#,
            r#"<w:noBreakHyphen/><w:t xml:space="preserve">x </w:t></w:r></w:p>"#,
        )
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(reopened.text(), expected);
}

/// An empty text would write nothing, and a character XML cannot hold would not save;
/// both are refused before the block is looked at.
#[test]
fn an_empty_text_and_characters_xml_cannot_hold_are_refused() {
    let mut document = open("<w:p/>");
    assert_eq!(refused(&mut document, "p1", ""), "empty_text");
    assert_eq!(refused(&mut document, "p9", ""), "empty_text");
    assert_eq!(refused(&mut document, "p1", "a\u{1}b"), "invalid_character");
    assert_eq!(
        refused(&mut document, "p1", "\u{fffe}"),
        "invalid_character"
    );
}

/// A fill is an edit of a batch like any other: it sees the edits before it, its own
/// paragraph's included, even when the batch read that paragraph ahead before the edit
/// changed it, finds its block of the base revision after a deletion, and is undone with
/// the batch when a later edit is refused.
#[test]
fn a_batch_fills_with_other_edits_and_a_refused_edit_undoes_them() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:t>Draft title</w:t></w:r></w:p><w:p><w:r><w:t>Obsolete</w:t></w:r></w:p>"#,
        r#"<w:p/><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#,
    ));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p1"), "Draft", "Final"),
                Edit::delete_block(parse("p2")),
                // The first fill reads ahead the paragraph of the last, which the style
                // changes in between.
                Edit::fill_text(parse("t1.r1.c1"), "Cell"),
                // The third paragraph of `base`, second after the deletion.
                Edit::set_paragraph_style(parse("p3"), ParagraphStyle::Title),
                Edit::fill_text(parse("p3"), "Introduction"),
            ],
        )
        .expect("applies");
    assert_eq!(document.text(), "Final title\nIntroduction\nCell\n");
    let saved = document.save().expect("saves");
    assert_eq!(
        body(&main_xml(&saved)),
        concat!(
            r#"<w:p><w:r><w:t>Final title</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t>Introduction</w:t></w:r></w:p>"#,
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
        )
    );

    let revision = document.revision();
    let error = document
        .apply(
            revision,
            &[
                Edit::fill_text(parse("p3"), "Closing"),
                Edit::fill_text(parse("p2"), "Twice"),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 1,
                error: EditError::BlockNotEmpty { ref address, .. },
                ..
            } if *address == parse("p2")
        ),
        "{error:?}"
    );
    assert_eq!(error.code(), "block_not_empty");
    assert_eq!(document.revision(), revision);
    assert_eq!(document.save().expect("saves"), saved);
}

/// A fill that would grow the main part past the limit the document was opened with is
/// refused, alone or in a batch, so that the saved file opens again; one that fits is
/// not.
#[test]
fn a_fill_that_would_pass_the_limits_is_refused() {
    let bytes = fixture::with_body("<w:p/><w:p/>", Some(""), "styles.xml");
    let main = main_xml(&bytes).len() as u64;
    // `<w:p/>` becomes `<w:p><w:r><w:t>x</w:t></w:r></w:p>`: 28 bytes more, and 41 with
    // fourteen characters.
    let limits = Limits::default().with_max_part_bytes(main + 40);
    let mut document = Document::open_with_limits(bytes.as_slice(), &limits).expect("opens");
    assert_eq!(
        refused(&mut document, "p1", &"x".repeat(14)),
        "unusable_part"
    );
    document.fill_text(&parse("p1"), "x").expect("fits");
    let refused = document
        .apply(document.revision(), &[Edit::fill_text(parse("p2"), "y")])
        .expect_err("refused");
    assert_eq!(refused.code(), "unusable_part");
    let saved = document.save().expect("saves");
    let reopened = Document::open_with_limits(saved, &limits).expect("reopens");
    assert_eq!(reopened.text(), "x\n");
}

/// Every empty paragraph and every cell without text of the fixtures and of the external
/// corpus, filled one at a time: a fill either applies, and then only bytes inside one
/// paragraph of the main part change, the block reads back the text and every other
/// paragraph as before, or it is refused with a code that names why and changes nothing.
#[test]
fn every_empty_block_of_every_document_fills_or_is_refused_cleanly() {
    let text = "Filled\ttext  two\nlines";
    for (name, bytes) in fixture::all() {
        let original = Document::open(bytes.as_slice()).expect("opens");
        let before = paragraphs(&original);
        let original_main = compare::parts(&bytes)
            .remove(original.main_part_name())
            .expect("a main part");
        let ranges = paragraph_ranges(&original_main);
        let targets: Vec<(Address, BlockKind)> = original
            .blocks()
            .filter(|block| match block.kind() {
                BlockKind::Paragraph => block.text().is_empty(),
                BlockKind::Cell => block.text().chars().all(|c| c == '\n'),
                _ => false,
            })
            .map(|block| (block.address().clone(), block.kind()))
            .collect();
        let (mut filled, mut refusals) = (0, std::collections::BTreeMap::new());
        for (address, kind) in targets {
            let mut document = Document::open(bytes.as_slice()).expect("opens");
            if let Err(error) = document.fill_text(&address, text) {
                assert!(!document.is_edited(), "{name} {address}: {error}");
                assert!(
                    error.code().starts_with("cuts_")
                        || [
                            "inside_boundary",
                            "changes_hidden_text",
                            "table_block",
                            "merged_cell"
                        ]
                        .contains(&error.code()),
                    "{name} {address}: {error}"
                );
                *refusals.entry(error.code()).or_insert(0) += 1;
                continue;
            }
            filled += 1;
            let saved = document.save().expect("saves");
            for (part, status) in compare::compare(&bytes, &saved) {
                if part != original.main_part_name() {
                    assert_eq!(status, Status::Same, "{name} {address}: {part}");
                }
            }
            let main = compare::parts(&saved)
                .remove(original.main_part_name())
                .expect("a main part");
            let changed = changed_range(&original_main, &main);
            assert!(
                ranges
                    .iter()
                    .any(|range| range.start <= changed.start && changed.end <= range.end),
                "{name} {address}: bytes {changed:?} changed outside one paragraph"
            );
            let paragraph = match kind {
                BlockKind::Cell => format!("{address}.p1"),
                _ => address.to_string(),
            };
            let expected: Vec<(String, String)> = before
                .iter()
                .map(|(at, old)| {
                    let new = if *at == paragraph { text } else { old };
                    (at.clone(), new.to_owned())
                })
                .collect();
            let reopened = Document::open(saved).expect("reopens");
            assert_eq!(paragraphs(&reopened), expected, "{name} {address}");
            assert_eq!(reopened.has_hidden_text(), original.has_hidden_text());
        }
        eprintln!("{name}: {filled} filled, refused {refusals:?}");
    }
}

/// Byte ranges of the paragraph elements of a main part, nested ones included.
fn paragraph_ranges(xml: &[u8]) -> Vec<Range<usize>> {
    let mut reader = Reader::from_reader(xml);
    let mut buffer = Vec::new();
    let mut open: Vec<Option<usize>> = Vec::new();
    let mut ranges = Vec::new();
    loop {
        let start = usize::try_from(reader.buffer_position()).expect("fits");
        let event = reader
            .read_event_into(&mut buffer)
            .expect("well-formed XML");
        let end = usize::try_from(reader.buffer_position()).expect("fits");
        match event {
            Event::Start(element) => {
                open.push((element.local_name().as_ref() == "p").then_some(start));
            }
            Event::Empty(element) if element.local_name().as_ref() == "p" => {
                ranges.push(start..end);
            }
            Event::End(_) => {
                if let Some(Some(start)) = open.pop() {
                    ranges.push(start..end);
                }
            }
            Event::Eof => return ranges,
            _ => {}
        }
        buffer.clear();
    }
}

/// The bytes of `before` that differ from `after`: what lies between their common prefix
/// and their common suffix.
fn changed_range(before: &[u8], after: &[u8]) -> Range<usize> {
    let prefix = before
        .iter()
        .zip(after)
        .take_while(|(old, new)| old == new)
        .count();
    let suffix = before[prefix..]
        .iter()
        .rev()
        .zip(after[prefix..].iter().rev())
        .take_while(|(old, new)| old == new)
        .count();
    prefix..before.len() - suffix
}
