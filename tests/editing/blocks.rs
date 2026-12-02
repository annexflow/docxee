//! Block addresses and the text the document shows for them.

use docxee::{Address, BlockKind, Document};

use crate::fixture;

#[test]
fn outline_numbers_each_kind_separately_and_puts_containers_before_their_blocks() {
    let document = Document::open(fixture::word_like()).expect("opens");
    let outline: Vec<(String, BlockKind)> = document
        .blocks()
        .iter()
        .map(|block| (block.address().to_string(), block.kind()))
        .collect();
    let expected = [
        ("p1", BlockKind::Paragraph),
        ("p2", BlockKind::Paragraph),
        ("p3", BlockKind::Paragraph),
        ("p4", BlockKind::Paragraph),
        ("p5", BlockKind::Paragraph),
        ("p6", BlockKind::Paragraph),
        ("p7", BlockKind::Paragraph),
        ("p8", BlockKind::Paragraph),
        ("p9", BlockKind::Paragraph),
        ("t1", BlockKind::Table),
        ("t1.r1.c1", BlockKind::Cell),
        ("t1.r1.c1.p1", BlockKind::Paragraph),
        ("t1.r1.c2", BlockKind::Cell),
        ("t1.r1.c2.p1", BlockKind::Paragraph),
        ("t1.r1.c3", BlockKind::Cell),
        ("t1.r1.c3.p1", BlockKind::Paragraph),
        ("t1.r2.c1", BlockKind::Cell),
        ("t1.r2.c1.p1", BlockKind::Paragraph),
        ("t1.r2.c2", BlockKind::Cell),
        ("t1.r2.c2.p1", BlockKind::Paragraph),
        ("t1.r2.c3", BlockKind::Cell),
        ("t1.r2.c3.p1", BlockKind::Paragraph),
        // A merged cell counts once: the row has two cells.
        ("t1.r3.c1", BlockKind::Cell),
        ("t1.r3.c1.p1", BlockKind::Paragraph),
        ("t1.r3.c2", BlockKind::Cell),
        ("t1.r3.c2.p1", BlockKind::Paragraph),
        // The fourth row sits in a row-level content control, which takes no step.
        ("t1.r4.c1", BlockKind::Cell),
        ("t1.r4.c1.p1", BlockKind::Paragraph),
        ("t1.r4.c1.t1", BlockKind::Table),
        ("t1.r4.c1.t1.r1.c1", BlockKind::Cell),
        ("t1.r4.c1.t1.r1.c1.p1", BlockKind::Paragraph),
        ("t1.r4.c1.p2", BlockKind::Paragraph),
        ("sdt1", BlockKind::ContentControl),
        ("sdt1.p1", BlockKind::Paragraph),
        ("sdt1.p2", BlockKind::Paragraph),
        // The paragraph inside `w:customXml` is the tenth paragraph of the body.
        ("p10", BlockKind::Paragraph),
        ("p11", BlockKind::Paragraph),
        ("p12", BlockKind::Paragraph),
    ]
    .map(|(address, kind)| (address.to_owned(), kind));
    assert_eq!(outline, expected);
}

#[test]
fn paragraph_text_has_tabs_and_breaks_and_leaves_out_deletions_boxes_and_field_codes() {
    let document = Document::open(fixture::word_like()).expect("opens");
    let text = |address: &str| document.block_text(&parse(address)).expect(address);
    assert_eq!(text("p9"), "Name:\tJohn Smith\nSecond line Smithh");
    assert_eq!(text("p7"), "Price per unit is 120 EUR.");
    assert_eq!(text("p3"), "See page 4 for the schedule.");
    assert_eq!(text("p6"), "Buyer: ACME Ltd.");
    assert!(!document.text().contains("Box text"));
    assert!(!document.text().contains("PAGEREF"));
}

#[test]
fn container_text_has_one_line_per_paragraph() {
    let document = Document::open(fixture::word_like()).expect("opens");
    let text = |address: &str| document.block_text(&parse(address)).expect(address);
    assert_eq!(text("t1.r4.c1"), "Notes\nInner cell\n");
    assert_eq!(text("t1.r4.c1.t1.r1.c1"), "Inner cell");
    assert_eq!(
        text("sdt1"),
        "Signed for the seller:\nSigned for the buyer:"
    );
    assert_eq!(text("p10"), "Governing law: England and Wales.");
    assert_eq!(text("p12"), "");
    let body = document.text();
    assert!(body.starts_with("Supply agreement No. 17\nDelivery is due"));
    assert!(body.contains("\nItem\nQty\nPrice\nPaper A4\n"));
}

#[test]
fn addresses_past_the_end_or_into_a_paragraph_resolve_to_nothing() {
    let document = Document::open(fixture::word_like()).expect("opens");
    for address in [
        "p13",
        "t2",
        "sdt2",
        "t1.r5.c1",
        "t1.r3.c3",
        "sdt1.p3",
        "t1.r1.c1.t1",
    ] {
        assert_eq!(document.block_text(&parse(address)), None, "{address}");
    }
}

#[test]
fn cocoa_documents_read_as_their_html_source() {
    let document = Document::open(fixture::textutil("report-en.docx")).expect("opens");
    let body = document.text();
    assert!(body.starts_with("Quarterly report\n"), "{body}");
    assert!(
        body.contains("Numbers are preliminary <unaudited>."),
        "{body}"
    );
    let contract = Document::open(fixture::textutil("contract-ru.docx")).expect("opens");
    assert!(contract.text().contains("Договор поставки № 17"));
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
