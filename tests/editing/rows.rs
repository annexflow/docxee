//! Rows inserted and deleted: the bytes a new row adds and a deleted row takes out, what
//! a copy keeps of its template, vertical merges and header rows kept as they were, and
//! batches whose addresses name the rows of their base revision.

use docxee::{Address, Document, Edit, Limits, ParagraphStyle, Picture, Position};

use crate::compare;
use crate::fixture;
use crate::pictures;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// The cells of the fixture's first row, as a copy writes them: their properties, and an
/// empty paragraph each, since the template's paragraphs have no properties.
const FIRST_ROW_COPY: &str = concat!(
    r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p/></w:tc>"#,
    r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p/></w:tc></w:tr>"#
);

/// The saved main part is the original with the new row's element put in next to its
/// template, and nothing else; every other part is copied, and the document reopens as
/// the edited one reads.
#[test]
fn a_new_row_adds_its_element_next_to_its_template_and_nothing_else() {
    let original = fixture::word_like();
    let plain_copy = "<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>";
    let total_copy = concat!(
        r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc>"#,
        "<w:tc><w:p/></w:tc></w:tr>"
    );
    for (address, position, new, copy, before) in [
        (
            "t1.r1",
            Position::Before,
            "t1.r1",
            FIRST_ROW_COPY,
            "<w:tr><w:tc><w:tcPr>",
        ),
        (
            "t1.r1",
            Position::After,
            "t1.r2",
            FIRST_ROW_COPY,
            "\n<w:tr><w:tc><w:p><w:r><w:t>Paper",
        ),
        (
            "t1.r2",
            Position::Before,
            "t1.r2",
            plain_copy,
            "<w:tr><w:tc><w:p><w:r><w:t>Paper",
        ),
        ("t1.r3", Position::After, "t1.r4", total_copy, "\n<w:sdt>"),
        // The last row of the nested table, in a cell of a wrapped row.
        (
            "t1.r4.c1.t1.r1",
            Position::After,
            "t1.r4.c1.t1.r2",
            "<w:tr><w:tc><w:p/></w:tc></w:tr>",
            "</w:tbl><w:p/></w:tc>",
        ),
    ] {
        let mut document = Document::open(original.as_slice()).expect("opens");
        let row = document
            .insert_row(&parse(address), position)
            .expect(address);
        assert_eq!(row, parse(new), "{address}");
        let cells = copy.matches("<w:tc>").count();
        assert_eq!(
            document.block_text(&row).as_deref(),
            Some("\n".repeat(cells - 1).as_str()),
            "{address}"
        );

        let saved = document.save().expect("saves");
        let (before_main, after_main) = (main(&original), main(&saved));
        let at = added(&before_main, &after_main).expect("one run of bytes is added");
        assert_eq!(&after_main[at.clone()], copy, "{address}");
        assert!(after_main[at.end..].starts_with(before), "{address}");
        assert_eq!(
            others(compare::raw_entries(&saved)),
            others(compare::raw_entries(&original)),
            "{address}"
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document), "{address}");
        assert_eq!(grid(&reopened), grid(&document), "{address}");
    }
}

/// The saved main part is the original less the row's element, byte for byte, and the
/// rows after it are numbered anew.
#[test]
fn a_deleted_row_leaves_out_its_element_and_nothing_else() {
    let original = fixture::word_like();
    for (address, text) in [
        ("t1.r1", "Item\nQty\nPrice"),
        ("t1.r2", "Paper A4\n10\n4 500"),
        ("t1.r3", "Total\n4 500"),
    ] {
        let mut document = Document::open(original.as_slice()).expect("opens");
        let before = document.text();
        document.delete_block(&parse(address)).expect(address);
        assert_eq!(
            document.text(),
            before.replacen(&format!("{text}\n"), "", 1),
            "{address}"
        );
        let saved = document.save().expect("saves");
        let (before_main, after_main) = (main(&original), main(&saved));
        let at = added(&after_main, &before_main).expect("one run of bytes is taken out");
        let row = &before_main[at];
        assert!(
            row.starts_with("<w:tr>")
                && row.ends_with("</w:tr>")
                && row.matches("<w:tr>").count() == 1,
            "{address}: {row}"
        );
        assert_eq!(
            others(compare::raw_entries(&saved)),
            others(compare::raw_entries(&original)),
            "{address}"
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document), "{address}");
    }
}

/// A copy keeps what lays the row and its cells out, elements docxee does not know
/// included, and leaves out what belongs to the template alone: tracked changes, ids, a
/// section break, conditional formatting, alternate content, a legacy horizontal merge and
/// a vertical merge nothing continues. A copy of the copy is the same row.
#[test]
fn a_copy_keeps_the_layout_and_leaves_out_what_belongs_to_the_template() {
    let body = concat!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="4000"/><w:gridCol w:w="4000"/></w:tblGrid>"#,
        r#"<w:tr w:rsidR="00A1" x:paraId="1A2B" xmlns:y="urn:y">"#,
        r#"<w:tblPrEx><w:tblBorders><w:top w:val="single"/></w:tblBorders>"#,
        r#"<w:tblPrExChange w:id="9" w:author="A"><w:tblPrEx/></w:tblPrExChange></w:tblPrEx>"#,
        r#"<w:trPr><w:cnfStyle w:firstRow="1"/><w:cantSplit/><w:ins w:id="1" w:author="A"/>"#,
        r#"<w:trPrChange w:id="2" w:author="A"><w:trPr/></w:trPrChange></w:trPr>"#,
        r#"<w:tc x:id="c1"><w:tcPr><w:cnfStyle w:val="100000000000"/><w:tcW w:w="4000" w:type="dxa"/>"#,
        r#"<w:hMerge w:val="restart"/><w:shd w:val="clear" w:fill="FF0000"/><y:mark y:v="1"/>"#,
        r#"<mc:AlternateContent><mc:Choice Requires="x"><w:vMerge w:val="restart"/></mc:Choice>"#,
        r#"<mc:Fallback><w:shd w:val="clear" w:fill="00FF00"/></mc:Fallback></mc:AlternateContent>"#,
        r#"<w:cellIns w:id="3" w:author="A"/>"#,
        r#"<w:tcPrChange w:id="4" w:author="A"><w:tcPr/></w:tcPrChange></w:tcPr>"#,
        r#"<w:p w:rsidR="00A1" x:paraId="3C4D"><w:pPr><w:pStyle w:val="Heading1"/>"#,
        r#"<w:cnfStyle w:firstRow="1"/><w:jc w:val="center"/>"#,
        r#"<w:rPr><w:ins w:id="5" w:author="A"/><w:b/></w:rPr>"#,
        r#"<w:pPrChange w:id="6" w:author="A"><w:pPr/></w:pPrChange></w:pPr>"#,
        r#"<w:bookmarkStart w:id="7" w:name="b"/><w:r><w:t>Text</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p>"#,
        r#"<w:p><w:pPr><w:jc w:val="right"/></w:pPr><w:r><w:t>Second</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:vMerge w:val="restart"/>"#,
        r#"<w:cellMerge w:id="8" w:author="A" w:vMerge="rest"/></w:tcPr>"#,
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="12240"/></w:sectPr></w:pPr><w:r><w:t>Cell</w:t></w:r></w:p>"#,
        r#"</w:tc><w:tc><w:tcPr><w:cellDel w:id="10" w:author="A"/></w:tcPr>"#,
        r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/>"#,
        r#"<w:numberingChange w:id="11" w:author="A" w:original="1."/></w:numPr>"#,
        r#"<w:rPr><w:del w:id="12" w:author="A"/><w:moveFrom w:id="13" w:author="A"/>"#,
        r#"<w:moveTo w:id="14" w:author="A"/><w:rPrChange w:id="15" w:author="A"><w:rPr/></w:rPrChange>"#,
        r#"</w:rPr></w:pPr></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let copy = concat!(
        r#"<w:tr xmlns:y="urn:y"><w:tblPrEx><w:tblBorders><w:top w:val="single"/></w:tblBorders>"#,
        r#"</w:tblPrEx><w:trPr><w:cantSplit/></w:trPr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/>"#,
        r#"<w:shd w:val="clear" w:fill="FF0000"/><y:mark y:v="1"/></w:tcPr>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/><w:jc w:val="center"/><w:rPr><w:b/></w:rPr></w:pPr></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:pPr/></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr/><w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr>"#,
        r#"<w:rPr/></w:pPr></w:p></w:tc></w:tr>"#
    );
    let original = fixture::with_body(body, Some(""), "styles.xml");
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = document.save().expect("saves");
    let at = added(&main(&original), &main(&saved)).expect("one run of bytes is added");
    assert_eq!(&main(&saved)[at], copy);

    // The new row is a template like any other.
    let mut document = Document::open(saved.as_slice()).expect("reopens");
    document
        .insert_row(&parse("t1.r2"), Position::After)
        .expect("copies the copy");
    let twice = document.save().expect("saves");
    let at = added(&main(&saved), &main(&twice)).expect("one run of bytes is added");
    assert_eq!(&main(&twice)[at], copy);
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    document
        .insert_row(&parse("t1.r2"), Position::Before)
        .expect("copies an inserted row");
    assert_eq!(main(&document.save().expect("saves")), main(&twice));
}

