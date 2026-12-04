//! Blocks written from Markdown and inserted into an opened document: where they go, what
//! the saved package keeps of the original, the styles and relationships they add, the
//! edits that reach them, batches, and what keeps an insertion from happening.

use docxee::{Address, BatchError, Document, Edit, Format, Limits, ParagraphStyle, Position};

use crate::compare;
use crate::fixture;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const HEADING: &str = "## Delivery\n\nGoods are delivered **within 30 days**.";

/// The saved main part is the original with the new blocks written at one place, byte for
/// byte; the parts the blocks do not need are copied, and the document reopens as the
/// edited one reads.
#[test]
fn inserted_blocks_are_written_between_original_bytes() {
    let original = fixture::word_like();
    for (address, position, expected) in [
        ("p1", Position::Before, &["p1", "p2"][..]),
        ("p2", Position::After, &["p3", "p4"]),
        ("p12", Position::After, &["p13", "p14"]),
        ("t1", Position::Before, &["p10", "p11"]),
        (
            "t1.r2.c1.p1",
            Position::After,
            &["t1.r2.c1.p2", "t1.r2.c1.p3"],
        ),
        (
            "t1.r4.c1.t1",
            Position::After,
            &["t1.r4.c1.p2", "t1.r4.c1.p3"],
        ),
        ("sdt1.p1", Position::Before, &["sdt1.p1", "sdt1.p2"]),
    ] {
        let label = format!("{position:?} {address}");
        let mut document = Document::open(original.as_slice()).expect("opens");
        let inserted = document
            .insert_markdown(&parse(address), position, HEADING)
            .expect(&label);
        assert_eq!(strings(&inserted), expected, "{label}");
        let texts: Vec<String> = inserted
            .iter()
            .map(|address| document.block_text(address).expect("an inserted block"))
            .collect();
        assert_eq!(
            texts,
            ["Delivery", "Goods are delivered within 30 days."],
            "{label}"
        );
        assert!(document.is_edited());

        let saved = document.save().expect("saves");
        let written = main(&saved);
        let added = added(&main(&original), &written).expect(&label);
        assert!(added.starts_with("<w:p>"), "{label}: {added}");
        assert!(added.ends_with("</w:p>"), "{label}: {added}");
        let others = |docx: &[u8]| {
            compare::raw_entries(docx)
                .into_iter()
                .filter(|entry| !["word/document.xml", "word/styles.xml"].contains(&&*entry.name))
                .collect::<Vec<_>>()
        };
        assert_eq!(others(&saved), others(&original), "{label}");

        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document), "{label}");
    }
}

