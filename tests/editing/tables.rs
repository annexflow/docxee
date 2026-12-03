//! Tables: rows as blocks of the outline, where each cell sits in the table's grid, and
//! what edits do with a row's address.

use docxee::{Address, BlockKind, Document, Edit, EditError, Format, ParagraphStyle, Picture};

use crate::compare;
use crate::fixture;
use crate::pictures::{docx, image_relationship, inline, png};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// A cell with `properties` in its `w:tcPr` and one paragraph of `text`.
fn cell(properties: &str, text: &str) -> String {
    format!("<w:tc><w:tcPr>{properties}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>")
}

const SPAN_2: &str = r#"<w:gridSpan w:val="2"/>"#;
const RESTART: &str = r#"<w:vMerge w:val="restart"/>"#;
const CONTINUE: &str = "<w:vMerge/>";

/// Three tables: one as Word writes merged cells, one with the edges of vertical merges,
/// and one with merges across content controls, a nested table and values that count as
/// absent or are too large.
fn grid_body() -> String {
    let word = format!(
        "<w:tbl><w:tr><w:trPr><w:tblHeader/></w:trPr>{}{}{}</w:tr><w:tr>{}{}</w:tr><w:tr>{}{}{}</w:tr></w:tbl>",
        cell("", "A"),
        cell("", "B"),
        cell("", "C"),
        cell(SPAN_2, "Spans two"),
        cell(RESTART, "Merged down"),
        cell("", "Left"),
        cell("", "Middle"),
        cell(CONTINUE, ""),
    );
    let edges = format!(
        concat!(
            "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>",
            r#"<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr>{}</w:tr>"#,
            "<w:tr>{}{}</w:tr><w:tr>{}{}</w:tr>",
            r#"<w:tr>{}<w:trPr><w:gridBefore w:val="3"/></w:trPr>{}</w:tr></w:tbl>"#
        ),
        // A continuation in the first row has nothing to continue: a cell of its own.
        cell(r#"<w:vMerge w:val="continue"/>"#, "first"),
        cell("", "plain"),
        cell(CONTINUE, ""),
        // Word lets a continuation join a cell that starts no merge.
        cell(CONTINUE, ""),
        // After `w:gridBefore`, in the second column.
        cell(CONTINUE, ""),
        cell(SPAN_2, "wide"),
        cell("", "third"),
        cell("", "x"),
        // No cell of the row above starts at the second column, though one starts after.
        cell(CONTINUE, "own"),
        // Row properties after the first cell are not the row's.
        cell("", "before"),
        cell("", "next"),
    );
    let inner = format!(
        "<w:tbl><w:tr>{}</w:tr><w:tr>{}</w:tr></w:tbl><w:p/>",
        cell(RESTART, "inner"),
        cell(CONTINUE, ""),
    );
    let wrapped = format!(
        concat!(
            "<w:tbl><w:tr><w:tc><w:tcPr>{restart}</w:tcPr><w:p/>{inner}</w:tc>",
            "<w:sdt><w:sdtContent>{zero}</w:sdtContent></w:sdt></w:tr>",
            "<w:sdt><w:sdtContent><w:tr>{continuation}{nonsense}</w:tr></w:sdtContent></w:sdt>",
            r#"<w:customXml w:element="row"><w:tr>{bogus}{huge}{after}</w:tr></w:customXml>"#,
            "<w:tr><w:tc><w:p/><w:tcPr>{span}</w:tcPr></w:tc>{below}</w:tr></w:tbl>"
        ),
        restart = RESTART,
        inner = inner,
        zero = cell(r#"<w:gridSpan w:val="0"/>"#, "in a control"),
        continuation = cell(CONTINUE, ""),
        nonsense = cell(r#"<w:gridSpan w:val="two"/>"#, "two"),
        bogus = cell(r#"<w:vMerge w:val="bogus"/>"#, "bogus"),
        huge = cell(r#"<w:gridSpan w:val="99999999999"/>"#, "huge"),
        after = cell("", "after"),
        // Properties after the cell's content are not the cell's.
        span = SPAN_2,
        below = cell(CONTINUE, ""),
    );
    format!("{word}<w:p/>{edges}<w:p/>{wrapped}<w:p/>")
}

/// Every cell's address with its grid column, column span, row span and whether it
/// continues the cell above.
fn grid(document: &Document) -> Vec<(String, usize, usize, usize, bool)> {
    document
        .blocks()
        .filter_map(|block| {
            let place = block.grid()?;
            Some((
                block.address().to_string(),
                place.column(),
                place.column_span(),
                place.row_span(),
                place.continues_above(),
            ))
        })
        .collect()
}

/// An agent that writes into a continuation writes text Word never shows, and one that
/// counts `w:tc` elements puts a value in the wrong column: the grid says where each cell
/// is, as Word lays it out.
#[test]
fn cells_know_their_place_in_the_grid() {
    let document = open(&grid_body());
    let largest = usize::try_from(u32::MAX).expect("a 32-bit count fits");
    let expected = [
        ("t1.r1.c1", 1, 1, 1, false),
        ("t1.r1.c2", 2, 1, 1, false),
        ("t1.r1.c3", 3, 1, 1, false),
        ("t1.r2.c1", 1, 2, 1, false),
        ("t1.r2.c2", 3, 1, 2, false),
        ("t1.r3.c1", 1, 1, 1, false),
        ("t1.r3.c2", 2, 1, 1, false),
        ("t1.r3.c3", 3, 1, 0, true),
        ("t2.r1.c1", 1, 1, 2, false),
        ("t2.r1.c2", 2, 1, 3, false),
        ("t2.r2.c1", 1, 1, 0, true),
        ("t2.r2.c2", 2, 1, 0, true),
        ("t2.r3.c1", 2, 1, 0, true),
        ("t2.r4.c1", 1, 2, 1, false),
        ("t2.r4.c2", 3, 1, 1, false),
        ("t2.r5.c1", 1, 1, 1, false),
        ("t2.r5.c2", 2, 1, 1, false),
        ("t2.r6.c1", 1, 1, 1, false),
        ("t2.r6.c2", 2, 1, 1, false),
        ("t3.r1.c1", 1, 1, 2, false),
        // The nested table has a grid of its own.
        ("t3.r1.c1.t1.r1.c1", 1, 1, 2, false),
        ("t3.r1.c1.t1.r2.c1", 1, 1, 0, true),
        ("t3.r1.c2", 2, 1, 1, false),
        // Rows and cells in content controls and custom XML take their places too.
        ("t3.r2.c1", 1, 1, 0, true),
        ("t3.r2.c2", 2, 1, 1, false),
        ("t3.r3.c1", 1, 1, 1, false),
        ("t3.r3.c2", 2, largest, 2, false),
        ("t3.r3.c3", largest, 1, 1, false),
        ("t3.r4.c1", 1, 1, 1, false),
        ("t3.r4.c2", 2, 1, 0, true),
    ]
    .map(|(address, column, columns, rows, continues)| {
        (address.to_owned(), column, columns, rows, continues)
    });
    assert_eq!(grid(&document), expected);
}

/// The strict vocabulary names the same properties in another namespace; a reader that
/// compared prefixed names, or looked for `w:val` in the transitional one, would see no
/// merges there.
#[test]
fn a_strict_document_has_the_same_grid() {
    let transitional = fixture::with_body(&grid_body(), Some(""), "styles.xml");
    let main = compare::parts(&transitional)["word/document.xml"].clone();
    let strict = String::from_utf8(main).expect("UTF-8").replace(W, W_STRICT);
    let strict = fixture::with_part(&transitional, "word/document.xml", strict.as_bytes());
    let transitional = Document::open(transitional).expect("opens");
    let strict = Document::open(strict).expect("opens");
    assert_eq!(grid(&strict), grid(&transitional));
    assert!(grid(&strict).iter().any(|cell| cell.4));
}

/// A row is read as its cells are, and the edits that change text or paragraphs reach
/// its paragraphs as they reach a cell's.
#[test]
fn a_row_reads_and_edits_as_its_cells_do() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let row = |document: &Document, address: &str| document.block_text(&parse(address));
    assert_eq!(row(&document, "t1.r3").as_deref(), Some("Total\n4 500"));
    assert_eq!(
        row(&document, "t1.r4").as_deref(),
        Some("Notes\nInner cell\n")
    );
    assert_eq!(row(&document, "t1.r5"), None);
    assert_eq!(row(&document, "t1.r4.c1.t1.r2"), None);

    document
        .replace_text(&parse("t1.r2"), "Paper A4", "Paper A3")
        .expect("replaces in the row");
    let error = document
        .replace_text(&parse("t1"), "4 500", "5 000")
        .expect_err("the table holds two");
    assert_eq!(error.code(), "fragment_ambiguous");
    document
        .replace_text(&parse("t1.r3"), "4 500", "5 000")
        .expect("the row holds one");
    document
        .set_paragraph_style(&parse("t1.r1"), ParagraphStyle::Quote)
        .expect("styles every paragraph of the row");
    let error = document
        .set_paragraph_style(&parse("t1.r4"), ParagraphStyle::Quote)
        .expect_err("the row holds a table");
    assert_eq!(error.code(), "table_block");
    let error = document
        .replace_text(&parse("t1.r9"), "Paper", "Card")
        .expect_err("no such row");
    assert_eq!(error.code(), "no_such_block");

    let saved = document.save().expect("saves");
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(
        reopened.block_text(&parse("t1.r2")).as_deref(),
        Some("Paper A3\n10\n4 500")
    );
    assert_eq!(
        reopened.block_text(&parse("t1.r3")).as_deref(),
        Some("Total\n5 000")
    );
    let quotes = compare::parts(&reopened.save().expect("saves"))["word/document.xml"]
        .windows(br#"w:val="Quote""#.len())
        .filter(|window| *window == br#"w:val="Quote""#)
        .count();
    assert_eq!(quotes, 3, "one for each cell's paragraph");
}

/// Formatting and the picture edits reach a row's paragraphs as they reach a cell's: a
/// row's pictures are counted across its cells, in order.
#[test]
fn a_row_formats_and_takes_pictures_as_its_cells_do() {
    let body = format!(
        concat!(
            "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Logo</w:t></w:r></w:p></w:tc>",
            "<w:tc><w:p><w:r>{}</w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"
        ),
        inline("rId5", 1, (9525, 9525)),
    );
    let original = png(1, 1, None);
    let bytes = docx(
        &body,
        &image_relationship("rId5", "media/image1.png"),
        &[("word/media/image1.png", &original)],
    );
    let mut document = Document::open(bytes).expect("opens");
    let row = parse("t1.r1");
    document
        .format_text(&row, "Logo", Format::new().bold(true))
        .expect("formats in the row");
    let replacement = png(2, 1, None);
    document
        .replace_picture(&row, 0, replacement.clone())
        .expect("replaces the picture of the second cell");
    document
        .insert_picture(&row, "Logo", &Picture::new(png(1, 1, None)))
        .expect("inserts after the text of the first cell");
    let error = document
        .replace_picture(&row, 2, png(1, 1, None))
        .expect_err("the row has two pictures now");
    assert!(
        matches!(
            error,
            EditError::NoSuchPicture {
                index: 2,
                count: 2,
                ..
            }
        ),
        "{error:?}"
    );

    let parts = compare::parts(&document.save().expect("saves"));
    assert_eq!(parts["word/media/image1.png"], replacement);
    let main = String::from_utf8(parts["word/document.xml"].clone()).expect("UTF-8");
    assert_eq!(main.matches("<w:drawing>").count(), 2, "{main}");
    assert!(main.contains("<w:b/>"), "{main}");
}

/// A row with hidden text in a cell says so, as the cell does.
#[test]
fn a_row_has_the_hidden_text_of_its_cells() {
    let body = format!(
        "<w:tbl><w:tr>{}{}</w:tr><w:tr>{}</w:tr></w:tbl><w:p/>",
        cell("", "shown"),
        r#"<w:tc><w:p><w:r><w:rPr><w:vanish/></w:rPr><w:t>secret</w:t></w:r></w:p></w:tc>"#,
        cell("", "plain"),
    );
    let document = open(&body);
    let rows: Vec<(String, String, bool)> = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Row)
        .map(|block| {
            (
                block.address().to_string(),
                block.text().into_owned(),
                block.has_hidden_text(),
            )
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("t1.r1".to_owned(), "shown\n".to_owned(), true),
            ("t1.r2".to_owned(), "plain".to_owned(), false),
        ]
    );
}

/// In a batch, a row's address names the row of the base revision: after a deletion
/// before its table, the edit lands on the same row, and after the table's deletion it
/// finds none.
#[test]
fn a_batch_finds_a_row_of_its_base_revision() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p2")),
                Edit::replace_text(parse("t1.r2"), "Paper A4", "Paper A3"),
                Edit::set_paragraph_style(parse("t1.r3"), ParagraphStyle::Quote),
            ],
        )
        .expect("applies");
    assert_eq!(
        document.block_text(&parse("t1.r2")).as_deref(),
        Some("Paper A3\n10\n4 500")
    );

    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::delete_block(parse("t1")),
                Edit::replace_text(parse("t1.r2"), "Paper", "Card"),
            ],
        )
        .expect_err("the row went with its table");
    assert_eq!(error.code(), "no_such_block");
    assert!(!document.is_edited());
}