/// Custom XML in a cell holds blocks but is not one: a cell's properties after an empty
/// one count for a copy as they do for the index.
#[test]
fn properties_after_custom_xml_in_a_cell_are_copied() {
    let cell = concat!(
        r#"<w:tc><w:customXml w:element="a"/><w:tcPr><w:gridSpan w:val="2"/></w:tcPr>"#,
        "<w:p/></w:tc>"
    );
    let mut document = open(&format!("<w:tbl><w:tr>{cell}</w:tr></w:tbl><w:p/>"));
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("copies the row");
    assert_eq!(grid(&document)[1], ("t1.r2.c1".to_owned(), 1, 2, 1, false));
    let copy = r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc></w:tr>"#;
    let saved = main(&document.save().expect("saves"));
    assert!(
        saved.contains(&format!("{cell}</w:tr>{copy}</w:tbl>")),
        "{saved}"
    );
}

/// A paragraph edited before the copy is copied as edited, and an inserted one as
/// written; a cell whose first block is a table takes its first paragraph's properties.
/// A copy made before an edit, or by a batch that was refused, does not stand in for the
/// row as it is now.
#[test]
fn a_copy_takes_the_first_paragraphs_as_they_are_now() {
    let body = concat!(
        "<w:tbl><w:tr>",
        r#"<w:tc><w:p><w:r><w:t>Edited</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p><w:pPr><w:jc w:val="right"/></w:pPr></w:p></w:tc>"#,
        "</w:tr></w:tbl><w:p/>"
    );
    let original = fixture::word_like();
    let styles = compare::parts(&original)["word/styles.xml"].clone();
    let bytes = fixture::with_body(
        body,
        Some(std::str::from_utf8(&styles).expect("UTF-8")),
        "styles.xml",
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts before the edit");
    document
        .set_paragraph_style(&parse("t1.r1.c1.p1"), ParagraphStyle::Quote)
        .expect("styles");
    let row = document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = document.save().expect("saves");
    let written = main(&saved);
    let quote = written
        .split("<w:pStyle w:val=\"")
        .nth(1)
        .and_then(|rest| rest.split('"').next())
        .expect("the edited paragraph has a style")
        .to_owned();
    let copy = format!(
        concat!(
            r#"<w:tr><w:tc><w:p><w:pPr><w:pStyle w:val="{}"/></w:pPr></w:p></w:tc>"#,
            r#"<w:tc><w:p><w:pPr><w:jc w:val="right"/></w:pPr></w:p></w:tc></w:tr>"#
        ),
        quote
    );
    let before = concat!(
        r#"<w:tr><w:tc><w:p/></w:tc>"#,
        r#"<w:tc><w:p><w:pPr><w:jc w:val="right"/></w:pPr></w:p></w:tc></w:tr>"#
    );
    assert!(
        written.contains(&format!("</w:tr>{copy}{before}</w:tbl>")),
        "{written}"
    );
    assert_eq!(row, parse("t1.r2"));

    let row = r#"<w:tr><w:tc><w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>"#;
    let mut document = open(&format!("<w:tbl>{row}</w:tbl><w:p/>"));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::set_paragraph_style(parse("t1.r1.c1.p1"), ParagraphStyle::Quote),
                Edit::insert_row(parse("t1.r1"), Position::After),
                Edit::replace_text(parse("p1"), "nowhere", "anything"),
            ],
        )
        .expect_err("refused");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let copy = r#"<w:tr><w:tc><w:p><w:pPr><w:jc w:val="center"/></w:pPr></w:p></w:tc></w:tr>"#;
    let saved = main(&document.save().expect("saves"));
    assert!(saved.contains(&format!("{row}{copy}</w:tbl>")), "{saved}");
}