/// A heading takes the document's own style of its level, whatever the style's id; a level
/// the styles part lacks gets Word's definition once, which a later insertion finds. A
/// paragraph takes the default style and names none.
#[test]
fn a_heading_takes_the_documents_style_of_its_level() {
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Kop2"><w:name w:val="heading 2"/></w:style>"#,
    );
    let bytes = fixture::with_body(&paragraph("One"), Some(styles), "styles.xml");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .insert_markdown(
            &parse("p1"),
            Position::After,
            "## Two\n\n# Three\n\nFour\n\n# Five",
        )
        .expect("inserts");
    let saved = document.save().expect("saves");
    let written = main(&saved);
    assert_eq!(
        written.matches(r#"<w:pStyle w:val="Kop2"/>"#).count(),
        1,
        "{written}"
    );
    assert_eq!(
        written.matches(r#"<w:pStyle w:val="Heading1"/>"#).count(),
        2,
        "{written}"
    );
    assert_eq!(written.matches("<w:pStyle ").count(), 3, "{written}");
    let styles = part(&saved, "word/styles.xml");
    assert_eq!(
        styles.matches(r#"w:val="heading 1""#).count(),
        1,
        "{styles}"
    );
    assert_eq!(
        styles.matches(r#"w:val="heading 2""#).count(),
        1,
        "{styles}"
    );

    let mut reopened = Document::open(saved.as_slice()).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
    reopened
        .insert_markdown(&parse("p5"), Position::After, "# Six")
        .expect("inserts");
    assert_eq!(
        part(&reopened.save().expect("saves"), "word/styles.xml"),
        styles
    );
}

/// Without a styles part a heading has no style to take and is refused; a paragraph needs
/// none.
#[test]
fn a_heading_needs_a_styles_part() {
    let bytes = bare(&paragraph("One"));
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let error = document
        .insert_markdown(&parse("p1"), Position::After, "Two\n\n# Three")
        .expect_err("refused");
    assert_eq!(error.code(), "no_styles_part");
    assert!(!document.is_edited());
    document
        .insert_markdown(&parse("p1"), Position::After, "Two")
        .expect("inserts");
    assert_eq!(document.text(), "One\nTwo");
}

/// A link to the web or to mail becomes a hyperlink whose relationship takes an id past
/// every id the relationships part and the main part use, with its target escaped; any
/// other link is its text.
#[test]
fn links_get_relationships_of_their_own() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let inserted = document
        .insert_markdown(
            &parse("p2"),
            Position::After,
            "See [terms](<https://example.com/a b?c=1&d=2>) or [write](mailto:law@example.com).\n\n[Notes](notes.md) stay text.",
        )
        .expect("inserts");
    let texts: Vec<String> = inserted
        .iter()
        .map(|address| document.block_text(address).expect("a block"))
        .collect();
    assert_eq!(texts, ["See terms or write.", "Notes stay text."]);
    let saved = document.save().expect("saves");
    let written = main(&saved);
    for id in ["rId5", "rId6"] {
        assert!(
            written.contains(&format!(r#"<w:hyperlink r:id="{id}""#)),
            "{id}"
        );
    }
    let relationships = "word/_rels/document.xml.rels";
    assert_eq!(
        part(&saved, relationships),
        part(&original, relationships).replace(
            "</Relationships>",
            concat!(
                r#"<Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/a%20b?c=1&amp;d=2" TargetMode="External"/>"#,
                r#"<Relationship Id="rId6" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="mailto:law@example.com" TargetMode="External"/>"#,
                "</Relationships>"
            )
        )
    );
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    // The main part refers to rId7, which no relationship has: a new one never takes it.
    let body = format!(
        r#"<w:p><w:hyperlink xmlns:r="{R}" r:id="rId7"><w:r><w:t>Old</w:t></w:r></w:hyperlink></w:p>"#
    );
    let bytes = bare(&body);
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .insert_markdown(&parse("p1"), Position::After, "[New](https://example.com)")
        .expect("inserts");
    let saved = document.save().expect("saves");
    assert!(main(&saved).contains(r#"r:id="rId8""#));
    assert!(part(&saved, relationships).contains(r#"Id="rId8""#));
}

/// Word joins tables that touch and keeps a paragraph after a table that ends the body or
/// a cell: an empty paragraph goes between a new table and a table next to it, and after
/// a new table that would end such a container. It is one of the blocks returned.
#[test]
fn a_new_table_never_touches_a_table_or_ends_the_body_or_a_cell() {
    let original = fixture::word_like();
    let table = "| A | B |\n|---|---|\n| 1 | 2 |";
    for (address, position, markdown, expected) in [
        ("t1", Position::After, table, &["p10", "t2"][..]),
        ("t1", Position::Before, table, &["t1", "p10"]),
        ("p14", Position::After, table, &["t2", "p15"]),
        (
            "t1.r4.c1.p2",
            Position::After,
            table,
            &["t1.r4.c1.t2", "t1.r4.c1.p3"],
        ),
        (
            "t1.r4.c1.t1",
            Position::Before,
            table,
            &["t1.r4.c1.t1", "t1.r4.c1.p2"],
        ),
        // A content control followed by a paragraph may end with a table.
        ("sdt1.p2", Position::After, table, &["sdt1.t1"]),
        (
            "p2",
            Position::After,
            "One\n\n| A |\n|---|\n| 1 |\n\nTwo",
            &["p3", "t1", "p4"],
        ),
    ] {
        let label = format!("{position:?} {address}");
        let mut document = Document::open(original.as_slice()).expect("opens");
        let inserted = document
            .insert_markdown(&parse(address), position, markdown)
            .expect(&label);
        assert_eq!(strings(&inserted), expected, "{label}");
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document), "{label}");
    }
}

/// Every edit reaches an inserted block as it reaches the others, and so does a later
/// insertion next to one or inside one; the saved file reopens as the edited document
/// reads.
#[test]
fn edits_reach_inserted_blocks() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_markdown(
            &parse("p2"),
            Position::After,
            "Goods are delivered within 30 days.\n\nSecond.\n\n| Item | Qty |\n|---|---|\n| Paper | 10 |\n\nThird.",
        )
        .expect("inserts");
    document
        .replace_text(&parse("p3"), "30 days", "45 days")
        .expect("replaces");
    document
        .format_text(&parse("p3"), "45 days", Format::new().bold(true))
        .expect("formats");
    document
        .set_paragraph_style(&parse("p4"), ParagraphStyle::heading(2).expect("a level"))
        .expect("styles");
    document
        .replace_text(&parse("t1.r2.c1"), "Paper", "Card")
        .expect("replaces in a new cell");
    document.delete_block(&parse("p5")).expect("deletes");
    document
        .insert_markdown(&parse("t1"), Position::Before, "Before the table.")
        .expect("inserts before an inserted table");
    document
        .insert_markdown(&parse("p3"), Position::After, "Right after.")
        .expect("inserts after an inserted paragraph");
    document
        .insert_markdown(&parse("t1.r2.c2.p1"), Position::After, "11")
        .expect("inserts into an inserted cell");
    let texts: Vec<String> = document
        .blocks()
        .take(16)
        .map(|block| block.text().into())
        .collect();
    assert_eq!(
        texts,
        [
            "Supply agreement No. 17",
            "Delivery is due within 15 days of signing.",
            "Goods are delivered within 45 days.",
            "Right after.",
            "Second.",
            "Before the table.",
            "Item\nQty\nCard\n10\n11",
            "Item\nQty",
            "Item",
            "Item",
            "Qty",
            "Qty",
            "Card\n10\n11",
            "Card",
            "Card",
            "10\n11",
        ]
    );
    let saved = document.save().expect("saves");
    let written = main(&saved);
    assert!(written.contains(r#"<w:pStyle w:val="Heading2"/>"#));
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// Blocks inserted inside a block go with it when it is deleted, and blocks inserted next
/// to it stay: the save is the one of the insertions next to it and the deletion alone.
#[test]
fn inserted_blocks_inside_a_deleted_block_go_with_it() {
    let original = fixture::word_like();
    let around = |document: &mut Document| {
        document
            .insert_markdown(&parse("t1"), Position::Before, "Before.")
            .expect("inserts before");
        document
            .insert_markdown(&parse("t1"), Position::After, "After.")
            .expect("inserts after");
    };
    let mut alone = Document::open(original.as_slice()).expect("opens");
    around(&mut alone);
    alone.delete_block(&parse("t1")).expect("deletes");

    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_markdown(&parse("t1.r2.c1.p1"), Position::After, "Inside.")
        .expect("inserts into a cell");
    document
        .insert_markdown(
            &parse("t1.r4.c1.t1.r1.c1.p1"),
            Position::Before,
            "| Deep |\n|---|\n| x |",
        )
        .expect("inserts into an inner cell");
    around(&mut document);
    document.delete_block(&parse("t1")).expect("deletes");
    assert_eq!(outline(&document), outline(&alone));
    assert_eq!(
        main(&document.save().expect("saves")),
        main(&alone.save().expect("saves"))
    );
}

/// A batch is planned on one revision: blocks it inserts do not move the blocks later
/// edits name, and blocks inserted next to one place keep the batch's order.
#[test]
fn a_batch_inserts_next_to_blocks_of_its_base_revision() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_markdown(parse("p2"), Position::After, "A\n\nB"),
                Edit::replace_text(parse("p3"), "See page", "Turn to page"),
                Edit::insert_markdown(parse("p3"), Position::Before, "C"),
                Edit::insert_markdown(parse("p2"), Position::After, "D"),
                Edit::delete_block(parse("p4")),
                Edit::insert_markdown(parse("p1"), Position::Before, "Z"),
                Edit::insert_markdown(parse("t1.r2.c1.p1"), Position::After, "E"),
                Edit::replace_text(parse("p5"), "full terms", "terms"),
            ],
        )
        .expect("applies");
    let texts: Vec<String> = document
        .blocks()
        .take(9)
        .map(|block| block.text().into())
        .collect();
    assert_eq!(
        texts,
        [
            "Z",
            "Supply agreement No. 17",
            "Delivery is due within 15 days of signing.",
            "A",
            "B",
            "C",
            "D",
            "Turn to page 4 for the schedule.",
            "Read the terms before signing.",
        ]
    );
    assert_eq!(
        document.block_text(&parse("t1.r2.c1.p2")).as_deref(),
        Some("E")
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// Between blocks of an indented main part lies whitespace, so a gap has two ends in the
/// original part; blocks inserted into it reach the saved file in the order they have,
/// whichever end they were inserted at.
#[test]
fn blocks_inserted_into_one_gap_keep_their_order_across_whitespace() {
    let body = format!(
        "\n  {}\n  {}\n  {}\n",
        paragraph("One"),
        paragraph("Two"),
        paragraph("Three")
    );
    let bytes = bare(&body);
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_markdown(parse("p2"), Position::Before, "A"),
                Edit::insert_markdown(parse("p1"), Position::After, "B"),
                Edit::insert_markdown(parse("p3"), Position::Before, "C"),
            ],
        )
        .expect("applies");
    document
        .insert_markdown(&parse("p2"), Position::After, "D")
        .expect("inserts after an inserted block");
    document
        .insert_markdown(&parse("p6"), Position::Before, "E")
        .expect("inserts before an inserted block");
    assert_eq!(document.text(), "One\nA\nD\nB\nTwo\nE\nC\nThree");
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// Blocks inserted at one place share its offset in the original part; a later batch tells
/// them apart, and from the original block there, by what they are, down to the blocks of
/// an inserted table's cells.
#[test]
fn a_batch_finds_blocks_an_earlier_revision_inserted() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_markdown(
            &parse("p3"),
            Position::Before,
            "X\n\n| T |\n|---|\n| 1 |\n\nMiddle\n\n| U |\n|---|\n| 1 |\n\nY",
        )
        .expect("inserts");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p3")),
                Edit::replace_text(parse("t1.r2.c1.p1"), "1", "2"),
                Edit::delete_block(parse("t2")),
                Edit::replace_text(parse("p5"), "Y", "Y2"),
                Edit::insert_markdown(parse("p5"), Position::After, "W"),
                Edit::replace_text(parse("p6"), "See page", "Turn to page"),
                Edit::delete_block(parse("p2")),
            ],
        )
        .expect("applies");
    let texts: Vec<String> = document
        .blocks()
        .filter(|block| !block.address().to_string().contains('.'))
        .take(6)
        .map(|block| block.text().into())
        .collect();
    assert_eq!(
        texts,
        [
            "Supply agreement No. 17",
            "T\n2",
            "Middle",
            "Y2",
            "W",
            "Turn to page 4 for the schedule."
        ]
    );
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    // A table an earlier revision inserted after a block is not the batch's own: a block
    // the batch inserts after that block goes before it.
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_markdown(&parse("p2"), Position::After, "| T |\n|---|\n| 1 |")
        .expect("inserts");
    let base = document.revision();
    document
        .apply(
            base,
            &[Edit::insert_markdown(parse("p2"), Position::After, "X")],
        )
        .expect("applies");
    assert_eq!(document.block_text(&parse("p3")).as_deref(), Some("X"));
    assert_eq!(document.block_text(&parse("t1")).as_deref(), Some("T\n1"));
}

/// Undoing a refused batch takes out every block it inserted, with the styles and
/// relationships they added; the save is the original package again, and the same
/// insertion afterwards takes the same ids.
#[test]
fn a_refused_batch_takes_inserted_blocks_out() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let before = outline(&document);
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::insert_markdown(
                    parse("p2"),
                    Position::After,
                    "# Terms\n\nSee [terms](https://example.com).",
                ),
                Edit::insert_markdown(parse("t1.r4.c1.p2"), Position::After, "| A |\n|---|\n| 1 |"),
                Edit::delete_block(parse("p3")),
                Edit::replace_text(parse("p5"), "no such text", "text"),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(error, BatchError::Refused { index: 3, .. }),
        "{error:?}"
    );
    assert_eq!(document.revision(), base);
    assert!(!document.is_edited());
    assert_eq!(outline(&document), before);
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&original)
    );
    document
        .insert_markdown(
            &parse("p2"),
            Position::After,
            "See [terms](https://example.com).",
        )
        .expect("inserts");
    assert!(main(&document.save().expect("saves")).contains(r#"r:id="rId5""#));
}

/// A batch writes the relationships part whole when it first adds links to it and splices
/// later links in. Undoing a refused batch restores the part as the batch found it, though
/// an earlier edit had already written it, and a batch that applies gives each link the
/// next id, in its order.
#[test]
fn a_batch_adds_each_link_once_and_a_refused_one_takes_them_out() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .insert_markdown(&parse("p2"), Position::After, "[a](https://example.com/a)")
        .expect("inserts");
    let before = document.save().expect("saves");
    let base = document.revision();
    let mut edits: Vec<Edit> = ["b", "c", "d"]
        .iter()
        .map(|name| {
            let link = format!("[{name}](https://example.com/{name})");
            Edit::insert_markdown(parse("p1"), Position::After, link)
        })
        .collect();
    edits.push(Edit::replace_text(parse("p5"), "no such text", "text"));
    let error = document.apply(base, &edits).expect_err("refused");
    assert!(
        matches!(error, BatchError::Refused { index: 3, .. }),
        "{error:?}"
    );
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&before)
    );

    edits.pop();
    document.apply(base, &edits).expect("applies");
    let relationship = |id: &str, name: &str| {
        format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.com/{name}" TargetMode="External"/>"#
        )
    };
    let added = [("rId6", "b"), ("rId7", "c"), ("rId8", "d")]
        .map(|(id, name)| relationship(id, name))
        .concat();
    let relationships = "word/_rels/document.xml.rels";
    assert_eq!(
        part(&document.save().expect("saves"), relationships),
        part(&before, relationships)
            .replace("</Relationships>", &format!("{added}</Relationships>"))
    );
}

