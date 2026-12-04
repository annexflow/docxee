//! Deleting blocks: what the saved document keeps, what keeps a block from being deleted,
//! and batches whose addresses name the revision they were planned against.

use docxee::{Address, BatchError, BlockKind, Document, Edit};

use crate::compare;
use crate::fixture;

/// The saved main part is the original less the block's element, byte for byte; every
/// other part is copied, and the document reopens as the edited one reads.
#[test]
fn a_deleted_block_leaves_out_its_element_and_nothing_else() {
    let original = fixture::word_like();
    for (address, element) in [
        ("p2", "w:p"),
        ("t1", "w:tbl"),
        ("sdt1", "w:sdt"),
        // Inside `w:customXml`, which stays.
        ("p10", "w:p"),
        // A table inside a cell, which keeps its paragraphs.
        ("t1.r4.c1.t1", "w:tbl"),
    ] {
        let mut document = Document::open(original.as_slice()).expect("opens");
        let before = document.text();
        let lines = document
            .block_text(&parse(address))
            .expect("the block exists");
        document.delete_block(&parse(address)).expect(address);
        assert_eq!(
            document.text(),
            before.replacen(&format!("{lines}\n"), "", 1),
            "{address}"
        );

        let saved = document.save().expect("saves");
        assert!(
            cut(&main(&original), &main(&saved), element).is_some(),
            "{address}: not one {element} element cut out"
        );
        let unchanged = |entries: Vec<compare::RawEntry>| {
            entries
                .into_iter()
                .filter(|entry| entry.name != "word/document.xml")
                .collect::<Vec<_>>()
        };
        assert_eq!(
            unchanged(compare::raw_entries(&saved)),
            unchanged(compare::raw_entries(&original)),
            "{address}"
        );

        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(outline(&reopened), outline(&document), "{address}");
    }
}

/// An edited paragraph or a deleted block inside a deleted block is not written: the save
/// is the one of deleting the outer block alone.
#[test]
fn edits_and_deletions_inside_a_deleted_block_go_with_it() {
    let original = fixture::word_like();
    let mut alone = Document::open(original.as_slice()).expect("opens");
    alone.delete_block(&parse("t1")).expect("deletes");

    let mut document = Document::open(original.as_slice()).expect("opens");
    document
        .replace_text(&parse("t1.r2.c1"), "Paper A4", "Paper A3")
        .expect("replaces");
    document
        .delete_block(&parse("t1.r4.c1.t1"))
        .expect("deletes the inner table");
    document
        .delete_block(&parse("t1"))
        .expect("deletes the outer one");
    assert_eq!(
        main(&document.save().expect("saves")),
        main(&alone.save().expect("saves"))
    );
}

/// Undoing a refused batch puts every deleted block back where it was, with the edits and
/// deletions inside it, and the save is the original package again.
#[test]
fn a_refused_batch_puts_deleted_blocks_back() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let before = outline(&document);
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("t1.r2.c1"), "Paper A4", "Paper A3"),
                Edit::delete_block(parse("t1.r4.c1.t1")),
                Edit::delete_block(parse("t1")),
                Edit::delete_block(parse("p2")),
                Edit::replace_text(parse("p3"), "no such text", "text"),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(error, BatchError::Refused { index: 4, .. }),
        "{error:?}"
    );
    assert_eq!(document.revision(), base);
    assert!(!document.is_edited());
    assert_eq!(outline(&document), before);
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&original)
    );
}