/// Copies of two rows of different widths each take their own row's properties, whatever
/// was copied before them, and however their rows sit next to new ones.
#[test]
fn each_copy_takes_its_own_rows_properties() {
    let row = |width: u32, paragraph: &str| {
        format!(
            r#"<w:tr><w:tc><w:tcPr><w:tcW w:w="{width}" w:type="dxa"/></w:tcPr>{paragraph}</w:tc></w:tr>"#
        )
    };
    let (narrow, wide) = (row(100, "<w:p/>"), row(200, "<w:p/>"));
    let mut document = open(&format!("<w:tbl>{narrow}{wide}</w:tbl><w:p/>"));
    for address in ["t1.r1", "t1.r3"] {
        document
            .insert_row(&parse(address), Position::After)
            .expect(address);
    }
    let saved = main(&document.save().expect("saves"));
    let rows = [&narrow, &narrow, &wide, &wide]
        .map(String::as_str)
        .concat();
    assert!(saved.contains(&format!("<w:tbl>{rows}</w:tbl>")), "{saved}");

    // The wide row's paragraph is edited, so no paragraph of it is read from its bytes,
    // and a row is inserted right before it.
    let mut document = open(&format!("<w:tbl>{narrow}{wide}</w:tbl><w:p/>"));
    document
        .set_paragraph_style(&parse("t1.r2.c1.p1"), ParagraphStyle::Quote)
        .expect("styles");
    for address in ["t1.r1", "t1.r2", "t1.r4"] {
        document
            .insert_row(&parse(address), Position::After)
            .expect(address);
    }
    let saved = main(&document.save().expect("saves"));
    let widths: Vec<&str> = saved
        .split(r#"<w:tcW w:w=""#)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect();
    assert_eq!(widths, ["100", "100", "100", "200", "200"]);
}

/// A row written where the place binds the WordprocessingML namespace to another prefix
/// declares `w` itself, its copied properties keep the prefixes they were written with and
/// declare `w` as the place binds it, and the saved document reads as the edited one.
#[test]
fn a_new_row_declares_the_prefix_its_place_lacks() {
    let xml = format!(
        concat!(
            r#"<ww:document xmlns:ww="{w}" xmlns:w="urn:other"><ww:body><ww:tbl><ww:tr>"#,
            r#"<ww:tc><ww:tcPr><ww:tcW ww:w="100" ww:type="dxa"/><w:mark w:v="1"/></ww:tcPr>"#,
            r#"<ww:p><ww:pPr><ww:jc ww:val="left"/></ww:pPr><ww:r><ww:t>A</ww:t></ww:r></ww:p></ww:tc>"#,
            r#"</ww:tr></ww:tbl><ww:p/></ww:body></ww:document>"#
        ),
        w = W
    );
    let original = fixture::with_part(
        &fixture::with_body("<w:p/>", Some(""), "styles.xml"),
        "word/document.xml",
        xml.as_bytes(),
    );
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    document
        .insert_row(&parse("t1.r2"), Position::After)
        .expect("copies the new row");
    document.delete_block(&parse("t1.r1")).expect("deletes");
    let saved = document.save().expect("saves");
    let copy = format!(
        concat!(
            r#"<w:tr xmlns:w="{w}"><w:tc><ww:tcPr xmlns:w="urn:other">"#,
            r#"<ww:tcW ww:w="100" ww:type="dxa"/><w:mark w:v="1"/></ww:tcPr>"#,
            r#"<w:p><ww:pPr><ww:jc ww:val="left"/></ww:pPr></w:p></w:tc></w:tr>"#
        ),
        w = W
    );
    assert!(
        main(&saved).contains(&format!("<ww:tbl>{copy}{copy}</ww:tbl>")),
        "{}",
        main(&saved)
    );
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// A prefix the template's row binds is declared once on the new row's `w:tr`, however many
/// cells use it; one a cell binds is declared on the cell's properties, and so is one bound
/// to another namespace around some cells than the row binds. The place's own bindings,
/// however many, are not declared again, and the copy reads back under them.
#[test]
fn a_new_row_declares_once_what_its_cells_share() {
    let cell = |around: &str, prefix: &str| {
        format!(
            r#"<w:tc{around}><w:tcPr><{prefix}:x/></w:tcPr><w:p><w:pPr><{prefix}:y/></w:pPr></w:p></w:tc>"#
        )
    };
    let body = format!(
        concat!(
            r#"<w:tbl><w:tr xmlns:a="urn:a">{}{}{}"#,
            r#"<w:customXml w:element="e" xmlns:a="urn:other">{}</w:customXml></w:tr></w:tbl><w:p/>"#
        ),
        cell("", "a"),
        cell("", "a"),
        cell(r#" xmlns:b="urn:b""#, "b"),
        cell("", "a"),
    );
    let mut document = open(&body);
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = document.save().expect("saves");
    let copy = |declared: &str, prefix: &str| {
        format!(
            r#"<w:tc><w:tcPr{declared}><{prefix}:x/></w:tcPr><w:p><w:pPr{declared}><{prefix}:y/></w:pPr></w:p></w:tc>"#
        )
    };
    let expected = format!(
        r#"</w:tr><w:tr xmlns:a="urn:a">{}{}{}{}</w:tr></w:tbl>"#,
        copy("", "a"),
        copy("", "a"),
        copy(r#" xmlns:b="urn:b""#, "b"),
        copy(r#" xmlns:a="urn:other""#, "a"),
    );
    assert!(main(&saved).contains(&expected), "{}", main(&saved));
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    // Six hundred bindings in scope, more than an element may declare, half on the root
    // and half on the table: the row is read back under them, not inside a wrapper that
    // declares them all.
    let mut xml = format!(r#"<w:document xmlns:w="{W}""#);
    for index in 0..300 {
        xml.push_str(&format!(r#" xmlns:r{index}="urn:r{index}""#));
    }
    xml.push_str("><w:body><w:tbl");
    for index in 0..300 {
        xml.push_str(&format!(r#" xmlns:t{index}="urn:t{index}""#));
    }
    xml.push_str("><w:tr><w:tc><w:tcPr><r7:x t9:v=\"1\"/></w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/></w:body></w:document>");
    let original = fixture::with_part(
        &fixture::with_body("<w:p/>", Some(""), "styles.xml"),
        "word/document.xml",
        xml.as_bytes(),
    );
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::Before)
        .expect("inserts");
    let saved = document.save().expect("saves");
    assert!(
        main(&saved)
            .contains(r#"<w:tr><w:tc><w:tcPr><r7:x t9:v="1"/></w:tcPr><w:p/></w:tc></w:tr><w:tr>"#),
        "{}",
        main(&saved)
    );
    Document::open(saved).expect("reopens");
}

/// The default namespace counts as bound where a new row goes, to none where nothing
/// declares it, so that a property that finds it bound otherwise declares it on itself,
/// and the unprefixed names of other properties keep their namespace. The properties of a
/// paragraph an edit rewrote find the declarations of the row, its cell and the custom XML
/// around them as those read from the row's bytes do: a prefix bound outside the cell is
/// pinned on the new row, one bound in the cell declared on the property.
#[test]
fn a_copy_binds_names_as_the_row_holds_them_edited_or_not() {
    let mut document = open(concat!(
        r#"<w:tbl><w:tr><w:trPr><foo/></w:trPr><w:customXml w:element="c" xmlns="urn:x">"#,
        r#"<w:tc><w:tcPr><bar/></w:tcPr><w:p/></w:tc></w:customXml></w:tr></w:tbl><w:p/>"#
    ));
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = document.save().expect("saves");
    let expected = concat!(
        r#"</w:tr><w:tr><w:trPr><foo/></w:trPr>"#,
        r#"<w:tc><w:tcPr xmlns="urn:x"><bar/></w:tcPr><w:p/></w:tc></w:tr></w:tbl>"#
    );
    assert!(main(&saved).contains(expected), "{}", main(&saved));

    let rows = [
        (
            concat!(
                r#"<w:tr><w:tc><w:tcPr><bar/></w:tcPr><w:p/></w:tc><w:tc xmlns="urn:x">"#,
                r#"<w:p><w:pPr><baz/></w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:tc></w:tr>"#
            ),
            "t1.r1.c2.p1",
            concat!(
                r#"<w:tr><w:tc><w:tcPr><bar/></w:tcPr><w:p/></w:tc>"#,
                r#"<w:tc><w:p><w:pPr xmlns="urn:x"><baz/></w:pPr></w:p></w:tc></w:tr></w:tbl>"#
            ),
        ),
        (
            concat!(
                r#"<w:tr><w:customXml w:element="r" xmlns:b="urn:row"><w:tc xmlns:a="urn:cell">"#,
                r#"<w:customXml w:element="c" xmlns:c="urn:inner"><w:p><w:pPr><a:k/><b:k/><c:k/>"#,
                r#"</w:pPr><w:r><w:t>x</w:t></w:r></w:p></w:customXml></w:tc></w:customXml></w:tr>"#
            ),
            "t1.r1.c1.p1",
            concat!(
                r#"<w:tr xmlns:b="urn:row"><w:tc><w:p><w:pPr xmlns:a="urn:cell" "#,
                r#"xmlns:c="urn:inner"><a:k/><b:k/><c:k/></w:pPr></w:p></w:tc></w:tr></w:tbl>"#
            ),
        ),
    ];
    for (row, paragraph, copy) in rows {
        for edited in [false, true] {
            let mut document = open(&format!("<w:tbl>{row}</w:tbl><w:p/>"));
            if edited {
                document
                    .replace_text(&parse(paragraph), "x", "y")
                    .expect("replaces");
            }
            document
                .insert_row(&parse("t1.r1"), Position::After)
                .expect("inserts");
            let saved = document.save().expect("saves");
            assert!(
                main(&saved).contains(&format!("</w:tr>{copy}")),
                "edited {edited}: {}",
                main(&saved)
            );
            Document::open(saved).expect("reopens");
        }
    }
}

/// Markup compatibility's attributes name prefixes in their values, and a copy binds them
/// as it binds the names of elements: `mc:Ignorable` on a copied property keeps naming the
/// namespace it named. Such an attribute on an element a copy leaves out around a
/// property, the row or a cell, would no longer apply to the copy, which is refused.
#[test]
fn markup_compatibility_is_kept_with_a_copy_or_refused() {
    let body = concat!(
        r#"<w:tbl><w:tr xmlns:w15="urn:w15" xmlns:w16="urn:w16">"#,
        r#"<w:trPr mc:Ignorable="w15" mc:ProcessContent="w16:wrap"><w:cantSplit/></w:trPr>"#,
        r#"<w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let mut document = open(body);
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = document.save().expect("saves");
    let expected = concat!(
        r#"<w:tr xmlns:w15="urn:w15" xmlns:w16="urn:w16">"#,
        r#"<w:trPr mc:Ignorable="w15" mc:ProcessContent="w16:wrap"><w:cantSplit/></w:trPr>"#,
        r#"<w:tc><w:p/></w:tc></w:tr></w:tbl>"#
    );
    assert!(main(&saved).contains(expected), "{}", main(&saved));
    Document::open(saved).expect("reopens");

    for (row, refused) in [
        (
            r#"<w:tr mc:Ignorable="y" xmlns:y="urn:y"><w:trPr><y:a/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#,
            true,
        ),
        (
            r#"<w:tr><w:tc mc:Ignorable="x"><w:tcPr><x:a/></w:tcPr><w:p/></w:tc></w:tr>"#,
            true,
        ),
        (
            r#"<w:tr><w:tc><w:p mc:Ignorable="x"><w:pPr><x:a/></w:pPr></w:p></w:tc></w:tr>"#,
            true,
        ),
        (
            r#"<w:tr><w:tc mc:Ignorable="x"><w:p/></w:tc></w:tr>"#,
            false,
        ),
    ] {
        let mut document = open(&format!("<w:tbl>{row}</w:tbl><w:p/>"));
        let inserted = document.insert_row(&parse("t1.r1"), Position::After);
        match inserted {
            Err(error) => {
                assert!(refused, "{row}: {error}");
                assert_eq!(error.code(), "malformed_block", "{row}");
            }
            Ok(_) => assert!(!refused, "{row}"),
        }
    }
    // The properties of an edited paragraph are copied from its edit, under the same
    // rule.
    let mut document = open(concat!(
        r#"<w:tbl><w:tr><w:tc mc:Ignorable="x"><w:p><w:pPr><x:a/></w:pPr>"#,
        r#"<w:r><w:t>text</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    ));
    document
        .replace_text(&parse("t1.r1.c1.p1"), "text", "words")
        .expect("replaces");
    let error = document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect_err("refused");
    assert_eq!(error.code(), "malformed_block");
    // What is read around a paragraph is read around the one a cell starts with now,
    // edited or not, once the paragraph before it is deleted.
    for edited in [false, true] {
        let mut document = open(concat!(
            r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p>"#,
            r#"<w:customXml w:element="e" xmlns:z="urn:z" mc:Ignorable="z">"#,
            r#"<w:p><w:pPr><z:k/></w:pPr><w:r><w:t>B</w:t></w:r></w:p></w:customXml>"#,
            r#"</w:tc></w:tr></w:tbl><w:p/>"#
        ));
        document
            .delete_block(&parse("t1.r1.c1.p1"))
            .expect("deletes");
        if edited {
            document
                .set_paragraph_style(&parse("t1.r1.c1.p1"), ParagraphStyle::Title)
                .expect("styles");
        }
        let error = document
            .insert_row(&parse("t1.r1"), Position::After)
            .expect_err("refused");
        assert_eq!(error.code(), "malformed_block", "edited {edited}");
    }
}

/// A strict document gets its rows in the strict vocabulary, merged as a transitional one
/// is.
#[test]
fn a_strict_document_gets_strict_rows() {
    let transitional = fixture::with_body(&merged_body(), Some(""), "styles.xml");
    let strict = main(&transitional).replace(W, W_STRICT);
    let strict = fixture::with_part(&transitional, "word/document.xml", strict.as_bytes());
    let mut grids = Vec::new();
    for bytes in [transitional, strict] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        document
            .insert_row(&parse("t1.r1"), Position::After)
            .expect("inserts");
        document.delete_block(&parse("t1.r4")).expect("deletes");
        let saved = document.save().expect("saves");
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(grid(&reopened), grid(&document));
        grids.push(grid(&document));
    }
    assert_eq!(grids[0], grids[1]);
    assert_eq!(grids[0][0], ("t1.r1.c1".to_owned(), 1, 1, 3, false));
}

/// A vertical merge grows by the rows inserted inside it and shrinks by the rows deleted
/// from it; a row put above or below it, or deleted there, leaves it as it was.
#[test]
fn a_merge_grows_and_shrinks_with_the_rows_inside_it() {
    let continues = r#"<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc><w:tc><w:tcPr/><w:p/></w:tc></w:tr>"#;
    let own = r#"<w:tr><w:tc><w:tcPr/><w:p/></w:tc><w:tc><w:tcPr/><w:p/></w:tc></w:tr>"#;
    for (address, position, index, copy, span) in [
        ("t1.r1", Position::Before, 0, own, 3),
        ("t1.r1", Position::After, 1, continues, 4),
        ("t1.r2", Position::Before, 1, continues, 4),
        ("t1.r3", Position::After, 3, own, 3),
        ("t1.r4", Position::After, 4, own, 3),
    ] {
        let mut document = open(&merged_body());
        document
            .insert_row(&parse(address), position)
            .expect(address);
        let top = grid(&document)
            .into_iter()
            .find(|cell| cell.1 == 1 && cell.3 > 1)
            .expect("the merge has a top");
        assert_eq!(top.3, span, "{address} {position:?}");
        let saved = document.save().expect("saves");
        let mut rows = merged_rows();
        rows.insert(index, copy.to_owned());
        assert!(
            main(&saved).contains(&format!("<w:tbl>{}</w:tbl>", rows.concat())),
            "{address} {position:?}"
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(grid(&reopened), grid(&document), "{address} {position:?}");
    }

    for (address, span) in [("t1.r2", 2), ("t1.r3", 2), ("t1.r4", 3)] {
        let mut document = open(&merged_body());
        document.delete_block(&parse(address)).expect(address);
        assert_eq!(grid(&document)[0].3, span, "{address}");
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(grid(&reopened), grid(&document), "{address}");
    }
    let mut document = open(&merged_body());
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("t1.r3")),
                Edit::delete_block(parse("t1.r2")),
            ],
        )
        .expect("deletes the merge's continuations");
    assert_eq!(grid(&document)[0], ("t1.r1.c1".to_owned(), 1, 1, 1, false));
}

/// An edit that would end, cut or join a merge rather than resize it is refused: the
/// row a merge starts at while the row below continues it, and a place where a cell that
/// continues with no cell above it would join one.
#[test]
fn an_edit_that_would_end_or_join_a_merge_is_refused() {
    let mut document = open(&merged_body());
    let error = document
        .delete_block(&parse("t1.r1"))
        .expect_err("the merge starts there");
    assert_eq!(error.code(), "vertical_merge");
    assert_eq!(error.address(), Some(&parse("t1.r1")));

    // The cell at the second column of the third row continues no cell: none starts there
    // in the row above.
    let body = format!(
        "<w:tbl>{}{}{}</w:tbl><w:p/>",
        r#"<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:tcPr><w:gridSpan w:val="2"/></w:tcPr><w:p/></w:tc></w:tr>"#,
        r#"<w:tr><w:tc><w:p/></w:tc><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>"#,
    );
    let mut document = open(&body);
    let before = grid(&document);
    for (address, position) in [("t1.r3", Some(Position::Before)), ("t1.r2", None)] {
        let error = match position {
            Some(position) => document.insert_row(&parse(address), position),
            None => document
                .delete_block(&parse(address))
                .map(|()| parse(address)),
        }
        .expect_err(address);
        assert_eq!(error.code(), "vertical_merge", "{address}");
    }
    assert_eq!(grid(&document), before);
    document
        .insert_row(&parse("t1.r2"), Position::Before)
        .expect("the new row's cell spans the second column");
    document
        .insert_row(&parse("t1.r4"), Position::After)
        .expect("no row below");
    let cells = grid(&document);
    assert_eq!(
        cells[cells.len() - 3],
        ("t1.r4.c2".to_owned(), 2, 1, 1, false)
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(grid(&reopened), cells);
}

/// Grid columns that saturate start several cells at one column, and a continuation joins
/// the first of them. A new row is merged as the index reads it, so the grid reads the
/// same before saving and after.
#[test]
fn a_merge_at_a_saturated_column_reads_the_same_after_saving() {
    let wide = r#"<w:tc><w:tcPr><w:gridSpan w:val="4294967295"/></w:tcPr><w:p/></w:tc>"#;
    let cell = |merge: &str, text: &str| {
        format!(r#"<w:tc><w:tcPr>{merge}</w:tcPr><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc>"#)
    };
    let body = format!(
        "<w:tbl><w:tr>{wide}{}<w:tc><w:p/></w:tc></w:tr><w:tr>{wide}{}</w:tr></w:tbl><w:p/>",
        cell(r#"<w:vMerge w:val="restart"/>"#, "top"),
        cell("<w:vMerge/>", "below"),
    );
    let mut document = open(&body);
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let cells = grid(&document);
    let top = usize::try_from(u32::MAX).expect("a column fits");
    let at = |address: &str| {
        cells
            .iter()
            .find(|cell| cell.0 == address)
            .cloned()
            .expect(address)
    };
    assert_eq!(at("t1.r1.c2"), ("t1.r1.c2".to_owned(), top, 1, 3, false));
    assert!(at("t1.r2.c2").4 && !at("t1.r2.c3").4 && at("t1.r3.c2").4);
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(grid(&reopened), cells);

    // Two cells below continue at one column, both joining the one new cell there: the
    // merge grows by that one cell.
    let before = r#"<w:trPr><w:gridBefore w:val="4294967295"/></w:trPr>"#;
    let body = format!(
        "<w:tbl><w:tr>{before}{}{}</w:tr><w:tr>{before}{}{}</w:tr></w:tbl><w:p/>",
        cell(r#"<w:vMerge w:val="restart"/>"#, "top"),
        cell("", "next"),
        cell("<w:vMerge/>", "a"),
        cell("<w:vMerge/>", "b"),
    );
    let mut document = open(&body);
    let span = |document: &Document| {
        grid(document)
            .into_iter()
            .find(|cell| cell.0 == "t1.r1.c1")
            .expect("the top")
            .3
    };
    let spanned = span(&document);
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    assert_eq!(span(&document), spanned + 1);
    let cells = grid(&document);
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(grid(&reopened), cells);
}

/// A cell that continues a merge takes `w:vMerge` where the schema orders it among the
/// properties it copies, which leave out the template's conditional formatting.
#[test]
fn a_continuation_takes_its_place_among_the_properties() {
    let row = |formatting: &str, merge: &str| {
        format!(
            concat!(
                r#"<w:tr><w:tc><w:tcPr>{}<w:tcW w:w="900" w:type="dxa"/><w:gridSpan w:val="1"/>"#,
                r#"{}<w:shd w:val="clear" w:fill="EEEEEE"/></w:tcPr><w:p/></w:tc></w:tr>"#
            ),
            formatting, merge
        )
    };
    let formatting = r#"<w:cnfStyle w:val="000000000000"/>"#;
    let body = format!(
        "<w:tbl>{}{}</w:tbl><w:p/>",
        row(formatting, r#"<w:vMerge w:val="restart"/>"#),
        row(formatting, "<w:vMerge/>")
    );
    let mut document = open(&body);
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    let saved = main(&document.save().expect("saves"));
    let expected = format!(
        "<w:tbl>{}{}{}</w:tbl>",
        row(formatting, r#"<w:vMerge w:val="restart"/>"#),
        row("", "<w:vMerge/>"),
        row(formatting, "<w:vMerge/>")
    );
    assert!(saved.contains(&expected), "{saved}");

    // An empty `w:tcPr` is opened for the merge, in its own prefix.
    let row = |properties: &str| format!("<w:tr><w:tc>{properties}<w:p/></w:tc></w:tr>");
    let body = format!(
        "<w:tbl>{}{}</w:tbl><w:p/>",
        row(r#"<w:tcPr><w:vMerge w:val="restart"/></w:tcPr>"#),
        row("<w:tcPr><w:vMerge/></w:tcPr>")
    );
    let mut document = open(&body);
    document
        .insert_row(&parse("t1.r2"), Position::Before)
        .expect("inserts");
    let saved = main(&document.save().expect("saves"));
    let continues = row("<w:tcPr><w:vMerge/></w:tcPr>");
    assert!(
        saved.contains(&format!("</w:tr>{continues}{continues}</w:tbl>")),
        "{saved}"
    );
}

/// The new row repeats as a header only inside the table's first rows that all repeat, so
/// that it neither cuts them short nor marks a row Word would not repeat.
#[test]
fn a_new_row_is_a_header_only_among_the_leading_header_rows() {
    let header = "<w:tr><w:trPr><w:tblHeader/></w:trPr><w:tc><w:p/></w:tc></w:tr>";
    let body = format!(
        "<w:tbl>{header}{header}<w:tr><w:trPr/><w:tc><w:p/></w:tc></w:tr>{header}</w:tbl><w:p/>"
    );
    let plain = "<w:tr><w:trPr/><w:tc><w:p/></w:tc></w:tr>";
    for (address, position, index, copy) in [
        ("t1.r1", Position::Before, 0, header),
        ("t1.r1", Position::After, 1, header),
        ("t1.r2", Position::After, 2, plain),
        ("t1.r3", Position::After, 3, plain),
        ("t1.r4", Position::Before, 3, plain),
        ("t1.r4", Position::After, 4, plain),
    ] {
        let mut document = open(&body);
        document
            .insert_row(&parse(address), position)
            .expect(address);
        let mut rows = vec![header, header, plain, header];
        rows.insert(index, copy);
        let saved = main(&document.save().expect("saves"));
        assert!(
            saved.contains(&format!("<w:tbl>{}</w:tbl>", rows.concat())),
            "{address} {position:?}: {saved}"
        );
    }

    // A row whose `w:tblHeader` is off does not repeat, and its copy drops the element.
    let off = r#"<w:tr><w:trPr><w:tblHeader w:val="0"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#;
    let mut document = open(&format!("<w:tbl>{off}</w:tbl><w:p/>"));
    document
        .insert_row(&parse("t1.r1"), Position::Before)
        .expect("inserts");
    let saved = main(&document.save().expect("saves"));
    assert!(
        saved.contains(&format!("<w:tbl>{plain}{off}</w:tbl>")),
        "{saved}"
    );
}

/// A row held by a row-level content control or custom XML is neither deleted nor copied;
/// a row next to it is.
#[test]
fn a_wrapped_row_is_neither_deleted_nor_copied() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    for position in [Position::Before, Position::After] {
        let error = document
            .insert_row(&parse("t1.r4"), position)
            .expect_err("wrapped");
        assert_eq!(error.code(), "wrapped_row");
    }
    let error = document.delete_block(&parse("t1.r4")).expect_err("wrapped");
    assert_eq!(error.code(), "wrapped_row");
    assert!(!document.is_edited());

    let body = concat!(
        r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr>"#,
        r#"<w:customXml w:element="line"><w:tr><w:tc><w:p/></w:tc></w:tr></w:customXml></w:tbl><w:p/>"#
    );
    let mut document = open(body);
    assert_eq!(
        document
            .delete_block(&parse("t1.r2"))
            .expect_err("wrapped")
            .code(),
        "wrapped_row"
    );
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("the row before is not wrapped");
    document.delete_block(&parse("t1.r1")).expect("deletes");
    // The table, two rows of one cell and paragraph each, and the paragraph after it.
    assert_eq!(outline(&document).len(), 1 + 2 * 3 + 1);
}

/// A table keeps a row, a new row needs a row to copy, and an address that names no row
/// is refused as it is.
#[test]
fn rows_are_named_by_their_address_and_a_table_keeps_one() {
    let mut document = open("<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>");
    let error = document
        .delete_block(&parse("t1.r1"))
        .expect_err("the only row");
    assert_eq!(error.code(), "required_block");
    for (address, code) in [
        ("p1", "not_a_row"),
        ("t1", "not_a_row"),
        ("t1.r1.c1", "not_a_row"),
        ("t1.r1.c1.p1", "not_a_row"),
        ("t1.r2", "no_such_block"),
        ("t2.r1", "no_such_block"),
        ("p9", "no_such_block"),
    ] {
        let error = document
            .insert_row(&parse(address), Position::After)
            .expect_err(address);
        assert_eq!(error.code(), code, "{address}");
        assert_eq!(error.address(), Some(&parse(address)), "{address}");
    }
    assert_eq!(
        document
            .delete_block(&parse("t1.r2"))
            .expect_err("no such row")
            .code(),
        "no_such_block"
    );
    assert!(!document.is_edited());
    document
        .insert_row(&parse("t1.r1"), Position::Before)
        .expect("inserts");
    document
        .delete_block(&parse("t1.r2"))
        .expect("the table keeps the new row");
    let error = document
        .delete_block(&parse("t1.r1"))
        .expect_err("the only row again");
    assert_eq!(error.code(), "required_block");
}

/// A row is refused for what delete_block refuses a block for: one end of a range that
/// goes on outside it, a comment, a section break. A range it holds whole goes with it.
#[test]
fn a_row_holding_one_end_of_a_range_is_refused() {
    let row = |content: &str| format!("<w:tr><w:tc><w:p>{content}</w:p></w:tc></w:tr>");
    let field = |kind: &str| format!(r#"<w:r><w:fldChar w:fldCharType="{kind}"/></w:r>"#);
    for (first, second, code) in [
        (
            r#"<w:bookmarkStart w:id="1" w:name="b"/>"#.to_owned(),
            r#"<w:bookmarkEnd w:id="1"/>"#.to_owned(),
            Some("cuts_bookmark"),
        ),
        (
            r#"<w:bookmarkStart w:id="1" w:name="b"/><w:bookmarkEnd w:id="1"/>"#.to_owned(),
            String::new(),
            None,
        ),
        (
            r#"<w:commentRangeStart w:id="1"/>"#.to_owned(),
            r#"<w:commentRangeEnd w:id="1"/>"#.to_owned(),
            Some("cuts_comment"),
        ),
        (
            format!("{}{}", field("begin"), field("separate")),
            field("end"),
            Some("cuts_field"),
        ),
        (
            r#"<w:pPr><w:sectPr/></w:pPr>"#.to_owned(),
            String::new(),
            Some("section_break"),
        ),
    ] {
        let body = format!("<w:tbl>{}{}</w:tbl><w:p/>", row(&first), row(&second));
        let mut document = open(&body);
        match code {
            Some(code) => {
                let error = document.delete_block(&parse("t1.r1")).expect_err(code);
                assert_eq!(error.code(), code);
                assert!(!document.is_edited());
            }
            None => document.delete_block(&parse("t1.r1")).expect("whole"),
        }
    }
}

/// A row inserted inside a complex field would join its code or its result.
#[test]
fn a_place_inside_a_complex_field_is_refused() {
    let body = concat!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>QUOTE</w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r></w:p>"#,
        r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>"#,
        r#"<w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#
    );
    let mut document = open(body);
    let error = document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect_err("inside the field");
    assert_eq!(error.code(), "inside_boundary");
    assert!(!document.is_edited());
}

/// Rows a batch inserts after a row keep the batch's order and stay before those it
/// inserts before the next row, and every address names a row or cell of the base
/// revision.
#[test]
fn a_batch_inserts_and_deletes_rows_of_its_base_revision() {
    let original = fixture::word_like();
    let plain = "<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>";
    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_row(parse("t1.r1"), Position::After),
                Edit::insert_row(parse("t1.r2"), Position::Before),
                Edit::insert_row(parse("t1.r1"), Position::After),
                Edit::replace_text(parse("t1.r2.c1"), "Paper A4", "Paper A3"),
            ],
        )
        .expect("applies");
    let saved = document.save().expect("saves");
    let expected = main(&original)
        .replacen(
            "Price</w:t></w:r></w:p></w:tc></w:tr>",
            &format!("Price</w:t></w:r></w:p></w:tc></w:tr>{FIRST_ROW_COPY}{FIRST_ROW_COPY}"),
            1,
        )
        .replacen(
            "<w:tr><w:tc><w:p><w:r><w:t>Paper A4",
            &format!("{plain}<w:tr><w:tc><w:p><w:r><w:t>Paper A3"),
            1,
        );
    assert_eq!(main(&saved), expected);
    assert_eq!(
        document.block_text(&parse("t1.r5")).as_deref(),
        Some("Paper A3\n10\n4 500")
    );

    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p1")),
                Edit::insert_row(parse("t1.r2"), Position::After),
                Edit::replace_text(parse("t1.r3"), "Total", "Sum"),
                Edit::delete_block(parse("t1.r2")),
                Edit::replace_text(parse("t1.r1.c1"), "Item", "Article"),
            ],
        )
        .expect("applies");
    let rows: Vec<Option<String>> = ["t1.r1", "t1.r2", "t1.r3"]
        .iter()
        .map(|row| document.block_text(&parse(row)))
        .collect();
    assert_eq!(
        rows,
        [
            Some("Article\nQty\nPrice".to_owned()),
            Some("\n\n".to_owned()),
            Some("Sum\n4 500".to_owned()),
        ]
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::delete_block(parse("t1.r2")),
                Edit::insert_row(parse("t1.r2"), Position::After),
            ],
        )
        .expect_err("the row is gone");
    assert_eq!(error.code(), "no_such_block");

    // A cell keeps its column: the fragment is in both cells of the row.
    let cell = "<w:tc><w:p><w:r><w:t>x</w:t></w:r></w:p></w:tc>";
    let mut document = open(&format!("<w:tbl><w:tr>{cell}{cell}</w:tr></w:tbl><w:p/>"));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_row(parse("t1.r1"), Position::Before),
                Edit::replace_text(parse("t1.r1.c2"), "x", "y"),
            ],
        )
        .expect("applies");
    assert_eq!(
        document.block_text(&parse("t1.r2")).as_deref(),
        Some("x\ny")
    );
}

/// A new row goes where its address and position say, whatever was inserted next to the
/// row before: after a row, right after its element, and before a row, right before it.
/// The start of a range between two rows stays after the rows inserted after the first
/// and before those inserted before the second, one call at a time or in a batch.
#[test]
fn a_new_row_goes_where_its_address_and_position_say() {
    let row =
        |text: &str| format!("<w:tr><w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr>");
    let start = r#"<w:bookmarkStart w:id="1" w:name="rows"/>"#;
    let body = format!(
        r#"<w:tbl>{}{start}{}<w:bookmarkEnd w:id="1"/></w:tbl><w:p/>"#,
        row("one"),
        row("two")
    );
    let copy = "<w:tr><w:tc><w:p/></w:tc></w:tr>";
    let expected = format!("{}{copy}{start}{copy}{}", row("one"), row("two"));
    let calls = [
        [("t1.r1", Position::After), ("t1.r3", Position::Before)],
        [("t1.r2", Position::Before), ("t1.r1", Position::After)],
    ];
    for calls in calls {
        let mut document = open(&body);
        for (address, position) in calls {
            document
                .insert_row(&parse(address), position)
                .expect(address);
        }
        let saved = document.save().expect("saves");
        assert!(
            main(&saved).contains(&expected),
            "{calls:?}: {}",
            main(&saved)
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document));
    }
    // A row the batch inserted after a row it deleted since stays where that row stood,
    // after what it inserts after the row before, whether the deleted row was original or
    // inserted by an earlier revision.
    let one = "<w:tr><w:trPr><w:cantSplit/></w:trPr><w:tc><w:p/></w:tc></w:tr>";
    let two = r#"<w:tr><w:trPr><w:trHeight w:val="400"/></w:trPr><w:tc><w:p/></w:tc></w:tr>"#;
    for inserted in [false, true] {
        let mut document = if inserted {
            let mut document = open(&format!("<w:tbl>{one}{two}</w:tbl><w:p/>"));
            document
                .insert_row(&parse("t1.r2"), Position::Before)
                .expect("inserts");
            document
        } else {
            open(&format!("<w:tbl>{one}{two}{two}</w:tbl><w:p/>"))
        };
        let base = document.revision();
        document
            .apply(
                base,
                &[
                    Edit::insert_row(parse("t1.r2"), Position::After),
                    Edit::delete_block(parse("t1.r2")),
                    Edit::insert_row(parse("t1.r1"), Position::After),
                ],
            )
            .expect("applies");
        let saved = document.save().expect("saves");
        assert!(
            main(&saved).contains(&format!("<w:tbl>{one}{one}{two}{two}</w:tbl>")),
            "inserted {inserted}: {}",
            main(&saved)
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document));
    }
    for order in [[0, 1], [1, 0]] {
        let edits = [
            Edit::insert_row(parse("t1.r1"), Position::After),
            Edit::insert_row(parse("t1.r2"), Position::Before),
        ];
        let mut document = open(&body);
        let base = document.revision();
        document
            .apply(base, &order.map(|at| edits[at].clone()))
            .expect("applies");
        let saved = document.save().expect("saves");
        assert!(
            main(&saved).contains(&expected),
            "{order:?}: {}",
            main(&saved)
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document));
    }
}

/// The rows of a table stay in the order of the offsets they are written at, whatever a
/// batch inserted and deleted before: a row inserted after a row that the batch deleted
/// since is written where that row ended, so a row inserted after the row before it goes
/// before it. Batches of insertions and deletions drawn at random, revision after revision,
/// in plain and merged tables, save as they read.
#[test]
fn rows_are_saved_as_the_batches_leave_them() {
    let row =
        |text: &str| format!("<w:tr><w:tc><w:p><w:r><w:t>{text}</w:t></w:r></w:p></w:tc></w:tr>");
    let rows = |document: &Document| {
        document
            .blocks()
            .filter(|block| block.kind() == docxee::BlockKind::Row)
            .count()
    };
    let mut document = open(&format!(
        "<w:tbl>{}{}{}</w:tbl><w:p/>",
        row("one"),
        row("two"),
        row("three")
    ));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_row(parse("t1.r2"), Position::After),
                Edit::delete_block(parse("t1.r2")),
                Edit::insert_row(parse("t1.r1"), Position::After),
            ],
        )
        .expect("applies");
    assert_eq!(rows(&document), 4);
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut draw = |bound: usize| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        usize::try_from(state % bound as u64).expect("below the bound")
    };
    for case in 0..400 {
        // A first column merged at random, the second holding the row's number.
        let mut body = String::from("<w:tbl>");
        let mut merging = false;
        for number in 1..=2 + draw(5) {
            let merge = match draw(3) {
                0 if case % 2 == 1 => r#"<w:vMerge w:val="restart"/>"#,
                1 if merging => "<w:vMerge/>",
                _ => "",
            };
            merging = !merge.is_empty();
            body.push_str(&format!(
                "<w:tr><w:tc><w:tcPr>{merge}</w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>{number}</w:t></w:r></w:p></w:tc></w:tr>"
            ));
        }
        body.push_str("</w:tbl><w:p/>");
        let mut document = open(&body);
        let mut batches = Vec::new();
        for _ in 0..3 {
            let count = rows(&document);
            let edits: Vec<Edit> = (0..1 + draw(6))
                .map(|_| {
                    let address = parse(&format!("t1.r{}", 1 + draw(count)));
                    match draw(3) {
                        0 => Edit::delete_block(address),
                        1 => Edit::insert_row(address, Position::Before),
                        _ => Edit::insert_row(address, Position::After),
                    }
                })
                .collect();
            let base = document.revision();
            let applied = document
                .apply(base, &edits)
                .map_err(|error| error.to_string());
            batches.push((edits, applied));
        }
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(
            outline(&reopened),
            outline(&document),
            "{body}\n{batches:?}"
        );
        assert_eq!(grid(&reopened), grid(&document), "{body}\n{batches:?}");
    }
}

/// A refused batch takes its rows out and puts its deleted rows back, merges included,
/// and leaves the document as it was.
#[test]
fn a_refused_batch_leaves_the_rows_as_they_were() {
    for body in [None, Some(merged_body())] {
        let bytes = match &body {
            None => fixture::word_like(),
            Some(body) => fixture::with_body(body, Some(""), "styles.xml"),
        };
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let (text, cells) = (outline(&document), grid(&document));
        let base = document.revision();
        let error = document
            .apply(
                base,
                &[
                    Edit::insert_row(parse("t1.r1"), Position::After),
                    Edit::delete_block(parse("t1.r2")),
                    Edit::insert_row(parse("t1.r2"), Position::Before),
                    Edit::delete_block(parse("t1.r3")),
                    Edit::replace_text(parse("p1"), "nowhere", "anything"),
                ],
            )
            .expect_err("refused");
        assert_eq!(document.revision(), base);
        assert!(!document.is_edited(), "{error}");
        assert_eq!(outline(&document), text);
        assert_eq!(grid(&document), cells);
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }
}

/// The main part is measured as rows come and go: a new row counts against the part
/// limit, and a deleted one, or a refused batch, gives its bytes back.
#[test]
fn rows_are_held_to_the_documents_limits() {
    let original = fixture::word_like();
    let size = main(&original).len() as u64;
    let limits = Limits::default().with_max_part_bytes(size + 300);
    let mut document = Document::open_with_limits(original.as_slice(), &limits).expect("opens");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("fits");
    let error = document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect_err("too large");
    assert_eq!(error.code(), "unusable_part");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("t1.r2")),
                Edit::insert_row(parse("t1.r1"), Position::After),
                Edit::insert_row(parse("t1.r1"), Position::After),
            ],
        )
        .expect_err("too large");
    document.delete_block(&parse("t1.r2")).expect("deletes");
    document.delete_block(&parse("t1.r2")).expect("deletes");
    document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("fits once a row is gone");
}