/// An insertion reads the relationships part as the batch left it, under the limits the
/// document was opened with: once a link gives the part an element with more attributes
/// than they allow, the next insertion is refused, in the same batch as in a later call,
/// and the refused batch takes the first link out.
#[test]
fn a_batch_reads_the_relationships_it_added_under_the_limits() {
    let document = format!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{}</w:body></w:document>"#,
        paragraph("One")
    );
    let original = fixture::with_part(&bare(""), "word/document.xml", document.as_bytes());
    // A link's relationship has four: `Id`, `Type`, `Target` and `TargetMode`.
    let limits = Limits::default().with_max_attributes(3);
    let link = |name: &str| {
        let link = format!("[{name}](https://example.com/{name})");
        Edit::insert_markdown(parse("p1"), Position::After, link)
    };
    let refused = |error: &BatchError, at: usize| {
        matches!(error, BatchError::Refused { index, error, .. } if *index == at
            && error.to_string() == "part word/_rels/document.xml.rels cannot be used by the edit: an XML element has more attributes than the limit of 3")
    };
    let mut document = Document::open_with_limits(original.as_slice(), &limits).expect("opens");
    let base = document.revision();
    let error = document
        .apply(base, &[link("a"), link("b")])
        .expect_err("refused");
    assert!(refused(&error, 1), "{error:?}");
    assert!(!document.is_edited());

    document.apply(base, &[link("a")]).expect("applies");
    let error = document
        .apply(document.revision(), &[link("b")])
        .expect_err("refused");
    assert!(refused(&error, 0), "{error:?}");
}

