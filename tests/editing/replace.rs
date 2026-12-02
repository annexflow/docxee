//! Replacing text inside a block: what changes, what keeps its formatting, and what is
//! refused.

use docxee::{Address, Boundary, Document, EditError};

use crate::compare::{self, Status};
use crate::fixture;

#[test]
fn replacement_inside_one_run_changes_the_text_and_nothing_else() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .replace_text(&parse("p2"), "15 days", "30 days")
        .expect("replaces");
    let saved = document.save().expect("saves");

    let Status::Changed(diff) = compare::compare(&bytes, &saved)
        .remove("word/document.xml")
        .expect("main part")
    else {
        panic!("the main part changed");
    };
    assert_eq!(diff.lost(), 0, "{diff:?}");
    assert!(
        diff.added_elements.is_empty() && diff.added_attributes.is_empty(),
        "{diff:?}"
    );
    assert_eq!(diff.text.1, diff.text.0.replace("15 days", "30 days"));
    assert!(main_xml(&saved).contains(
        r#"<w:bookmarkStart w:id="0" w:name="term"/><w:r><w:t>30 days</w:t></w:r><w:bookmarkEnd w:id="0"/>"#
    ));
}

#[test]
fn fragment_across_runs_takes_the_formatting_of_the_run_where_it_starts() {
    let body = concat!(
        r#"<w:p w14:paraId="00000001" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml">"#,
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Read the </w:t></w:r>"#,
        r#"<w:r><w:rPr><w:u w:val="single"/></w:rPr><w:t>full terms</w:t></w:r>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve"> before signing.</w:t></w:r></w:p>"#
    );
    let mut document =
        Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens");
    document
        .replace_text(&parse("p1"), "the full terms before", "all terms before")
        .expect("replaces");
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("Read all terms before signing.")
    );
    let xml = main_xml(&document.save().expect("saves"));
    let paragraph = paragraph_xml(&xml, "00000001");
    assert_eq!(
        paragraph,
        concat!(
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve">Read all terms before</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:i/></w:rPr><w:t xml:space="preserve"> signing.</w:t></w:r>"#
        ),
        "the emptied run is gone, the italic run keeps its rest"
    );
}

#[test]
fn tabs_and_line_feeds_in_the_replacement_become_run_elements() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    document
        .replace_text(&parse("p1"), "No. 17", "No.\t17\r\nrev. 2")
        .expect("replaces");
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("Supply agreement No.\t17\nrev. 2")
    );
    let xml = main_xml(&document.save().expect("saves"));
    assert!(xml.contains(
        r#"<w:r><w:rPr><w:b/></w:rPr><w:t>No.</w:t><w:tab/><w:t>17</w:t><w:br/><w:t>rev. 2</w:t></w:r>"#
    ));
}

#[test]
fn removing_all_text_of_a_run_removes_the_run() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    document
        .replace_text(&parse("p1"), " No. 17", "")
        .expect("replaces");
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("Supply agreement")
    );
    let xml = main_xml(&document.save().expect("saves"));
    assert!(paragraph_xml(&xml, "1A2B3C01").ends_with(
        r#"<w:pPr><w:pStyle w:val="Title"/></w:pPr><w:r><w:t xml:space="preserve">Supply agreement</w:t></w:r>"#
    ));
}

#[test]
fn edits_next_to_a_boundary_or_wholly_inside_one_are_allowed() {
    let cases = [
        (
            "p2",
            "15 days",
            "3 weeks",
            "Delivery is due within 3 weeks of signing.",
        ),
        ("p3", "4", "5", "See page 5 for the schedule."),
        ("p4", "1 760", "1 800", "Total units: 1 800 in stock."),
        (
            "p5",
            "full terms",
            "complete terms",
            "Read the complete terms before signing.",
        ),
        ("p6", "ACME Ltd", "Globex LLC", "Buyer: Globex LLC."),
        ("p7", "EUR", "USD", "Price per unit is 120 USD."),
        (
            "p8",
            "assign this",
            "transfer this",
            "The seller may transfer this agreement without consent.",
        ),
        ("t1.r3.c2", "4 500", "4 600", "4 600"),
        ("t1.r4.c1.t1.r1.c1", "Inner", "Nested", "Nested cell"),
        (
            "sdt1",
            "buyer",
            "purchaser",
            "Signed for the seller:\nSigned for the purchaser:",
        ),
        (
            "p10",
            "England and Wales",
            "Scotland",
            "Governing law: Scotland.",
        ),
    ];
    for (address, fragment, replacement, expected) in cases {
        let mut document = Document::open(fixture::word_like()).expect("opens");
        document
            .replace_text(&parse(address), fragment, replacement)
            .unwrap_or_else(|error| panic!("{address}: {error}"));
        let reopened = Document::open(document.save().expect("saves")).expect("reopens");
        assert_eq!(
            reopened.block_text(&parse(address)).as_deref(),
            Some(expected),
            "{address}"
        );
    }
}