/// Edits reach a new row's cells, and a later revision copies or deletes it as any row.
#[test]
fn edits_reach_new_rows() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let row = document
        .insert_row(&parse("t1.r3"), Position::After)
        .expect("inserts");
    document
        .set_paragraph_style(&row, ParagraphStyle::Quote)
        .expect("styles the new row");
    document
        .insert_row(&row, Position::Before)
        .expect("copies the new row");
    document
        .delete_block(&parse("t1.r3"))
        .expect("deletes an original row between new ones");
    let saved = document.save().expect("saves");
    let styles = |docx: &[u8]| main(docx).matches("<w:pStyle").count();
    // Two cells styled, and their copies.
    assert_eq!(styles(&saved), styles(&original) + 4);
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
    assert_eq!(grid(&reopened), grid(&document));

    // A batch that renumbers rows finds a paragraph of a row an earlier call inserted.
    let quotes = |docx: &[u8]| main(docx).matches(r#"<w:pStyle w:val="Quote"/>"#).count();
    let before = quotes(&document.save().expect("saves"));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("t1.r2")),
                Edit::set_paragraph_style(parse("t1.r3.c2.p1"), ParagraphStyle::Title),
            ],
        )
        .expect("applies");
    assert_eq!(quotes(&document.save().expect("saves")), before - 1);
}