/// A refused insertion leaves the document as it was: a row, a cell or a missing block, a
/// text that writes no block.
#[test]
fn refused_insertions_leave_the_document_unchanged() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    for (address, markdown, code) in [
        ("t1.r1", "Text", "row_block"),
        ("t1.r1.c1", "Text", "cell_block"),
        ("t1.r9", "Text", "no_such_block"),
        ("t1", "", "empty_markdown"),
        ("p2", " \n\n\t\n", "empty_markdown"),
        ("p99", "Text", "no_such_block"),
        ("t1.r9.c1.p1", "Text", "no_such_block"),
    ] {
        let label = format!("{address} {markdown:?}");
        let error = document
            .insert_markdown(&parse(address), Position::After, markdown)
            .expect_err(&label);
        assert_eq!(error.code(), code, "{label}");
        assert!(!document.is_edited(), "{label}");
    }
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&original)
    );
}

/// A place inside a complex field is refused: the blocks would join its code or its
/// result. Places before it begins and after it ends are not.
#[test]
fn a_place_inside_a_complex_field_is_refused() {
    let body = concat!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>TOC</w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>One</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Two</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Three</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r></w:p>"#,
    );
    let bytes = bare(body);
    for (address, position) in [
        ("p1", Position::After),
        ("p2", Position::Before),
        ("p3", Position::After),
    ] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .insert_markdown(&parse(address), position, "Text")
            .expect_err(address);
        assert_eq!(error.code(), "inside_boundary", "{position:?} {address}");
        assert!(!document.is_edited());
    }
    for (address, position) in [
        ("p1", Position::Before),
        ("p2", Position::After),
        ("p3", Position::Before),
    ] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        document
            .insert_markdown(&parse(address), position, "Text")
            .unwrap_or_else(|error| panic!("{position:?} {address}: {error}"));
    }
}

