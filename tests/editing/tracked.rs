//! Tracked changes as the outline reports them: which blocks hold any, what a paragraph's
//! mark records, and how edits leave them.

use docxee::{Address, Document, Edit, Position};

use crate::fixture;

/// The fixture's insertion and deletion lie in `p7`, its change of a run's formatting in
/// `p13`; no mark of it carries a change.
#[test]
fn the_blocks_with_tracked_changes_are_reported() {
    let document = Document::open(fixture::word_like()).expect("opens");
    assert!(document.has_tracked_changes());
    assert_eq!(tracked(&document), ["p7", "p13"]);
    assert!(document.blocks().all(|block| block.mark_change().is_none()));
}

/// A mark can carry several changes; a paragraph whose mark carries none, and every block
/// that is not a paragraph, reports none.
#[test]
fn a_paragraphs_mark_change_is_reported() {
    let mark = |changes: &str| {
        let changes: String = changes
            .split(' ')
            .map(|change| format!(r#"<w:{change} w:id="1" w:author="A"/>"#))
            .collect();
        format!(
            "<w:p><w:pPr><w:rPr>{changes}</w:rPr></w:pPr>{}</w:p>",
            run("text")
        )
    };
    let body = [
        mark("del"),
        mark("ins del"),
        mark("moveFrom"),
        mark("moveTo"),
        format!("<w:p>{}</w:p>", run("plain")),
        format!(
            "<w:sdt><w:sdtContent>{}</w:sdtContent></w:sdt><w:p/>",
            mark("ins")
        ),
    ]
    .concat();
    let document = open(&body);
    let marks: Vec<(String, [bool; 4])> = document
        .blocks()
        .filter_map(|block| {
            let mark = block.mark_change()?;
            let changes = [
                mark.inserted(),
                mark.deleted(),
                mark.moved_here(),
                mark.moved_away(),
            ];
            Some((block.address().to_string(), changes))
        })
        .collect();
    assert_eq!(
        marks,
        [
            ("p1".to_owned(), [false, true, false, false]),
            ("p2".to_owned(), [true, true, false, false]),
            ("p3".to_owned(), [false, false, false, true]),
            ("p4".to_owned(), [false, false, true, false]),
            ("sdt1.p1".to_owned(), [true, false, false, false]),
        ]
    );
    assert_eq!(
        tracked(&document),
        ["p1", "p2", "p3", "p4", "sdt1", "sdt1.p1"]
    );
    // The text is what Word shows with every change accepted.
    assert_eq!(document.block_text(&parse("p2")).as_deref(), Some("text"));
}

/// A table, row, cell or content control counts the changes of its own markup, and the
/// blocks around it count them too; a row's insertion counts for its cells as well.
#[test]
fn tables_rows_cells_and_controls_report_the_changes_of_their_markup() {
    let document = open(&tracked_body());
    assert_eq!(
        tracked(&document),
        [
            "t1",
            "t1.r1",
            "t1.r2",
            "t1.r2.c1",
            "t1.r3",
            "t1.r3.c1",
            "t1.r3.c1.sdt1",
            "t1.r5",
            "t1.r5.c1",
            "sdt1",
            "p3",
            "t2",
        ]
    );
    assert!(document.has_tracked_changes());
}

/// Every edit leaves the report as the saved document reads it again: the changes of a
/// row, cell or content control leave with it, a new row holds none, and a paragraph an
/// edit writes keeps those it held.
#[test]
fn edits_leave_the_report_as_reopening_reads_it() {
    let cases = [
        (
            "deletes the row with changed properties",
            Edit::delete_block(parse("t1.r1")),
        ),
        (
            "deletes the row of the changed cell",
            Edit::delete_block(parse("t1.r2")),
        ),
        (
            "deletes the control in a cell",
            Edit::delete_block(parse("t1.r3.c1.sdt1")),
        ),
        (
            "deletes the inserted row",
            Edit::delete_block(parse("t1.r5")),
        ),
        (
            "deletes the body's control",
            Edit::delete_block(parse("sdt1")),
        ),
        ("deletes the changed table", Edit::delete_block(parse("t2"))),
        (
            "deletes the changed paragraph",
            Edit::delete_block(parse("p3")),
        ),
        (
            "inserts a row after a changed one",
            Edit::insert_row(parse("t1.r1"), Position::After),
        ),
        (
            "inserts a row before a plain one",
            Edit::insert_row(parse("t1.r4"), Position::Before),
        ),
        (
            "edits the changed paragraph",
            Edit::replace_text(parse("p3"), "plain", "simple"),
        ),
        (
            "edits a plain paragraph",
            Edit::replace_text(parse("p1"), "intro", "opening"),
        ),
    ];
    for (case, edit) in cases {
        let mut document = open(&tracked_body());
        let before = tracked(&document);
        let revision = document.revision();
        document
            .apply(revision, &[edit])
            .unwrap_or_else(|error| panic!("{case}: {error}"));
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(
            (tracked(&document), document.has_tracked_changes()),
            (tracked(&reopened), reopened.has_tracked_changes()),
            "{case}"
        );
        if case.starts_with("deletes") {
            assert!(tracked(&document).len() < before.len(), "{case}");
        }
    }

    // Deleting every block that holds changes leaves a document that reports none.
    let mut document = open(&tracked_body());
    let revision = document.revision();
    let deletions = ["t1.r5", "t1.r3", "t1.r2", "t1.r1", "sdt1", "p3", "t2"]
        .map(|address| Edit::delete_block(parse(address)));
    document.apply(revision, &deletions).expect("deletes");
    assert!(tracked(&document).is_empty());
    assert!(!document.has_tracked_changes());
}

/// A body whose tracked changes lie in the markup of a row (`t1.r1`), a cell
/// (`t1.r2.c1`), a content control in a cell (`t1.r3.c1.sdt1`), an inserted row (`t1.r5`),
/// a content control of the body (`sdt1`), a paragraph (`p3`) and a table (`t2`).
fn tracked_body() -> String {
    let paragraph = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let cell = |markup: &str, text: &str| format!("<w:tc>{markup}{}</w:tc>", paragraph(text));
    let row = |markup: &str, cells: &str| format!("<w:tr>{markup}{cells}</w:tr>");
    let control_properties = r#"<w:sdtPr><w:rPr><w:rPrChange w:id="1" w:author="A"><w:rPr/></w:rPrChange></w:rPr></w:sdtPr>"#;
    let control = |text: &str| {
        format!(
            "<w:sdt>{control_properties}<w:sdtContent>{}</w:sdtContent></w:sdt>",
            paragraph(text)
        )
    };
    [
        paragraph("intro"),
        "<w:tbl><w:tblPr/><w:tblGrid><w:gridCol/></w:tblGrid>".to_owned(),
        row(
            r#"<w:trPr><w:trPrChange w:id="2" w:author="A"><w:trPr/></w:trPrChange></w:trPr>"#,
            &cell("", "a"),
        ),
        row(
            "",
            &cell(
                r#"<w:tcPr><w:tcPrChange w:id="3" w:author="A"><w:tcPr/></w:tcPrChange></w:tcPr>"#,
                "b",
            ),
        ),
        row(
            "",
            &format!("<w:tc>{}{}</w:tc>", control("c"), paragraph("after")),
        ),
        row("", &cell("", "d")),
        row(
            r#"<w:trPr><w:ins w:id="4" w:author="A"/></w:trPr>"#,
            &cell("", "e"),
        ),
        "</w:tbl>".to_owned(),
        paragraph("between"),
        control("f"),
        format!(
            r#"<w:p>{}<w:ins w:id="5" w:author="A">{}</w:ins></w:p>"#,
            run("plain "),
            run("inserted")
        ),
        format!(
            r#"<w:tbl><w:tblPr><w:tblPrChange w:id="6" w:author="A"><w:tblPr/></w:tblPrChange></w:tblPr><w:tr>{}</w:tr></w:tbl>"#,
            cell("", "g")
        ),
        paragraph("end"),
    ]
    .concat()
}

/// Changes around blocks, such as the range markers of a move, belong to no block, and
/// the document still reports them.
#[test]
fn changes_around_blocks_count_for_the_document() {
    let paragraph = format!("<w:p>{}</w:p>", run("moved"));
    let document = open(&format!(
        r#"<w:moveFromRangeStart w:id="1" w:name="m" w:author="A"/>{paragraph}<w:moveFromRangeEnd w:id="1"/><w:p/>"#
    ));
    assert!(document.has_tracked_changes());
    assert!(tracked(&document).is_empty());

    let document = open(&format!("{paragraph}<w:p/>"));
    assert!(!document.has_tracked_changes());
}

/// A paragraph inside a body-level insertion, which the schema does not allow, is still
/// left out of the outline, and the document reports the insertion. Whether Word opens
/// such a file is question 7 of `docs/tracked-changes.md`.
#[test]
fn a_paragraph_inside_a_body_level_insertion_is_left_out_and_reported() {
    let document = open(&format!(
        r#"<w:p>{}</w:p><w:ins w:id="1" w:author="A"><w:p>{}</w:p></w:ins><w:p/>"#,
        run("kept"),
        run("inserted")
    ));
    assert!(document.has_tracked_changes());
    assert!(tracked(&document).is_empty());
    let addresses: Vec<String> = document
        .blocks()
        .map(|block| block.address().to_string())
        .collect();
    assert_eq!(addresses, ["p1", "p2"]);
    assert!(!document.text().contains("inserted"));
}

/// A refused batch leaves the changes as they were, and deleting the paragraphs that hold
/// them leaves a document without any, as it reads again once saved.
#[test]
fn edits_keep_the_report_true() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p13")),
                Edit::delete_block(parse("p7")),
                Edit::delete_block(parse("p99")),
            ],
        )
        .expect_err("refused");
    assert_eq!(error.code(), "no_such_block");
    assert_eq!(tracked(&document), ["p7", "p13"]);

    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p13")),
                Edit::delete_block(parse("p7")),
            ],
        )
        .expect("deletes");
    assert!(!document.has_tracked_changes());
    assert!(tracked(&document).is_empty());

    let reopened = Document::open(document.save().expect("saves")).expect("reopens");
    assert!(!reopened.has_tracked_changes());
}

/// Every block that holds tracked changes, by address.
fn tracked(document: &Document) -> Vec<String> {
    document
        .blocks()
        .filter(|block| block.has_tracked_changes())
        .map(|block| block.address().to_string())
        .collect()
}

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens")
}

fn run(text: &str) -> String {
    format!("<w:r><w:t>{text}</w:t></w:r>")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