#[test]
fn refused_edits_say_why_and_leave_the_document_as_it_was() {
    let cut = |address: &str, boundary| EditError::CutsBoundary {
        address: parse(address),
        boundary,
    };
    let cases = [
        ("p2", "within 15", "x", cut("p2", Boundary::Bookmark)),
        ("p3", "page 4", "x", cut("p3", Boundary::Field)),
        ("p4", ": 1 760", "x", cut("p4", Boundary::Field)),
        ("p5", "the full", "x", cut("p5", Boundary::Hyperlink)),
        ("p5", "terms before", "x", cut("p5", Boundary::Hyperlink)),
        (
            "p6",
            "Buyer: ACME",
            "x",
            cut("p6", Boundary::ContentControl),
        ),
        ("p7", "is 120", "x", cut("p7", Boundary::TrackedChange)),
        ("p8", "agreement without", "x", cut("p8", Boundary::Comment)),
        (
            "p11",
            "aa",
            "x",
            EditError::FragmentAmbiguous {
                address: parse("p11"),
                occurrences: 2,
            },
        ),
        (
            "t1",
            "4 500",
            "x",
            EditError::FragmentAmbiguous {
                address: parse("t1"),
                occurrences: 2,
            },
        ),
        (
            "p2",
            "20 days",
            "x",
            EditError::FragmentNotFound {
                address: parse("p2"),
            },
        ),
        (
            "p2",
            "days of signing.\nNext",
            "x",
            EditError::FragmentNotFound {
                address: parse("p2"),
            },
        ),
        (
            "p99",
            "x",
            "y",
            EditError::NoSuchBlock {
                address: parse("p99"),
            },
        ),
        ("p2", "", "x", EditError::EmptyFragment),
        (
            "p2",
            "15",
            "1\u{1}5",
            EditError::InvalidCharacter { character: '\u{1}' },
        ),
    ];
    let bytes = fixture::word_like();
    for (address, fragment, replacement, expected) in cases {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .replace_text(&parse(address), fragment, replacement)
            .expect_err(address);
        assert_eq!(error, expected, "{address} {fragment:?}");
        assert!(!document.is_edited());
        assert_eq!(
            compare::raw_entries(&document.save().expect("saves")),
            compare::raw_entries(&bytes)
        );
    }
}

#[test]
fn hidden_text_cannot_be_targeted_and_survives_edits_around_it() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    assert_eq!(
        document.replace_text(&parse("p13"), "SECRET-1", "x"),
        Err(EditError::FragmentNotFound {
            address: parse("p13")
        })
    );
    assert_eq!(
        document.replace_text(&parse("p13"), "Visible middle", "Seen"),
        Err(EditError::CutsBoundary {
            address: parse("p13"),
            boundary: Boundary::HiddenText,
        }),
        "visible text must not move around hidden text"
    );
    document
        .replace_text(&parse("p13"), "shown end", "seen at the end")
        .expect("replaces where nothing is hidden between");
    assert_eq!(
        document.block_text(&parse("p13")).as_deref(),
        Some("Visible middle seen at the end.")
    );
    let xml = main_xml(&document.save().expect("saves"));
    assert!(xml.contains("SECRET-1") && xml.contains("SECRET-2"));
}

/// The main document part of a saved package as text.
fn main_xml(docx: &[u8]) -> String {
    let bytes = compare::parts(docx)
        .remove("word/document.xml")
        .expect("a main part");
    String::from_utf8(bytes).expect("UTF-8")
}

/// The children of the paragraph with the given `w14:paraId`, as serialized.
fn paragraph_xml<'a>(xml: &'a str, id: &str) -> &'a str {
    let marker = format!(r#"w14:paraId="{id}""#);
    let start = xml.find(&marker).expect("the paragraph exists");
    let content = start + xml[start..].find('>').expect("the start tag ends") + 1;
    let end = content + xml[content..].find("</w:p>").expect("the paragraph ends");
    &xml[content..end]
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