/// Accepting the deletion of a paragraph's mark, or the move the mark is the source of,
/// joins the paragraph to the block after it: no block goes right after such a paragraph.
/// The paragraph before a place is found in reading order, in and out of content
/// controls, but not past a table or out of a cell. A mark inserted or moved here joins
/// nothing once accepted.
#[test]
fn no_block_goes_right_after_a_mark_deleted_or_moved_away() {
    use Position::{After, Before};
    let mark = |change: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="1" w:author="A"/></w:rPr></w:pPr><w:r><w:t>joined</w:t></w:r></w:p>"#
        )
    };
    let deleted = mark("del");
    let control = |blocks: &str| format!("<w:sdt><w:sdtContent>{blocks}</w:sdtContent></w:sdt>");
    let table = |blocks: &str| format!("<w:tbl><w:tr><w:tc>{blocks}</w:tc></w:tr></w:tbl>");
    let (next, last) = (paragraph("next"), paragraph("last"));
    for (body, refused, inserted) in [
        (
            format!("{deleted}{next}{last}"),
            &[("p1", After), ("p2", Before)][..],
            &[("p1", Before), ("p2", After)][..],
        ),
        (
            format!("{}{next}{last}", mark("moveFrom")),
            &[("p1", After), ("p2", Before)],
            &[("p1", Before)],
        ),
        (
            format!("{}{next}{last}", mark("ins")),
            &[],
            &[("p1", After)],
        ),
        (
            format!("{}{next}{last}", mark("moveTo")),
            &[],
            &[("p1", After)],
        ),
        // Out of a content control, and into one.
        (
            format!("{}{next}{last}", control(&deleted)),
            &[("sdt1.p1", After), ("sdt1", After), ("p1", Before)],
            &[("sdt1.p1", Before), ("p1", After)],
        ),
        (
            format!("{deleted}{}{last}", control(&next)),
            &[("sdt1", Before), ("sdt1.p1", Before)],
            &[("sdt1.p1", After)],
        ),
        // A table comes in between, and a cell starts anew.
        (
            format!("{deleted}{}{last}", table(&next)),
            &[("p1", After), ("t1", Before)],
            &[("t1.r1.c1.p1", Before), ("t1", After)],
        ),
        (
            format!("{}{last}", table(&format!("{deleted}{next}"))),
            &[("t1.r1.c1.p1", After), ("t1.r1.c1.p2", Before)],
            &[("t1.r1.c1.p1", Before), ("t1", After)],
        ),
    ] {
        let bytes = bare(&body);
        for &(address, position) in refused {
            let mut document = Document::open(bytes.as_slice()).expect("opens");
            let error = document
                .insert_markdown(&parse(address), position, "Text")
                .expect_err(address);
            assert_eq!(
                error.code(),
                "cuts_tracked_change",
                "{position:?} {address} of {body}"
            );
            assert_eq!(error.address(), Some(&parse(address)));
            assert!(!document.is_edited());
        }
        for &(address, position) in inserted {
            let mut document = Document::open(bytes.as_slice()).expect("opens");
            document
                .insert_markdown(&parse(address), position, "Text")
                .unwrap_or_else(|error| panic!("{position:?} {address} of {body}: {error}"));
        }
    }

    // A batch is refused whole.
    let mut document = Document::open(bare(&format!("{deleted}{next}{last}"))).expect("opens");
    let error = document
        .apply(
            document.revision(),
            &[
                Edit::insert_markdown(parse("p2"), After, "Text"),
                Edit::insert_markdown(parse("p1"), After, "Text"),
            ],
        )
        .expect_err("refused");
    assert_eq!(error.code(), "cuts_tracked_change");
    assert!(!document.is_edited());
}