/// A batch is planned on one revision: a deletion does not move the blocks that later
/// edits name, an edit of a deleted block or of a block inside one is refused, and a
/// refusal names the address the edit was given.
#[test]
fn every_address_of_a_batch_names_a_block_of_its_base_revision() {
    let original = fixture::word_like();
    let mut document = Document::open(original.as_slice()).expect("opens");
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::delete_block(parse("p2")),
                Edit::replace_text(parse("p3"), "See page", "Turn to page"),
                Edit::delete_block(parse("t1")),
                Edit::replace_text(parse("sdt1.p2"), "buyer", "client"),
                Edit::delete_block(parse("p4")),
                Edit::replace_text(parse("p5"), "full terms", "terms"),
            ],
        )
        .expect("applies");
    let texts: Vec<String> = document
        .blocks()
        .take(4)
        .map(|block| block.text().into())
        .collect();
    assert_eq!(
        texts,
        [
            "Supply agreement No. 17",
            "Turn to page 4 for the schedule.",
            "Read the terms before signing.",
            "Buyer: ACME Ltd.",
        ]
    );
    assert_eq!(
        document.block_text(&parse("sdt1.p2")).as_deref(),
        Some("Signed for the client:")
    );

    for (edits, index, code, address) in [
        (
            vec![
                Edit::delete_block(parse("p2")),
                Edit::delete_block(parse("p2")),
            ],
            1,
            "no_such_block",
            "p2",
        ),
        (
            vec![
                Edit::delete_block(parse("t1")),
                Edit::replace_text(parse("t1.r2.c1"), "Paper", "Card"),
            ],
            1,
            "no_such_block",
            "t1.r2.c1",
        ),
        (
            vec![
                Edit::delete_block(parse("p1")),
                Edit::replace_text(parse("p3"), "no such text", "text"),
            ],
            1,
            "fragment_not_found",
            "p3",
        ),
    ] {
        let mut document = Document::open(original.as_slice()).expect("opens");
        let base = document.revision();
        let error = document.apply(base, &edits).expect_err("refused");
        let BatchError::Refused {
            index: refused,
            error,
            ..
        } = error
        else {
            panic!("{error:?}");
        };
        assert_eq!(
            (refused, error.code(), error.address()),
            (index, code, Some(&parse(address)))
        );
        assert!(!document.is_edited());
    }
}

/// A block that holds one end of a range is refused, and the block between the ends,
/// which the range holds whole, is not.
#[test]
fn a_block_holding_one_end_of_a_range_is_refused() {
    let field_start = concat!(
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#,
        r#"<w:r><w:instrText xml:space="preserve"> TOC </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#
    );
    for (start, end, code) in [
        (
            r#"<w:bookmarkStart w:id="7" w:name="b"/>"#,
            r#"<w:bookmarkEnd w:id="7"/>"#,
            "cuts_bookmark",
        ),
        (
            r#"<w:permStart w:id="3" w:edGrp="everyone"/>"#,
            r#"<w:permEnd w:id="3"/>"#,
            "cuts_permission_range",
        ),
        (
            field_start,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            "cuts_field",
        ),
        (
            r#"<w:customXmlInsRangeStart w:id="5" w:author="A"/>"#,
            r#"<w:customXmlInsRangeEnd w:id="5"/>"#,
            "cuts_tracked_change",
        ),
    ] {
        let body = format!(
            "<w:p>{start}{}</w:p><w:p>{}</w:p><w:p>{}{end}</w:p><w:p/>",
            run("one"),
            run("two"),
            run("three")
        );
        for address in ["p1", "p3"] {
            let mut document = open(&body);
            let error = document.delete_block(&parse(address)).expect_err(code);
            assert_eq!(error.code(), code, "{address}");
            assert!(!document.is_edited());
        }
        let mut document = open(&body);
        document.delete_block(&parse("p2")).expect(code);
        assert_eq!(document.text(), "one\nthree\n");
    }

    // As many starts as ends, of different bookmarks: one ends here and the other starts.
    let mut document = open(&format!(
        r#"<w:p><w:bookmarkStart w:id="1" w:name="a"/>{}</w:p><w:p><w:bookmarkEnd w:id="1"/><w:bookmarkStart w:id="2" w:name="b"/>{}</w:p><w:p><w:bookmarkEnd w:id="2"/></w:p>"#,
        run("one"),
        run("two")
    ));
    let error = document.delete_block(&parse("p2")).expect_err("refused");
    assert_eq!(error.code(), "cuts_bookmark");

    // A field's separator alone: its code begins before the block and its result ends
    // after it.
    let mut document = open(&format!(
        r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>REF a</w:instrText></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="separate"/></w:r>{}</w:p><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p><w:p/>"#,
        run("result")
    ));
    let error = document.delete_block(&parse("p2")).expect_err("refused");
    assert_eq!(error.code(), "cuts_field");

    // A table holds the paragraphs of its cells.
    let mut document = open(&format!(
        r#"<w:tbl><w:tr><w:tc><w:p><w:bookmarkStart w:id="1" w:name="b"/>{}</w:p></w:tc></w:tr></w:tbl><w:p>{}<w:bookmarkEnd w:id="1"/></w:p>"#,
        run("cell"),
        run("after")
    ));
    let error = document.delete_block(&parse("t1")).expect_err("refused");
    assert_eq!(error.code(), "cuts_bookmark");
}

