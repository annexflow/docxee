//! Tracked changes as the outline reports them: which blocks hold any, what a paragraph's
//! mark records, and how edits leave them.

use docxee::{Address, Document, Edit};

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

/// A table counts the changes of its own markup; a row and a cell count their insertion,
/// deletion or merge, and the paragraphs inside hold none of them.
#[test]
fn tables_rows_and_cells_report_the_changes_of_their_markup() {
    let cell = |properties: &str| format!("<w:tc>{properties}<w:p>{}</w:p></w:tc>", run("cell"));
    let body = [
        format!(
            r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/><w:tblPrChange w:id="1" w:author="A"><w:tblPr/></w:tblPrChange></w:tblPr><w:tr>{}</w:tr></w:tbl>"#,
            cell("")
        ),
        "<w:p/>".to_owned(),
        format!(
            r#"<w:tbl><w:tr><w:trPr><w:ins w:id="2" w:author="A"/></w:trPr>{}</w:tr><w:tr>{}{}</w:tr></w:tbl>"#,
            cell(""),
            cell(r#"<w:tcPr><w:cellIns w:id="3" w:author="A"/></w:tcPr>"#),
            cell("")
        ),
        "<w:p/>".to_owned(),
    ]
    .concat();
    let document = open(&body);
    assert_eq!(
        tracked(&document),
        ["t1", "t2", "t2.r1", "t2.r1.c1", "t2.r2", "t2.r2.c1"]
    );
    assert!(document.has_tracked_changes());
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

/// Deleting the blocks that hold changes leaves a document without any; a refused batch
/// puts them back, and the paragraphs an edit writes hold none.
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