/// Text that the document's styles would hide is refused, as an edit that hides text is:
/// a paragraph in a cell of a table whose style hides text, or the cells of a new table
/// when the default table style hides them.
#[test]
fn blocks_whose_text_the_styles_would_hide_are_refused() {
    let table = r#"<w:tbl><w:tblPr><w:tblStyle w:val="Secret"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#;
    for (default, address, markdown) in [
        ("", "t1.r1.c1.p1", "Text"),
        (r#" w:default="1""#, "p1", "| A |\n|---|\n| 1 |"),
    ] {
        let styles = format!(
            r#"{NORMAL}<w:style w:type="table"{default} w:styleId="Secret"><w:name w:val="Secret"/><w:rPr><w:vanish/></w:rPr></w:style>"#
        );
        let body = format!("{}{table}", paragraph("One"));
        let bytes = fixture::with_body(&body, Some(&styles), "styles.xml");
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .insert_markdown(&parse(address), Position::After, markdown)
            .expect_err(address);
        assert_eq!(error.code(), "changes_hidden_text", "{address}");
        assert!(!document.is_edited());
        document
            .insert_markdown(&parse("p1"), Position::After, "Text")
            .expect("a paragraph of the body shows");
    }
}

/// A paragraph inserted into a cell reads as the cell's own paragraphs read, and takes edits
/// as they do: here the table's style shows text that the document's defaults hide.
#[test]
fn a_paragraph_inserted_into_a_cell_takes_what_its_table_sets() {
    let styles = format!(
        concat!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#,
            "{normal}",
            r#"<w:style w:type="table" w:styleId="Shown"><w:name w:val="Shown"/><w:rPr><w:vanish w:val="0"/></w:rPr></w:style>"#
        ),
        normal = NORMAL
    );
    let body = concat!(
        r#"<w:p/><w:tbl><w:tblPr><w:tblStyle w:val="Shown"/></w:tblPr>"#,
        r#"<w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#
    );
    let bytes = fixture::with_body(body, Some(&styles), "styles.xml");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    assert_eq!(document.block_text(&parse("t1")).as_deref(), Some("Cell"));
    document
        .insert_markdown(&parse("t1.r1.c1.p1"), Position::After, "Text")
        .expect("inserts");
    assert_eq!(
        document.block_text(&parse("t1.r1.c1.p2")).as_deref(),
        Some("Text")
    );
    document
        .replace_text(&parse("t1.r1.c1.p2"), "Text", "Words")
        .expect("replaces");
    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
    let error = document
        .insert_markdown(&parse("p1"), Position::After, "Text")
        .expect_err("hidden in the body");
    assert_eq!(error.code(), "changes_hidden_text");
}