/// What a block holds whole goes with it: a bookmark or field that starts and ends in it,
/// a note reference, whose note readers then ignore, and markup of other namespaces that
/// only shares a local name.
#[test]
fn ranges_a_block_holds_whole_go_with_it() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    // The bookmark, then the field.
    document.delete_block(&parse("p2")).expect("deletes p2");
    document.delete_block(&parse("p2")).expect("deletes p3");
    assert_eq!(
        document.block_text(&parse("p2")).as_deref(),
        Some("Total units: 1 760 in stock.")
    );

    let mut document = open(&format!(
        r#"<w:p>{}<w:r><w:footnoteReference w:id="1"/></w:r></w:p><w:p><x:bookmarkStart w:id="2"/>{}<x:commentReference w:id="3"/></w:p><w:p/>"#,
        run("noted"),
        run("foreign")
    ));
    document.delete_block(&parse("p1")).expect("deletes p1");
    document.delete_block(&parse("p1")).expect("deletes p2");
    assert_eq!(document.text(), "");
}

/// A comment's range or anchor, a tracked move and a section break keep their block.
#[test]
fn comments_moves_and_section_breaks_keep_their_blocks() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let error = document.delete_block(&parse("p8")).expect_err("refused");
    assert_eq!(error.code(), "cuts_comment");

    for (body, address, code) in [
        (
            format!(
                r#"<w:p><w:moveFromRangeStart w:id="1" w:name="m" w:author="A"/><w:moveFrom w:id="2" w:author="A">{}</w:moveFrom><w:moveFromRangeEnd w:id="1"/></w:p><w:p/>"#,
                run("moved")
            ),
            "p1",
            "cuts_tracked_change",
        ),
        (
            format!(
                r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr>{}</w:p><w:p/>"#,
                run("first section")
            ),
            "p1",
            "section_break",
        ),
        (
            format!(
                r#"<w:sdt><w:sdtContent><w:p><w:pPr><w:sectPr/></w:pPr>{}</w:p></w:sdtContent></w:sdt><w:p/>"#,
                run("first section")
            ),
            "sdt1",
            "section_break",
        ),
    ] {
        let mut document = open(&body);
        let error = document.delete_block(&parse(address)).expect_err(code);
        assert_eq!(error.code(), code, "{body}");
        assert!(!document.is_edited());
    }
}