/// A table inserted from Markdown takes rows and gives them up like a table the document
/// had.
#[cfg(feature = "markdown")]
#[test]
fn rows_of_an_inserted_table_are_inserted_and_deleted() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    document
        .insert_markdown(
            &parse("p1"),
            Position::After,
            "| A | B |\n|---|---|\n| 1 | 2 |\n| 3 | 4 |",
        )
        .expect("inserts");
    document
        .insert_row(&parse("t1.r2"), Position::After)
        .expect("copies an inserted row");
    document
        .insert_row(&parse("t1.r3"), Position::After)
        .expect("copies a new row");
    document.delete_block(&parse("t1.r2")).expect("deletes");
    let texts: Vec<Option<String>> = (1..=5)
        .map(|row| document.block_text(&parse(&format!("t1.r{row}"))))
        .collect();
    assert_eq!(
        texts,
        [
            Some("A\nB".to_owned()),
            Some("\n".to_owned()),
            Some("\n".to_owned()),
            Some("3\n4".to_owned()),
            None,
        ]
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
    assert_eq!(grid(&reopened), grid(&document));

    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_row(parse("t1.r1"), Position::After),
                Edit::delete_block(parse("t1.r4")),
                Edit::insert_row(parse("t1.r3"), Position::Before),
            ],
        )
        .expect("applies");
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// A fill reaches the cells of a row an earlier edit inserted, and a batch's fills name rows
/// of its base revision, whatever rows the batch inserted before them; a row deleted after
/// a fill takes the fill with it, and a refused batch undoes both.
#[test]
fn fills_reach_new_rows_and_the_rows_of_the_base_revision() {
    let mut document = open(concat!(
        "<w:tbl>",
        "<w:tr><w:tc><w:p><w:r><w:t>Name</w:t></w:r></w:p></w:tc><w:tc><w:p/></w:tc></w:tr>",
        "<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>",
        "<w:tr><w:tc><w:p/></w:tc><w:tc><w:p/></w:tc></w:tr>",
        "</w:tbl><w:p/>"
    ));
    let row = document
        .insert_row(&parse("t1.r1"), Position::After)
        .expect("inserts");
    document
        .fill_text(&parse("t1.r2.c1"), "new")
        .expect("fills a cell of the new row");
    document
        .apply(
            document.revision(),
            &[Edit::fill_text(parse("t1.r2.c2"), "too")],
        )
        .expect("fills another in a batch");
    assert_eq!(document.block_text(&row).as_deref(), Some("new\ntoo"));

    // The third and fourth rows are the rows the document had second and third.
    let rows = |document: &Document| -> Vec<Option<String>> {
        (1..=5)
            .map(|row| document.block_text(&parse(&format!("t1.r{row}"))))
            .collect()
    };
    let before = rows(&document);
    let base = document.revision();
    let refused = document.apply(
        base,
        &[
            Edit::fill_text(parse("t1.r3.c2"), "x"),
            Edit::insert_row(parse("t1.r3"), Position::Before),
            Edit::fill_text(parse("t1.r1.c1"), "y"),
        ],
    );
    assert!(refused.is_err(), "the first cell is not empty");
    assert_eq!(document.revision(), base);
    assert_eq!(rows(&document), before);
    document
        .apply(
            base,
            &[
                Edit::insert_row(parse("t1.r3"), Position::Before),
                Edit::fill_text(parse("t1.r3.c1"), "kept"),
                Edit::fill_text(parse("t1.r4.c2"), "gone"),
                Edit::delete_block(parse("t1.r4")),
            ],
        )
        .expect("applies");
    let expected = ["Name\n", "new\ntoo", "\n", "kept\n"];
    let expected: Vec<_> = (expected.iter().map(|text| Some(text.to_string())))
        .chain([None])
        .collect();
    assert_eq!(rows(&document), expected);
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
    assert_eq!(grid(&reopened), grid(&document));
}