/// The text and the blocks are held to the document's limits: a text too long or whose
/// tables are too sparse is refused before it is parsed, and blocks that would make the
/// main part too large while they are written.
#[test]
fn an_insertion_is_held_to_the_documents_limits() {
    let original = fixture::word_like();
    let open =
        |limits: &Limits| Document::open_with_limits(original.as_slice(), limits).expect("opens");
    let mut document = open(&Limits::default().with_max_markdown_bytes(16));
    let error = document
        .insert_markdown(&parse("p2"), Position::After, "seventeen bytes!!")
        .expect_err("too long");
    assert_eq!(error.code(), "markdown_insert_too_large");

    let mut sparse = format!("|{}\n|{}\n", "a|".repeat(300), "-|".repeat(300));
    sparse.push_str(&"|x|\n".repeat(300));
    let mut document = open(&Limits::default());
    let error = document
        .insert_markdown(&parse("p2"), Position::After, &sparse)
        .expect_err("too sparse");
    assert_eq!(error.code(), "markdown_insert_tables_too_sparse");

    let size = main(&original).len() as u64;
    let mut document = open(&Limits::default().with_max_part_bytes(size + 200));
    document
        .insert_markdown(&parse("p2"), Position::After, "Short.")
        .expect("fits");
    for markdown in ["word ".repeat(40), "word ".repeat(50_000)] {
        let error = document
            .insert_markdown(&parse("p2"), Position::After, &markdown)
            .expect_err("too large");
        assert_eq!(error.code(), "unusable_part");
    }
    assert_eq!(document.text().matches("Short.").count(), 1);

    // The main part is measured as blocks come and go: undoing a refused batch takes the
    // bytes of its blocks out, and deleting a table takes those inserted in its cells.
    let bytes = bare(r#"<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl><w:p/>"#);
    let size = main(&bytes).len() as u64;
    let limits = Limits::default().with_max_part_bytes(size + 2_000);
    let mut document = Document::open_with_limits(bytes.as_slice(), &limits).expect("opens");
    let (some, most) = ("word ".repeat(250), "word ".repeat(360));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::insert_markdown(parse("p1"), Position::After, &*some),
                Edit::delete_block(parse("p9")),
            ],
        )
        .expect_err("refused");
    document
        .insert_markdown(&parse("t1.r1.c1.p1"), Position::After, &some)
        .expect("fits once the batch is undone");
    document.delete_block(&parse("t1")).expect("deletes");
    document
        .insert_markdown(&parse("p1"), Position::Before, &most)
        .expect("fits once the table is gone");
}

/// A strict document gets its blocks in the strict vocabulary: sides named start and end,
/// a table's width in percent, and links whose relationship type and namespace are strict.
#[test]
fn a_strict_document_gets_strict_blocks() {
    let bytes = bare(&paragraph("One"));
    let strict = part(&bytes, "word/document.xml").replace(W, W_STRICT);
    let bytes = fixture::with_part(&bytes, "word/document.xml", strict.as_bytes());
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .insert_markdown(
            &parse("p1"),
            Position::After,
            "> [Quoted](https://example.com)\n\n| A | B |\n|:-|-:|\n| 1 | 2 |",
        )
        .expect("inserts");
    let saved = document.save().expect("saves");
    let written = main(&saved);
    for expected in [
        format!(r#"<w:p xmlns:r="{R_STRICT}">"#),
        r#"<w:ind w:start="360"/>"#.to_owned(),
        r#"<w:tblW w:w="100%" w:type="pct"/>"#.to_owned(),
        r#"<w:start w:val="single""#.to_owned(),
        r#"<w:end w:val="single""#.to_owned(),
        r#"<w:jc w:val="start"/>"#.to_owned(),
        r#"<w:jc w:val="end"/>"#.to_owned(),
    ] {
        assert!(written.contains(&expected), "{expected} in {written}");
    }
    assert!(
        part(&saved, "word/_rels/document.xml.rels").contains(
            r#"Type="http://purl.oclc.org/ooxml/officeDocument/relationships/hyperlink""#
        )
    );
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));
}