/// Accepting the deletion of a paragraph's mark, or the move the mark is the source of,
/// joins the paragraph to the block after it: that block keeps its place. The paragraph
/// before a block is found in reading order, in and out of content controls, but not past
/// a table or out of a cell, and its mark is read as edits left it. A mark inserted or
/// moved here joins nothing once accepted.
#[test]
fn the_block_after_a_mark_deleted_or_moved_away_keeps_its_place() {
    let mark = |change: &str| {
        format!(
            r#"<w:p><w:pPr><w:rPr><w:{change} w:id="1" w:author="A"/></w:rPr></w:pPr>{}</w:p>"#,
            run("joined")
        )
    };
    let deleted = mark("del");
    let paragraph = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let control = |blocks: &str| format!("<w:sdt><w:sdtContent>{blocks}</w:sdtContent></w:sdt>");
    let table = |blocks: &str| format!("<w:tbl><w:tr><w:tc>{blocks}</w:tc></w:tr></w:tbl>");
    let (next, last) = (paragraph("next"), paragraph("last"));
    for (body, refused, deleted_alone) in [
        (
            format!("{deleted}{next}{last}"),
            &["p2"][..],
            &["p1", "p3"][..],
        ),
        (
            format!("{}{next}{last}", mark("moveFrom")),
            &["p2"],
            &["p3"],
        ),
        (format!("{}{next}{last}", mark("ins")), &[], &["p2"]),
        (format!("{}{next}{last}", mark("moveTo")), &[], &["p2"]),
        // Out of a content control, and into one.
        (
            format!("{}{next}{last}", control(&deleted)),
            &["p1"],
            &["sdt1", "p2"],
        ),
        (
            format!("{deleted}{}{last}", control(&format!("{next}{next}"))),
            &["sdt1", "sdt1.p1"],
            &["sdt1.p2"],
        ),
        // A table comes in between, and a cell starts anew.
        (
            format!("{deleted}{}{next}{last}", table(&format!("{next}{next}"))),
            &["t1"],
            &["t1.r1.c1.p1", "p2"],
        ),
        (
            format!("{}{next}{last}", table(&format!("{deleted}{next}{next}"))),
            &["t1.r1.c1.p2"],
            &["t1.r1.c1.p1", "t1.r1.c1.p3", "p1"],
        ),
    ] {
        for address in refused {
            let mut document = open(&body);
            let error = document.delete_block(&parse(address)).expect_err(address);
            assert_eq!(error.code(), "cuts_tracked_change", "{address} of {body}");
            assert_eq!(error.address(), Some(&parse(address)));
            assert!(!document.is_edited());
        }
        for address in deleted_alone {
            let mut document = open(&body);
            document
                .delete_block(&parse(address))
                .unwrap_or_else(|error| panic!("{address} of {body}: {error}"));
        }
    }

    // The mark is read from the paragraph as an edit left it, and refuses a batch whole.
    let mut document = open(&format!("{deleted}{next}{last}"));
    document
        .replace_text(&parse("p1"), "joined", "still joined")
        .expect("replaces");
    let error = document.delete_block(&parse("p2")).expect_err("refused");
    assert_eq!(error.code(), "cuts_tracked_change");
    let error = document
        .apply(
            document.revision(),
            &[
                Edit::delete_block(parse("p3")),
                Edit::delete_block(parse("p2")),
            ],
        )
        .expect_err("refused");
    assert_eq!(error.code(), "cuts_tracked_change");
    assert_eq!(document.text(), "still joined\nnext\nlast");
}

