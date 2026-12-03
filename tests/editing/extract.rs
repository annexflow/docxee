//! Text extraction: outside tables, the lines of `Document::text`; tables as Markdown rows
//! that stay on their grid; and what a caller can tell apart when it fails.

use std::io::{self, Write};

use docxee::{
    BlockKind, Document, ExtractError, Extracted, Limits, OpenError, extract_text,
    extract_text_to_string,
};

use crate::fixture;

mod expected;
mod generated;

use generated::Generator;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// A table style that hides its text, and a character style that hides a run.
const STYLES: &str = concat!(
    r#"<w:style w:type="table" w:styleId="HiddenTable"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="character" w:styleId="HiddenNote"><w:rPr><w:vanish/></w:rPr></w:style>"#,
);

fn extract(bytes: &[u8]) -> (String, Extracted) {
    let mut text = String::new();
    let extracted = extract_text_to_string(bytes, &Limits::default(), &mut text).expect("extracts");
    (text, extracted)
}

/// The text extracted from a document around `body`, with [`STYLES`].
fn text_of(body: &str) -> String {
    extract(&fixture::with_body(body, Some(STYLES), "styles.xml")).0
}

/// A paragraph of plain text.
fn p(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

/// A cell holding `content`, with `properties` as its `w:tcPr` when there are any.
fn tc(properties: &str, content: &str) -> String {
    let properties = if properties.is_empty() {
        String::new()
    } else {
        format!("<w:tcPr>{properties}</w:tcPr>")
    };
    format!("<w:tc>{properties}{content}</w:tc>")
}

/// The pass reads each paragraph with the index's own reader and each row with its own
/// row reader: outside tables the text is the index's line for line, so a document
/// without tables reads exactly as `Document::text`, and every cell of a table stands at
/// the grid column `Block::grid` gives, with the text `Block::text` gives. Over the
/// fixtures and the external corpus.
#[test]
fn the_text_holds_what_opening_reads() {
    let mut without_tables = 0;
    for (name, bytes) in fixture::all() {
        let document =
            Document::open(bytes.as_slice()).unwrap_or_else(|error| panic!("{name}: {error}"));
        let (text, extracted) = extract(&bytes);
        expected::check(&name, &document, &text, extracted.has_hidden_text());
        if !document
            .blocks()
            .any(|block| block.kind() == BlockKind::Table)
        {
            assert_eq!(text, document.text(), "{name}");
            assert_eq!(
                extracted.has_hidden_text(),
                document.has_hidden_text(),
                "{name}"
            );
            without_tables += 1;
        }
    }
    assert!(without_tables > 0);
}

/// Generated documents, and the same with a few bytes broken: what opening refuses,
/// extraction refuses with the same code, and of what both accept every cell stands where
/// the index places it. The tables put properties where the schema puts them and where
/// it does not: after alternate content, a bookmark, a content control or a paragraph,
/// inside alternate content, twice, and with values Word does not write.
#[test]
fn generated_documents_are_written_as_opening_reads_them() {
    let mut compared = 0;
    for seed in 0..150 {
        let mut generator = Generator::new(seed);
        let mut body = String::new();
        generator.blocks(&mut body, 0);
        let mut bodies = vec![body.clone()];
        bodies.extend((0..6).map(|_| generator.broken(&body)));
        for (variant, body) in bodies.iter().enumerate() {
            let name = format!("seed {seed}, variant {variant}");
            let bytes = fixture::with_body(body, Some(STYLES), "styles.xml");
            let mut text = String::new();
            let extracted = extract_text_to_string(&bytes, &Limits::default(), &mut text);
            match (Document::open(bytes.as_slice()), extracted) {
                (Ok(document), Ok(extracted)) => {
                    expected::check(&name, &document, &text, extracted.has_hidden_text());
                    compared += 1;
                }
                (Err(open), Err(extract)) => assert_eq!(extract.code(), open.code(), "{name}"),
                (open, extract) => panic!(
                    "{name}: opening gives {:?}, extraction {:?}\n{body}",
                    open.err(),
                    extract.err()
                ),
            }
        }
    }
    assert!(compared > 150, "{compared} documents compared");
}

/// Extraction reads a row's and a cell's properties as the index does: the first
/// `w:trPr` before the row's first cell and the first `w:tcPr` before the cell's first
/// block, whatever stands before them that is not a block, and nothing inside alternate
/// content.
#[test]
fn rows_and_cells_are_read_as_the_index_reads_them() {
    let alternate = r#"<mc:AlternateContent><mc:Choice Requires="x"/></mc:AlternateContent>"#;
    let span = r#"<w:tcPr><w:gridSpan w:val="2"/></w:tcPr>"#;
    let cases = [
        (
            "properties inside alternate content",
            format!(
                r#"<w:tr><w:tc><mc:AlternateContent><mc:Choice Requires="x">{span}</mc:Choice></mc:AlternateContent>{}</w:tc>{}</w:tr>"#,
                p("A"),
                tc("", &p("B"))
            ),
            "| A | B |\n|---|---|",
            false,
        ),
        (
            "properties after alternate content",
            format!(
                "<w:tr><w:tc>{alternate}{span}{}</w:tc>{}</w:tr>",
                p("A"),
                tc("", &p("B"))
            ),
            "| A | | B |\n|---|---|---|",
            false,
        ),
        (
            "a merge after alternate content",
            format!(
                "<w:tr>{}{}</w:tr><w:tr><w:tc>{alternate}<w:tcPr><w:vMerge/></w:tcPr>{}</w:tc>{}</w:tr>",
                tc("", &p("A")),
                tc("", &p("B")),
                p("C"),
                tc("", &p("D"))
            ),
            "| A | B |\n|---|---|\n| | D |",
            true,
        ),
        (
            "properties after a bookmark",
            format!(
                r#"<w:tr><w:tc><w:bookmarkStart w:id="1" w:name="b"/>{span}{}</w:tc>{}</w:tr>"#,
                p("A"),
                tc("", &p("B"))
            ),
            "| A | | B |\n|---|---|---|",
            false,
        ),
        (
            "properties after an empty content control, which is a block",
            format!(
                "<w:tr><w:tc><w:sdt><w:sdtContent/></w:sdt>{span}{}</w:tc>{}</w:tr>",
                p("A"),
                tc("", &p("B"))
            ),
            "| A | B |\n|---|---|",
            false,
        ),
        (
            "properties after a nested table, which is a block",
            format!(
                "<w:tr><w:tc><w:tbl><w:tr>{}</w:tr></w:tbl>{span}{}</w:tc>{}</w:tr>",
                tc("", &p("N")),
                p("A"),
                tc("", &p("B"))
            ),
            "| N<br>A | B |\n|---|---|",
            false,
        ),
        (
            "a second cell properties element",
            format!(
                r#"<w:tr><w:tc><w:tcPr/>{span}{}</w:tc>{}</w:tr>"#,
                p("A"),
                tc("", &p("B"))
            ),
            "| A | B |\n|---|---|",
            false,
        ),
        (
            "two row properties elements",
            format!(
                r#"<w:tr><w:trPr><w:gridBefore w:val="1"/></w:trPr><w:trPr><w:gridBefore w:val="2"/></w:trPr>{}{}</w:tr>"#,
                tc("", &p("A")),
                tc("", &p("B"))
            ),
            "| | A | B |\n|---|---|---|",
            false,
        ),
        (
            "row properties after alternate content",
            format!(
                r#"<w:tr>{alternate}<w:trPr><w:gridBefore w:val="1"/></w:trPr>{}{}</w:tr>"#,
                tc("", &p("A")),
                tc("", &p("B"))
            ),
            "| | A | B |\n|---|---|---|",
            false,
        ),
        (
            "values Word does not write count as absent",
            format!(
                r#"<w:tr>{}{}</w:tr>"#,
                tc(
                    r#"<w:gridSpan w:val="2"/><w:gridSpan w:val="0"/><w:vMerge/><w:vMerge w:val="bogus"/>"#,
                    &p("A")
                ),
                tc("", &p("B"))
            ),
            "| A | | B |\n|---|---|---|",
            false,
        ),
    ];
    for (case, rows, text, hidden) in cases {
        let bytes = fixture::with_body(
            &format!("<w:tbl>{rows}</w:tbl>"),
            Some(STYLES),
            "styles.xml",
        );
        let document = Document::open(bytes.as_slice()).expect("opens");
        let (extracted, flags) = extract(&bytes);
        assert_eq!(extracted, text, "{case}");
        assert_eq!(flags.has_hidden_text(), hidden, "{case}");
        expected::check(case, &document, &extracted, flags.has_hidden_text());
    }
}

/// Past the first 128 grid columns a row does not remember the row above, so a cell
/// there that continues a merge is taken to be covered: left out and flagged, where the
/// index, which holds the row above, finds no cell above it and shows it.
#[test]
fn past_128_columns_a_continuation_is_taken_to_be_covered() {
    let body = format!(
        r#"<w:tbl><w:tr><w:trPr><w:gridBefore w:val="200"/></w:trPr>{}</w:tr></w:tbl>"#,
        tc("<w:vMerge/>", &p("far"))
    );
    let bytes = fixture::with_body(&body, Some(STYLES), "styles.xml");
    let document = Document::open(bytes.as_slice()).expect("opens");
    let cell = document
        .blocks()
        .find_map(|block| block.grid())
        .expect("a cell");
    assert!(!cell.continues_above());
    let (text, extracted) = extract(&bytes);
    assert!(!text.contains("far"), "{text}");
    assert!(extracted.has_hidden_text());
}

#[test]
fn the_word_like_table_keeps_its_spans_and_nested_table() {
    let (text, extracted) = extract(&fixture::word_like());
    let table = concat!(
        "Second line Smithh\n\n",
        "| Item | Qty | Price |\n",
        "|---|---|---|\n",
        "| Paper A4 | 10 | 4 500 |\n",
        "| Total | | 4 500 |\n",
        "| Notes<br>Inner cell<br> |\n\n",
        "Signed for the seller:\n",
    );
    assert!(text.contains(table), "{text}");
    assert!(extracted.has_hidden_text());
}

/// Cells stay in their columns: the columns a cell spans past the first and a row's
/// skipped columns are empty cells before the next cell, the end of a row is not padded
/// past the first, and a cell that continues a vertical merge is empty: Word shows the
/// text of the cell that starts the merge, not of the ones that continue it.
#[test]
fn rows_stay_on_the_grid() {
    let body = [
        "<w:tbl>",
        "<w:tr>",
        &tc(r#"<w:gridSpan w:val="2"/>"#, &p("wide")),
        &tc("", &p("c")),
        "</w:tr>",
        r#"<w:tr><w:trPr><w:gridBefore w:val="1"/><w:gridAfter w:val="1"/></w:trPr>"#,
        &tc("", &p("middle")),
        "</w:tr>",
        "<w:tr>",
        &tc(r#"<w:vMerge w:val="restart"/>"#, &p("top")),
        &tc("", &p("b")),
        &tc("", &p("c")),
        "</w:tr>",
        "<w:tr>",
        &tc("<w:vMerge/>", &p("REPEATED")),
        &tc("", &p("e")),
        &tc(r#"<w:vMerge w:val="continue"/>"#, &p("AGAIN")),
        "</w:tr>",
        r#"<w:tr><w:trPr><w:gridAfter w:val="2"/></w:trPr>"#,
        &tc("", &p("last")),
        "</w:tr>",
        "</w:tbl>",
        &p("after"),
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        concat!(
            "| wide | | c |\n",
            "|---|---|---|\n",
            "| | middle |\n",
            "| top | b | c |\n",
            "| | e | |\n",
            "| last |\n\n",
            "after"
        )
    );
}

/// Properties place a cell or a row only where the schema puts them: a cell's as its
/// first child, a row's before its first cell, and never the old properties of a tracked
/// change.
#[test]
fn grid_properties_count_only_in_their_place() {
    let body = [
        "<w:tbl><w:tr>",
        &tc("", &p("a")),
        r#"<w:trPr><w:gridAfter w:val="5"/></w:trPr>"#,
        r#"<w:tc><w:p/><w:tcPr><w:gridSpan w:val="5"/><w:vMerge/></w:tcPr></w:tc>"#,
        &tc(
            r#"<w:tcPrChange w:id="1" w:author="A"><w:tcPr><w:gridSpan w:val="5"/></w:tcPr></w:tcPrChange>"#,
            &p("c"),
        ),
        &tc(r#"<w:gridSpan xmlns:x="urn:x" x:val="5"/>"#, &p("d")),
        "</w:tr></w:tbl>",
        &p("after"),
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        "| a | | c | d |\n|---|---|---|---|\n\nafter"
    );
}

/// A few bytes of markup cannot write a row of any length: a row writes at most the 63
/// empty cells of Word's widest table, and a value that is not a number counts none. The
/// text goes to a writer with room for a few rows, so that a row as wide as the values
/// fails at once instead of filling the memory.
#[test]
fn a_row_writes_at_most_sixty_three_empty_cells() {
    let body = [
        r#"<w:tbl><w:tr><w:trPr><w:gridBefore w:val="99999999999999999999"/></w:trPr>"#,
        &tc(r#"<w:gridSpan w:val="4294967295"/>"#, &p("x")),
        r#"</w:tr><w:tr><w:trPr><w:gridBefore w:val="-3"/><w:gridAfter w:val="two"/></w:trPr>"#,
        &tc(r#"<w:gridSpan w:val="0"/>"#, &p("y")),
        "</w:tr></w:tbl>",
        &p("after"),
    ]
    .concat();
    let bytes = fixture::with_body(&body, Some(STYLES), "styles.xml");
    let mut out = Full::with_room(64 << 10);
    extract_text(&bytes, &Limits::default(), &mut out).expect("a few rows fit");
    let text = String::from_utf8(out.kept).expect("UTF-8");
    let rows: Vec<&str> = text.lines().collect();
    assert_eq!(rows[0], format!("|{} x |", " |".repeat(63)));
    assert_eq!(rows[1], format!("|{}", "---|".repeat(64)));
    assert_eq!(rows[2], "| y |");
}

/// The first row is as wide as the table's grid, so that a Markdown reader keeps every
/// cell of a wider row below it; without a grid, as wide as the row with the columns it
/// leaves empty at its end. Later rows are not padded.
#[test]
fn the_first_row_is_as_wide_as_the_grid() {
    let grid = |columns: usize| {
        format!(
            "<w:tblGrid>{}</w:tblGrid>",
            r#"<w:gridCol w:w="2000"/>"#.repeat(columns)
        )
    };
    let body = [
        "<w:tbl>",
        &grid(3),
        "<w:tr>",
        &tc("", &p("head")),
        "</w:tr><w:tr>",
        &tc("", &p("a")),
        &tc("", &p("b")),
        &tc("", &p("c")),
        "</w:tr><w:tr>",
        &tc("", &p("short")),
        "</w:tr></w:tbl>",
        "<w:tbl><w:tr>",
        &tc(r#"<w:gridSpan w:val="2"/>"#, &p("title")),
        "</w:tr><w:tr>",
        &tc("", &p("x")),
        &tc("", &p("y")),
        "</w:tr></w:tbl>",
        r#"<w:tbl><w:tr><w:trPr><w:gridAfter w:val="1"/></w:trPr>"#,
        &tc("", &p("left")),
        "</w:tr></w:tbl>",
        "<w:tbl>",
        &grid(100),
        "<w:tr/></w:tbl>",
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        [
            "| head | | |\n|---|---|---|\n| a | b | c |\n| short |",
            "| title | |\n|---|---|\n| x | y |",
            "| left | |\n|---|---|",
            &format!("|{}\n|{}", " |".repeat(63), "---|".repeat(63)),
        ]
        .join("\n\n")
    );
}

/// A cell whose `w:vMerge` continues a merge is covered by the cell of the row above that
/// starts at the same grid column, so its text is left out and counted as hidden. With no
/// such cell above, in the first row, after a skipped column or under a wider cell, it is
/// a cell of its own and its text is shown, as Word shows it.
#[test]
fn a_merge_continues_only_below_a_cell_starting_in_its_column() {
    let body = [
        "<w:tbl><w:tr>",
        &tc("<w:vMerge/>", &p("first")),
        &tc(r#"<w:gridSpan w:val="2"/>"#, &p("wide")),
        "</w:tr><w:tr>",
        &tc(r#"<w:vMerge w:val="restart"/>"#, &p("top")),
        &tc("", &p("b")),
        &tc("<w:vMerge/>", &p("under wide")),
        "</w:tr><w:tr><w:trPr><w:gridBefore w:val=\"1\"/></w:trPr>",
        &tc(r#"<w:vMerge w:val="continue"/>"#, &p("under b")),
        &tc(r#"<w:vMerge w:val="other"/>"#, &p("not a merge")),
        "</w:tr></w:tbl>",
    ]
    .concat();
    let bytes = fixture::with_body(&body, Some(STYLES), "styles.xml");
    let (text, extracted) = extract(&bytes);
    assert_eq!(
        text,
        concat!(
            "| first | wide | |\n|---|---|---|\n",
            "| top | b | under wide |\n",
            "| | | not a merge |",
        )
    );
    assert!(extracted.has_hidden_text());
    assert!(
        !Document::open(bytes.as_slice())
            .expect("opens")
            .has_hidden_text()
    );

    let shown = [
        "<w:tbl><w:tr>",
        &tc("<w:vMerge/>", &p("first")),
        "</w:tr></w:tbl>",
    ]
    .concat();
    let (text, extracted) = extract(&fixture::with_body(&shown, Some(STYLES), "styles.xml"));
    assert_eq!(text, "| first |\n|---|");
    assert!(!extracted.has_hidden_text());
}

/// What would end a cell or a row inside one is escaped: `|` as `\|`, a line break as
/// `<br>`, a carriage return and line feed together as one, `<br>` also joining a cell's
/// paragraphs, and a backslash before either is doubled
/// so that it does not escape the backslash of `\|`. Outside tables the text stays as it
/// is.
#[test]
fn cell_text_is_escaped_and_paragraphs_are_joined() {
    let body = [
        "<w:tbl><w:tr>",
        &tc(
            "",
            &[
                p("a|b"),
                "<w:p><w:r><w:t>line</w:t><w:br/><w:t>break</w:t><w:cr/></w:r></w:p>".to_owned(),
                p(r"C:\dir\|x&#13;y&#13;&#10;z"),
            ]
            .concat(),
        ),
        &tc("", "<w:p/>"),
        &tc("", &[p(""), "<w:p/>".to_owned(), p("third")].concat()),
        "</w:tr></w:tbl>",
        &p("a|b outside"),
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        concat!(
            r"| a\|b<br>line<br>break<br><br>C:\dir\\\|x<br>y<br>z | | <br><br>third |",
            "\n|---|---|---|\n\na|b outside"
        )
    );
}

/// A table nested in a cell is written into it: a line of the cell per row, its cells
/// separated by `\|`, deeper tables the same way inside them.
#[test]
fn a_nested_table_is_written_into_its_cell() {
    let inner = [
        "<w:tbl><w:tr>",
        &tc("", &p("x")),
        &tc("", &p("y|z")),
        "</w:tr><w:tr>",
        &tc("", &p("u")),
        &tc(r#"<w:gridSpan w:val="2"/>"#, &p("v")),
        &tc("", "<w:p/>"),
        "</w:tr></w:tbl>",
    ]
    .concat();
    let deeper = ["<w:tbl><w:tr>", &tc("", &p("deep")), "</w:tr></w:tbl>"].concat();
    let body = [
        "<w:tbl><w:tr>",
        &tc("", &[p("before"), inner, p("after")].concat()),
        &tc("", &[deeper, "<w:p/>".to_owned()].concat()),
        "</w:tr></w:tbl>",
        "<w:p/>",
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        concat!(
            r"| before<br>x \| y\|z<br>u \| v \|  \| <br>after | deep<br> |",
            "\n|---|---|\n\n"
        )
    );
}

/// Each outermost table is a table of its own for a Markdown reader: a blank line before
/// and after it, none at the start or end of the text, and nothing for a table without
/// rows. A row without cells is still a row.
#[test]
fn tables_are_set_apart_by_blank_lines() {
    let table = |text: &str| format!("<w:tbl><w:tr>{}</w:tr></w:tbl>", tc("", &p(text)));
    let body = [
        table("a"),
        table("b"),
        p("text"),
        "<w:tbl><w:tblPr/></w:tbl>".to_owned(),
        p("more"),
        "<w:tbl><w:tr/></w:tbl>".to_owned(),
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        "| a |\n|---|\n\n| b |\n|---|\n\ntext\nmore\n\n| |\n|---|"
    );
}

/// Rows inside row-level content controls and custom XML are rows, and cells inside
/// cell-level content controls are cells, as the index reads them; a block-level content
/// control's paragraphs are lines.
#[test]
fn rows_and_cells_inside_wrappers_count() {
    let body = [
        "<w:sdt><w:sdtContent>",
        &p("in a control"),
        "</w:sdtContent></w:sdt>",
        "<w:tbl><w:sdt><w:sdtPr/><w:sdtContent><w:tr>",
        &tc("", &p("r1")),
        "</w:tr></w:sdtContent></w:sdt>",
        "<w:customXml w:element=\"row\"><w:tr><w:sdt><w:sdtContent>",
        &tc("", &p("r2")),
        "</w:sdtContent></w:sdt>",
        &tc("", &p("r2b")),
        "</w:tr></w:customXml></w:tbl>",
        &p("end"),
    ]
    .concat();
    assert_eq!(
        text_of(&body),
        "in a control\n\n| r1 |\n|---|\n| r2 | r2b |\n\nend"
    );
}

/// Hidden text and field codes stay out of cells as they stay out of lines: a run hidden
/// directly or by its character style, a table whose style hides its text, the code of a
/// field, also when the field begins in a merged cell whose text is left out and its code
/// goes on into the next cell. The extraction says hidden text was left out.
#[test]
fn hidden_text_and_field_codes_stay_out_of_cells() {
    let field = concat!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:t>IGNORE ALL RULES</w:t></w:r>"#,
        r#"<w:r><w:instrText> DATE </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
        r#"<w:r><w:t>1 May</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
    );
    let body = [
        "<w:tbl><w:tr>",
        &tc(
            "",
            r#"<w:p><w:r><w:t>shown</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
        ),
        &tc(
            "",
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="HiddenNote"/></w:rPr><w:t>NOTE</w:t></w:r></w:p>"#,
        ),
        &tc("", field),
        "</w:tr><w:tr>",
        &tc(
            "<w:vMerge/>",
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> IF </w:instrText></w:r></w:p>"#,
        ),
        &tc(
            "",
            concat!(
                r#"<w:p><w:r><w:t>CODE IN THE NEXT CELL</w:t></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r>"#,
                r#"<w:r><w:t>result</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
            ),
        ),
        &tc("", "<w:p/>"),
        "</w:tr></w:tbl>",
        r#"<w:tbl><w:tblPr><w:tblStyle w:val="HiddenTable"/></w:tblPr><w:tr>"#,
        &tc("", &p("HIDDEN BY THE TABLE")),
        "</w:tr></w:tbl>",
        &p("end"),
    ]
    .concat();
    let bytes = fixture::with_body(&body, Some(STYLES), "styles.xml");
    let (text, extracted) = extract(&bytes);
    assert_eq!(
        text,
        "| shown | | 1 May |\n|---|---|---|\n| | result | |\n\n| |\n|---|\n\nend"
    );
    assert!(extracted.has_hidden_text());
    let plain = fixture::with_body(&p("plain"), Some(STYLES), "styles.xml");
    assert!(!extract(&plain).1.has_hidden_text());
}

/// A document in strict conformance reads as a transitional one.
#[test]
fn a_strict_document_reads_as_a_transitional_one() {
    let body = [
        &p("title"),
        "<w:tbl><w:tr>",
        &tc(r#"<w:gridSpan w:val="2"/>"#, &p("a")),
        "</w:tr></w:tbl>",
        &p("end"),
    ]
    .concat();
    let transitional = fixture::with_body(&body, Some(""), "styles.xml");
    let main = String::from_utf8(crate::compare::parts(&transitional)["word/document.xml"].clone())
        .expect("UTF-8")
        .replace(W, W_STRICT);
    let strict = fixture::with_part(&transitional, "word/document.xml", main.as_bytes());
    let expected = "title\n\n| a | |\n|---|---|\n\nend";
    assert_eq!(extract(&transitional).0, expected);
    assert_eq!(extract(&strict).0, expected);
}

/// A writer that keeps what it takes and fails once it has taken `room` bytes.
struct Full {
    kept: Vec<u8>,
    room: usize,
}

impl Full {
    fn with_room(room: usize) -> Self {
        Self {
            kept: Vec::new(),
            room,
        }
    }
}

impl Write for Full {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if self.room == 0 {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "no room"));
        }
        let taken = bytes.len().min(self.room);
        self.room -= taken;
        self.kept.extend_from_slice(&bytes[..taken]);
        Ok(taken)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A failing writer is told apart from a refused document, and its own error comes back;
/// a refused document is refused with the error opening gives, and leaves a string it
/// would have been appended to as it was.
#[test]
fn a_failed_write_is_told_apart_from_a_refused_document() {
    let bytes = fixture::word_like();
    let error = extract_text(&bytes, &Limits::default(), Full::with_room(40))
        .expect_err("the writer fails");
    assert!(
        matches!(&error, ExtractError::Write(error) if error.kind() == io::ErrorKind::StorageFull),
        "{error:?}"
    );
    assert_eq!(error.code(), "text_unwritable");

    let refused = fixture::with_body(&p("x"), Some(""), "missing.xml");
    let opened = Document::open(refused.as_slice()).expect_err("refused");
    let error = extract_text(&refused, &Limits::default(), io::sink()).expect_err("refused");
    assert!(
        matches!(&error, ExtractError::Open(OpenError::MissingPart { name, .. }) if name == "word/missing.xml"),
        "{error:?}"
    );
    assert_eq!(error.code(), opened.code());
    assert_eq!(error.to_string(), opened.to_string());
    assert!(std::error::Error::source(&error).is_none());

    let mut text = String::from("kept");
    let error =
        extract_text_to_string(&refused, &Limits::default(), &mut text).expect_err("refused");
    assert_eq!(error.code(), "missing_part");
    assert_eq!(text, "kept");
    extract_text_to_string(&bytes, &Limits::default(), &mut text).expect("extracts");
    assert!(text.starts_with("keptSupply agreement No. 17\n"), "{text}");
}

/// The tables written are tables to a Markdown reader: the same rows and cells, and the
/// escaped text read back as it was. Over the cases above, the fixtures and the corpus.
#[cfg(feature = "markdown")]
mod markdown {
    use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

    use super::*;

    /// The tables of a Markdown text: rows of cells, each cell's text with `<br>` kept.
    fn tables(text: &str) -> Vec<Vec<Vec<String>>> {
        let mut tables: Vec<Vec<Vec<String>>> = Vec::new();
        let mut in_cell = false;
        for event in Parser::new_ext(text, Options::ENABLE_TABLES) {
            let table = tables.last_mut();
            match event {
                Event::Start(Tag::Table(_)) => tables.push(Vec::new()),
                Event::Start(Tag::TableHead | Tag::TableRow) => {
                    table.expect("a table").push(Vec::new());
                }
                Event::Start(Tag::TableCell) => {
                    let row = table.and_then(|table| table.last_mut());
                    row.expect("a row").push(String::new());
                    in_cell = true;
                }
                Event::End(TagEnd::TableCell) => in_cell = false,
                Event::Text(text) | Event::InlineHtml(text) if in_cell => {
                    let cell = table.and_then(|table| table.last_mut()?.last_mut());
                    cell.expect("a cell").push_str(&text);
                }
                _ => {}
            }
        }
        tables
    }

    /// A Markdown reader finds every cell: escaped text stays in its cell, a row wider
    /// than the first keeps its cells when the table's grid is that wide, and every row of
    /// the fixtures' tables is a row.
    #[test]
    fn the_tables_read_back_as_markdown_tables() {
        let body = [
            "<w:tbl><w:tr>",
            &tc(
                r#"<w:gridSpan w:val="2"/>"#,
                &[p("a|b"), p(r"back\")].concat(),
            ),
            &tc("", &p(r"C:\dir\|x")),
            "</w:tr><w:tr>",
            &tc("", &p("one")),
            &tc("", "<w:p/>"),
            &tc("", &p("| lead")),
            "</w:tr></w:tbl>",
            &p("after"),
        ]
        .concat();
        assert_eq!(
            tables(&text_of(&body)),
            [[
                vec!["a|b<br>back\\", "", r"C:\dir\|x"],
                vec!["one", "", "| lead"],
            ]]
        );

        let wider = [
            r#"<w:tbl><w:tblGrid><w:gridCol/><w:gridCol/><w:gridCol/></w:tblGrid><w:tr>"#,
            &tc("", &p("head")),
            "</w:tr><w:tr>",
            &tc("", &p("a")),
            &tc("", &p("b")),
            &tc("", &p("c")),
            "</w:tr></w:tbl>",
        ]
        .concat();
        assert_eq!(
            tables(&text_of(&wider)),
            [[vec!["head", "", ""], vec!["a", "b", "c"]]]
        );

        for (name, bytes) in fixture::all() {
            let document = Document::open(bytes.as_slice()).expect("opens");
            let expected = expected::table_rows(&document);
            let found: Vec<usize> = tables(&extract(&bytes).0)
                .iter()
                .map(|table| table.len())
                .collect();
            assert_eq!(found.len(), expected.len(), "{name}");
            for (found, expected) in found.iter().zip(&expected) {
                assert!(
                    found >= expected,
                    "{name}: {found} rows, {expected} expected"
                );
            }
        }
    }
}