/// Where the place's scope does not bind `w`, or `r` for a link, to its namespace, the
/// blocks declare it themselves; the saved file reopens, and the blocks take edits.
#[test]
fn inserted_blocks_declare_the_prefixes_their_place_lacks() {
    let main_part = format!(
        concat!(
            r#"<x:document xmlns:x="{w}" xmlns:w="urn:not-word"><x:body>"#,
            r#"<x:p><x:r><x:t>One</x:t></x:r></x:p>"#,
            r#"<x:tbl><x:tr><x:tc><x:p><x:r><x:t>Cell</x:t></x:r></x:p></x:tc></x:tr></x:tbl>"#,
            r#"<x:p/></x:body></x:document>"#
        ),
        w = W
    );
    let bytes = fixture::with_part(&bare(""), "word/document.xml", main_part.as_bytes());
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let inserted = document
        .insert_markdown(
            &parse("p1"),
            Position::After,
            "Two [link](https://example.com)\n\n| A |\n|---|\n| 1 |",
        )
        .expect("inserts");
    assert_eq!(strings(&inserted), ["p2", "t1", "p3"]);
    document
        .insert_markdown(&parse("t2.r1.c1.p1"), Position::After, "Three")
        .expect("inserts into a cell");
    let saved = document.save().expect("saves");
    let written = main(&saved);
    for expected in [
        format!(r#"<w:p xmlns:w="{W}" xmlns:r="{R}"><w:r>"#),
        format!(r#"<w:tbl xmlns:w="{W}" xmlns:r="{R}"><w:tblPr>"#),
        format!(r#"<w:p xmlns:w="{W}" xmlns:r="{R}"/>"#),
        format!(r#"<w:p xmlns:w="{W}"><w:r>"#),
    ] {
        assert!(written.contains(&expected), "{expected} in {written}");
    }
    let mut reopened = Document::open(saved).expect("reopens");
    assert_eq!(outline(&reopened), outline(&document));

    for document in [&mut document, &mut reopened] {
        document
            .replace_text(&parse("p2"), "Two", "Deux")
            .expect("replaces");
        document
            .replace_text(&parse("t1.r2.c1"), "1", "un")
            .expect("replaces in a cell");
        document
            .replace_text(&parse("t2.r1.c1.p2"), "Three", "Trois")
            .expect("replaces");
        let again = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(outline(&again), outline(document));
    }
}

const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
const R_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const NORMAL: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;

/// A DOCX around `body` with neither a styles part nor a relationship of the main part.
fn bare(body: &str) -> Vec<u8> {
    fixture::with_part(
        &fixture::with_body(body, None, "styles.xml"),
        "word/_rels/document.xml.rels",
        br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#,
    )
}

fn paragraph(text: &str) -> String {
    format!("<w:p><w:r><w:t>{text}</w:t></w:r></w:p>")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}

fn strings(addresses: &[Address]) -> Vec<String> {
    addresses.iter().map(ToString::to_string).collect()
}

/// Address and text of every block.
fn outline(document: &Document) -> Vec<(String, String)> {
    document
        .blocks()
        .map(|block| (block.address().to_string(), block.text().into()))
        .collect()
}

fn part(docx: &[u8], name: &str) -> String {
    let parts = compare::parts(docx);
    String::from_utf8(parts[name].clone()).expect("UTF-8")
}

fn main(docx: &[u8]) -> String {
    part(docx, "word/document.xml")
}

/// What `after` has that `before` lacks, if it is one run of bytes: `before` with the run
/// put in at a place where nothing else changes. Of the places the common prefix and
/// suffix allow, the first that starts a block is taken.
fn added<'a>(before: &str, after: &'a str) -> Option<&'a str> {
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
        .filter_map(|start| after.get(start..start + length))
        .find(|run| run.starts_with("<w:"))
}