/// A row deleted in a batch takes the drawing ids of the pictures the batch put in it, so
/// that a later picture takes the id a reading of the document gives, as it does when the
/// edits are applied one at a time.
#[test]
fn a_deleted_row_frees_the_drawing_ids_of_its_new_pictures() {
    let bytes = pictures::docx(
        concat!(
            "<w:tbl>",
            "<w:tr><w:tc><w:p><w:r><w:t>A</w:t></w:r></w:p></w:tc></w:tr>",
            "<w:tr><w:tc><w:p><w:r><w:t>B</w:t></w:r></w:p></w:tc></w:tr>",
            "</w:tbl><w:p><w:r><w:t>After</w:t></w:r></w:p>"
        ),
        "",
        &[],
    );
    let picture = Picture::new(pictures::png(1, 1, None));
    let edits = [
        Edit::insert_picture(parse("t1.r2.c1.p1"), "B", picture.clone()),
        Edit::delete_block(parse("t1.r2")),
        Edit::insert_picture(parse("p1"), "After", picture),
    ];
    let mut batch = Document::open(bytes.as_slice()).expect("opens");
    batch.apply(batch.revision(), &edits).expect("applies");
    let mut alone = Document::open(bytes.as_slice()).expect("opens");
    for edit in &edits {
        alone
            .apply(alone.revision(), std::slice::from_ref(edit))
            .expect("applies");
    }
    let (batch, alone) = (batch.save().expect("saves"), alone.save().expect("saves"));
    assert!(
        batch == alone,
        "the batch saves what its edits save one at a time"
    );
    assert!(main(&batch).contains(r#"<wp:docPr id="1" name="Picture 1"/>"#));
}

/// Four rows: the first cell of the first starts a merge the next two continue; the
/// fourth row is plain.
fn merged_rows() -> Vec<String> {
    [
        r#"<w:vMerge w:val="restart"/>"#,
        "<w:vMerge/>",
        "<w:vMerge/>",
        "",
    ]
    .map(|merge| {
        format!(
            "<w:tr><w:tc><w:tcPr>{merge}</w:tcPr><w:p/></w:tc><w:tc><w:tcPr/><w:p/></w:tc></w:tr>"
        )
    })
    .to_vec()
}

fn merged_body() -> String {
    format!("<w:tbl>{}</w:tbl><w:p/>", merged_rows().concat())
}

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}

/// Address and text of every block.
fn outline(document: &Document) -> Vec<(String, String)> {
    document
        .blocks()
        .map(|block| (block.address().to_string(), block.text().into()))
        .collect()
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

fn main(docx: &[u8]) -> String {
    String::from_utf8(compare::parts(docx)["word/document.xml"].clone()).expect("UTF-8")
}

/// Every entry but the main part's, as the archive holds it.
fn others(entries: Vec<compare::RawEntry>) -> Vec<compare::RawEntry> {
    entries
        .into_iter()
        .filter(|entry| entry.name != "word/document.xml")
        .collect()
}

/// Where in `after` lies what it has that `before` lacks, if that is one run of bytes put
/// in where nothing else changes. Of the places the common prefix and suffix allow, the
/// first that starts an element is taken.
fn added(before: &str, after: &str) -> Option<std::ops::Range<usize>> {
    let length = after.len().checked_sub(before.len())?;
    let prefix = before
        .bytes()
        .zip(after.bytes())
        .take_while(|(old, new)| old == new)
        .count();
    let suffix = before
        .bytes()
        .rev()
        .zip(after.bytes().rev())
        .take_while(|(old, new)| old == new)
        .count();
    if prefix + suffix < before.len() {
        return None;
    }
    (before.len().saturating_sub(suffix)..=prefix.min(before.len()))
        .map(|start| start..start + length)
        .find(|run| {
            after
                .get(run.clone())
                .is_some_and(|run| run.starts_with("<w:"))
        })
}