/// A container keeps a block, and the body and a cell end with a paragraph, as Word
/// writes them; a content control may end with a table unless it ends the body or a cell.
/// Only deleting a container's last block changes what the container ends with.
#[test]
fn a_container_keeps_the_paragraph_it_must_end_with() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    for address in [
        // The only block of a cell.
        "t1.r1.c1.p1",
        // After it, the cell would end with its inner table.
        "t1.r4.c1.p2",
    ] {
        let error = document.delete_block(&parse(address)).expect_err(address);
        assert_eq!(error.code(), "required_block", "{address}");
    }
    document
        .delete_block(&parse("t1.r4.c1.p1"))
        .expect("the cell still ends with a paragraph");
    document
        .delete_block(&parse("sdt1.p1"))
        .expect("the content control keeps a paragraph");
    let error = document.delete_block(&parse("sdt1.p1")).expect_err("empty");
    assert_eq!(error.code(), "required_block");

    let table = "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>";
    let paragraph = |text: &str| format!("<w:p>{}</w:p>", run(text));
    let control = |blocks: &str| format!("<w:sdt><w:sdtContent>{blocks}</w:sdtContent></w:sdt>");
    for (body, address, refused) in [
        ("<w:p/>".to_owned(), "p1", true),
        (
            format!("{}{table}{}", paragraph("one"), paragraph("two")),
            "p2",
            true,
        ),
        (
            format!("{}{table}{}", paragraph("one"), paragraph("two")),
            "p1",
            false,
        ),
        // A content control that does not end the body may end with a table.
        (
            format!(
                "{}{}",
                control(&format!("{table}{}", paragraph("in"))),
                paragraph("after")
            ),
            "sdt1.p1",
            false,
        ),
        // Nor does one that ends such a content control.
        (
            format!(
                "{}{}",
                control(&control(&format!("{table}{}", paragraph("in")))),
                paragraph("after")
            ),
            "sdt1.sdt1.p1",
            false,
        ),
        (
            format!(
                "{}{}",
                paragraph("before"),
                control(&format!("{table}{}", paragraph("in")))
            ),
            "sdt1.p1",
            true,
        ),
        (
            format!(
                "{}{}{}",
                paragraph("before"),
                control(table),
                paragraph("after")
            ),
            "p2",
            true,
        ),
        // A body that ends with a table already loses blocks that do not end it.
        (
            format!("{}{}{table}", paragraph("one"), paragraph("two")),
            "p1",
            false,
        ),
    ] {
        let mut document = open(&body);
        let result = document.delete_block(&parse(address));
        match result {
            Err(error) if refused => assert_eq!(error.code(), "required_block", "{body}"),
            Ok(()) if !refused => {}
            result => panic!("{body} {address}: {result:?}"),
        }
    }
}

#[test]
fn cells_and_missing_blocks_are_not_deleted() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    for (address, code) in [
        ("t1.r1.c1", "cell_block"),
        ("t1.r9", "no_such_block"),
        ("t1.r9.c1", "no_such_block"),
        ("p99", "no_such_block"),
        ("t2", "no_such_block"),
    ] {
        let error = document.delete_block(&parse(address)).expect_err(address);
        assert_eq!(error.code(), code, "{address}");
        assert_eq!(error.address(), Some(&parse(address)));
    }
    assert!(!document.is_edited());
}

/// Hidden text in a deleted block is no longer the document's.
#[test]
fn deleting_the_blocks_with_hidden_text_leaves_none() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    assert!(document.has_hidden_text());
    let hidden: Vec<Address> = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Paragraph && block.has_hidden_text())
        .map(|block| block.address().clone())
        .collect();
    assert!(!hidden.is_empty());
    let base = document.revision();
    document
        .apply(
            base,
            &hidden
                .into_iter()
                .map(Edit::delete_block)
                .collect::<Vec<_>>(),
        )
        .expect("deletes");
    assert!(!document.has_hidden_text());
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

/// Address and text of every block.
fn outline(document: &Document) -> Vec<(String, String)> {
    document
        .blocks()
        .map(|block| (block.address().to_string(), block.text().into()))
        .collect()
}

fn main(docx: &[u8]) -> String {
    let parts = compare::parts(docx);
    String::from_utf8(parts["word/document.xml"].clone()).expect("UTF-8")
}

/// What `after` lacks of `before`, if it is one run of bytes that is an `element`
/// element: `after` is `before` with that run left out.
fn cut<'a>(before: &'a str, after: &str, element: &str) -> Option<&'a str> {
    let removed = before.len().checked_sub(after.len())?;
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
    // The run may start anywhere the common prefix and suffix both allow.
    let (open, close) = (format!("<{element}"), format!("</{element}>"));
    (after.len().saturating_sub(suffix)..=prefix.min(after.len()))
        .filter_map(|start| before.get(start..start + removed))
        .find(|run| {
            run.ends_with(&close)
                && run
                    .strip_prefix(&open)
                    .is_some_and(|rest| rest.starts_with([' ', '>']))
        })
}
