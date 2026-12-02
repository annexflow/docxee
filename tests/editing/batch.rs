//! Revisions and batches of edits applied as one.

use docxee::{Address, BatchError, Boundary, Document, Edit, EditError, Revision};

use crate::compare;
use crate::fixture;

#[test]
fn a_batch_applies_in_order_and_moves_to_the_next_revision() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    assert_eq!(base.number(), 0);
    let next = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p2"), "15 days", "20 days"),
                // The second edit sees the first.
                Edit::replace_text(parse("p2"), "20 days", "25 days"),
                Edit::replace_text(parse("t1.r3.c2"), "4 500", "4 600"),
            ],
        )
        .expect("applies");
    assert_eq!(next.number(), 1);
    assert_eq!(document.revision(), next);
    assert_eq!(
        document.block_text(&parse("p2")).as_deref(),
        Some("Delivery is due within 25 days of signing.")
    );
    assert_eq!(
        document.block_text(&parse("t1.r3.c2")).as_deref(),
        Some("4 600")
    );
}

#[test]
fn a_refused_edit_undoes_the_whole_batch() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p2"), "15 days", "20 days"),
                Edit::replace_text(parse("p2"), "20 days", "25 days"),
                Edit::replace_text(parse("p3"), "schedule", "annex"),
                Edit::replace_text(parse("p6"), "Buyer: ACME", "Client: ACME"),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 3,
                error: EditError::CutsBoundary {
                    ref address,
                    boundary: Boundary::ContentControl,
                    ..
                },
                ..
            } if *address == parse("p6")
        ),
        "{error:?}"
    );
    assert_eq!(error.code(), "cuts_content_control");
    assert_eq!(document.revision(), base);
    assert!(!document.is_edited());
    assert_eq!(
        document.block_text(&parse("p2")).as_deref(),
        Some("Delivery is due within 15 days of signing.")
    );
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&bytes)
    );
}

#[test]
fn a_batch_planned_against_an_older_revision_is_refused() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let planned = document.revision();
    document
        .replace_text(&parse("p2"), "15 days", "20 days")
        .expect("replaces");
    let error = document
        .apply(planned, &[Edit::replace_text(parse("p3"), "4", "5")])
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::StaleRevision { base, current, .. }
                if base == Revision::from(0) && current == Revision::from(1)
        ),
        "{error:?}"
    );
    assert_eq!(error.code(), "stale_revision");
    assert_eq!(
        document.block_text(&parse("p3")).as_deref(),
        Some("See page 4 for the schedule.")
    );
}

#[test]
fn an_empty_batch_changes_nothing() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let base = document.revision();
    assert_eq!(document.apply(base, &[]), Ok(base));
    assert!(!document.is_edited());
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