/// A table inserted from Markdown has rows and a grid like a table the document had, and
/// reads back the same once saved.
#[cfg(feature = "markdown")]
#[test]
fn an_inserted_table_has_rows_and_a_grid() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    document
        .insert_markdown(
            &parse("p1"),
            docxee::Position::After,
            "| A | B |\n|---|---|\n| 1 | 2 |",
        )
        .expect("inserts");
    let table: Vec<(String, String, Option<usize>)> = document
        .blocks()
        .skip_while(|block| block.address() != &parse("t1"))
        .take(10)
        .map(|block| {
            (
                block.address().to_string(),
                block.text().into_owned(),
                block.grid().map(|place| place.column()),
            )
        })
        .collect();
    let expected = [
        ("t1", "A\nB\n1\n2", None),
        ("t1.r1", "A\nB", None),
        ("t1.r1.c1", "A", Some(1)),
        ("t1.r1.c1.p1", "A", None),
        ("t1.r1.c2", "B", Some(2)),
        ("t1.r1.c2.p1", "B", None),
        ("t1.r2", "1\n2", None),
        ("t1.r2.c1", "1", Some(1)),
        ("t1.r2.c1.p1", "1", None),
        ("t1.r2.c2", "2", Some(2)),
    ]
    .map(|(address, text, column)| (address.to_owned(), text.to_owned(), column));
    assert_eq!(table, expected);
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(grid(&reopened), grid(&document));
}

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
