//! Tracking mode: replacements recorded as tracked changes, the ids they take, what the
//! settings part asks, and the edits refused while tracking.

use docxee::{Address, BatchError, Document, Edit, EditError, Picture, Position, Tracking};

use crate::{compare, fixture};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// The runs of the fragment, split where it starts and ends, go into a deletion, their
/// text into `w:delText`; the replacement follows in an insertion, in a new run with the
/// properties of the run where the fragment started and none of its attributes. Both
/// changes carry an id above every id of the document, the author and the date with a
/// trailing `Z`. The text reads as replaced, the block reports tracked changes, and the
/// saved document reads the same.
#[test]
fn a_tracked_replacement_deletes_the_fragment_and_inserts_the_replacement() {
    let bold = "<w:rPr><w:b/></w:rPr>";
    let mut document = open(&format!(
        r#"<w:p><w:bookmarkStart w:id="7" w:name="b"/><w:bookmarkEnd w:id="7"/><w:r w:rsidR="00A1">{bold}<w:t>Pay within 15 days.</w:t></w:r></w:p>"#
    ));
    document.set_tracking(Some(dated("Docxee")));
    let revision = document.revision();
    document
        .replace_text(&parse("p1"), "15 days", "30 days")
        .expect("replaces");
    assert_eq!(document.revision().number(), revision.number() + 1);
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("Pay within 30 days.")
    );
    assert!(
        document
            .blocks()
            .next()
            .expect("a block")
            .has_tracked_changes()
    );
    let saved = document.save().expect("saves");
    assert_eq!(
        body(&saved),
        format!(
            concat!(
                r#"<w:p><w:bookmarkStart w:id="7" w:name="b"/><w:bookmarkEnd w:id="7"/>"#,
                r#"<w:r w:rsidR="00A1">{bold}<w:t xml:space="preserve">Pay within </w:t></w:r>"#,
                r#"<w:del w:id="8" w:author="Docxee" w:date="2026-12-04T15:30:00Z"><w:r w:rsidR="00A1">{bold}<w:delText>15 days</w:delText></w:r></w:del>"#,
                r#"<w:ins w:id="9" w:author="Docxee" w:date="2026-12-04T15:30:00Z"><w:r>{bold}<w:t>30 days</w:t></w:r></w:ins>"#,
                r#"<w:r w:rsidR="00A1">{bold}<w:t>.</w:t></w:r></w:p>"#
            ),
            bold = bold
        )
    );
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(
        reopened.block_text(&parse("p1")).as_deref(),
        Some("Pay within 30 days.")
    );
    assert!(reopened.has_tracked_changes());
}

/// A fragment over several runs moves them whole into one deletion, with the proofing marks
/// between them; tabs and breaks stay elements there. A replacement's tab, line feed and
/// non-breaking hyphen become elements of the new run, and without a date the changes
/// carry none.
#[test]
fn a_fragment_over_several_runs_is_deleted_as_one_change() {
    let mut document = open(concat!(
        r#"<w:p><w:r><w:t>Net </w:t></w:r><w:proofErr w:type="spellStart"/>"#,
        r#"<w:r><w:rPr><w:i/></w:rPr><w:t>thirty</w:t><w:tab/></w:r><w:proofErr w:type="spellEnd"/>"#,
        r#"<w:r><w:t>days net</w:t></w:r></w:p>"#
    ));
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), "t thirty\tdays", "t\t60\ndays\u{2011}x")
        .expect("replaces");
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("Net\t60\ndays\u{2011}x net")
    );
    assert_eq!(
        body(&document.save().expect("saves")),
        concat!(
            r#"<w:p><w:r><w:t>Ne</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText xml:space="preserve">t </w:delText></w:r><w:proofErr w:type="spellStart"/>"#,
            r#"<w:r><w:rPr><w:i/></w:rPr><w:delText>thirty</w:delText><w:tab/></w:r><w:proofErr w:type="spellEnd"/>"#,
            r#"<w:r><w:delText>days</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="2" w:author="A"><w:r><w:t>t</w:t><w:tab/><w:t>60</w:t><w:br/><w:t>days</w:t><w:noBreakHyphen/><w:t>x</w:t></w:r></w:ins>"#,
            r#"<w:r><w:t xml:space="preserve"> net</w:t></w:r></w:p>"#
        )
    );
}

/// An empty replacement writes only the deletion, and takes one id.
#[test]
fn an_empty_replacement_writes_only_the_deletion() {
    let mut document = open(&format!("<w:p>{}</w:p>", run("keep drop keep")));
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), " drop", "")
        .expect("replaces");
    document
        .replace_text(&parse("p1"), "keep keep", "kept")
        .expect_err("the deletion lies between the words");
    document
        .replace_text(&parse("p1"), "keep", "kept")
        .expect_err("two occurrences");
    document
        .replace_text(&parse("p1"), "p k", "p, k")
        .expect_err("the deletion lies between the words");
    assert_eq!(
        document.block_text(&parse("p1")).as_deref(),
        Some("keep keep")
    );
    assert_eq!(
        body(&document.save().expect("saves")),
        concat!(
            r#"<w:p><w:r><w:t>keep</w:t></w:r><w:del w:id="1" w:author="A"><w:r><w:delText xml:space="preserve"> drop</w:delText></w:r></w:del>"#,
            r#"<w:r><w:t xml:space="preserve"> keep</w:t></w:r></w:p>"#
        )
    );
}

/// A fragment inside a link, a content control or a field result is tracked there: the
/// changes wrap the runs inside the wrapper, never the wrapper.
#[test]
fn changes_wrap_runs_inside_wrappers() {
    let mut document = open(concat!(
        r#"<w:p><w:hyperlink w:anchor="a"><w:r><w:t>see terms</w:t></w:r></w:hyperlink></w:p>"#,
        r#"<w:p><w:sdt><w:sdtContent><w:r><w:t>ACME Ltd</w:t></w:r></w:sdtContent></w:sdt></w:p>"#
    ));
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), "terms", "the terms")
        .expect("replaces in the link");
    document
        .replace_text(&parse("p2"), "ACME", "Acme")
        .expect("replaces in the control");
    assert_eq!(
        body(&document.save().expect("saves")),
        concat!(
            r#"<w:p><w:hyperlink w:anchor="a"><w:r><w:t xml:space="preserve">see </w:t></w:r>"#,
            r#"<w:del w:id="1" w:author="A"><w:r><w:delText>terms</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="2" w:author="A"><w:r><w:t>the terms</w:t></w:r></w:ins></w:hyperlink></w:p>"#,
            r#"<w:p><w:sdt><w:sdtContent><w:del w:id="3" w:author="A"><w:r><w:delText>ACME</w:delText></w:r></w:del>"#,
            r#"<w:ins w:id="4" w:author="A"><w:r><w:t>Acme</w:t></w:r></w:ins>"#,
            r#"<w:r><w:t xml:space="preserve"> Ltd</w:t></w:r></w:sdtContent></w:sdt></w:p>"#
        )
    );
}

/// Changes go inside every wrapper docxee knows to hold runs beside a deletion: smart
/// tags, custom XML, bidirectional embeddings and simple fields, as well as links and
/// content controls.
#[test]
fn changes_go_inside_the_wrappers_docxee_knows() {
    for (start, end) in [
        (
            r#"<w:smartTag w:uri="urn:x" w:element="place">"#,
            "</w:smartTag>",
        ),
        (
            r#"<w:customXml w:uri="urn:x" w:element="party">"#,
            "</w:customXml>",
        ),
        (r#"<w:dir w:val="rtl">"#, "</w:dir>"),
        (r#"<w:bdo w:val="rtl">"#, "</w:bdo>"),
        (r#"<w:fldSimple w:instr=" PAGE ">"#, "</w:fldSimple>"),
    ] {
        let mut document = open(&format!("<w:p>{start}{}{end}</w:p>", run("abcd")));
        document.set_tracking(Some(Tracking::new("A").expect("an author")));
        document
            .replace_text(&parse("p1"), "bc", "Z")
            .unwrap_or_else(|error| panic!("{start}: {error}"));
        let body = body(&document.save().expect("saves"));
        let at = |part: &str| {
            body.find(part)
                .unwrap_or_else(|| panic!("{part} in {body}"))
        };
        assert!(
            at(start) < at("<w:del ") && at("</w:ins>") < at(end),
            "{body}"
        );
    }
}

/// The runs of a fragment move into a deletion only from under one parent docxee knows,
/// with nothing between them but runs and empty proofing marks. A run nested in another
/// run or in a proofing mark, whose text would stay live inside the deletion, ruby text
/// and an element docxee does not know refuse the replacement, which changes nothing;
/// untracked, each of these replacements applies.
#[test]
fn runs_that_cannot_move_into_a_deletion_are_refused() {
    let ruby = concat!(
        r#"<w:p><w:r><w:ruby><w:rubyPr/><w:rt><w:r><w:t>kan</w:t></w:r></w:rt>"#,
        r#"<w:rubyBase><w:r><w:t>KANJI</w:t></w:r></w:rubyBase></w:ruby></w:r></w:p>"#
    );
    let cases = [
        (
            r#"<w:p><w:r><w:r><w:t>ab</w:t></w:r></w:r><w:r><w:t>cd</w:t></w:r></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:r><w:t>cd</w:t></w:r></w:r></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:proofErr w:type="spellStart"><w:r><w:t>cd</w:t></w:r></w:proofErr></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:proofErr w:type="spellStart"><w:r><w:t>ab</w:t></w:r></w:proofErr><w:r><w:t>cd</w:t></w:r></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:proofErr w:type="spellStart"><w:r><w:t>X</w:t></w:r></w:proofErr><w:r><w:t>cd</w:t></w:r></w:p>"#,
            "bXc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:r><w:t>X</w:t></w:r></w:r><w:r><w:t>cd</w:t></w:r></w:p>"#,
            "bXc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><x:wrap xmlns:x="urn:x"><w:r><w:t>abcd</w:t></w:r></x:wrap></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (
            r#"<w:p><w:wrap><w:r><w:t>abcd</w:t></w:r></w:wrap></w:p>"#,
            "bc",
            "cuts_inline_content",
        ),
        (ruby, "ANJ", "cuts_ruby"),
    ];
    for (paragraph, fragment, code) in cases {
        let mut untracked = open(paragraph);
        untracked
            .replace_text(&parse("p1"), fragment, "Z")
            .unwrap_or_else(|error| panic!("{paragraph} untracked: {error}"));
        let mut document = open(paragraph);
        let before = document.save().expect("saves");
        document.set_tracking(Some(Tracking::new("A").expect("an author")));
        let refused = document
            .replace_text(&parse("p1"), fragment, "Z")
            .expect_err(paragraph);
        assert_eq!(refused.code(), code, "{paragraph}");
        assert!(
            document.save().expect("saves") == before,
            "{paragraph} is unchanged"
        );
    }
}

/// Replacing the whole of the tracking author's own insertion with nothing removes the
/// insertion, which would record nothing; replacing part of it keeps the rest.
#[test]
fn an_emptied_own_insertion_is_removed() {
    let paragraph = concat!(
        r#"<w:p><w:r><w:t xml:space="preserve">Price: </w:t></w:r><w:ins w:id="5" w:author="A">"#,
        r#"<w:r><w:t>120</w:t></w:r><w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> EUR</w:t></w:r>"#,
        r#"</w:ins></w:p>"#
    );
    let mut document = open(&[paragraph, paragraph].concat());
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), "120 EUR", "")
        .expect("deletes in place");
    document
        .replace_text(&parse("p2"), "120", "")
        .expect("deletes in place");
    let flags: Vec<bool> = document
        .blocks()
        .map(|block| block.has_tracked_changes())
        .collect();
    assert_eq!(flags, [false, true]);
    assert_eq!(
        body(&document.save().expect("saves")),
        concat!(
            r#"<w:p><w:r><w:t xml:space="preserve">Price: </w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t xml:space="preserve">Price: </w:t></w:r><w:ins w:id="5" w:author="A">"#,
            r#"<w:r><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> EUR</w:t></w:r></w:ins></w:p>"#
        )
    );
}

/// A fragment wholly inside the tracking author's own insertion is replaced in place,
/// untracked, as Word changes its user's insertion; one inside another author's
/// insertion, or in a run whose formatting is a tracked change, is refused.
#[test]
fn own_insertions_are_edited_in_place_and_other_changes_refused() {
    let insertion = |author: &str, text: &str| {
        format!(
            r#"<w:p><w:r><w:t xml:space="preserve">Price: </w:t></w:r><w:ins w:id="5" w:author="{author}"><w:r><w:t>{text}</w:t></w:r></w:ins></w:p>"#
        )
    };
    let formatted = r#"<w:p><w:r><w:rPr><w:b/><w:rPrChange w:id="6" w:author="A"><w:rPr/></w:rPrChange></w:rPr><w:t>bold text</w:t></w:r></w:p>"#;
    let mut document = open(
        &[
            insertion("A", "120 EUR"),
            insertion("B", "130 EUR"),
            formatted.to_owned(),
        ]
        .concat(),
    );
    let before = document.save().expect("saves");
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), "120", "125")
        .expect("replaces in place");
    for (address, fragment) in [("p2", "130"), ("p2", ": 130"), ("p3", "bold")] {
        let refused = document
            .replace_text(&parse(address), fragment, "x")
            .expect_err("refused");
        assert_eq!(
            refused.code(),
            "cuts_tracked_change",
            "{address} {fragment}"
        );
    }
    let saved = document.save().expect("saves");
    assert_eq!(
        body(&saved),
        body(&before).replacen("120 EUR", "125 EUR", 1),
        "the insertion holds the new text, and nothing else changed"
    );
}

/// New ids lie above every `w:id` of the main part, whatever element holds it, and of the
/// headers, footers, notes and comments its relationships name; they go on one by one
/// across edits, batches and tracking turned off and on.
#[test]
fn new_ids_lie_above_every_id_of_every_part() {
    let main = r#"<w:p><w:bookmarkStart w:id="3" w:name="b"/><w:r><w:t>one two three</w:t></w:r><w:bookmarkEnd w:id="3"/></w:p>"#;
    let story = |root: &str, id: u32| {
        format!(
            r#"<w:{root} xmlns:w="{W}"><w:p><w:bookmarkStart w:id="{id}" w:name="s"/><w:bookmarkEnd w:id="{id}"/></w:p></w:{root}>"#
        )
    };
    let kinds = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
    let relationships = format!(
        concat!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rId1" Type="{k}styles" Target="styles.xml"/>"#,
            r#"<Relationship Id="rId2" Type="{k}header" Target="header1.xml"/>"#,
            r#"<Relationship Id="rId3" Type="{k}footnotes" Target="footnotes.xml"/>"#,
            r#"<Relationship Id="rId4" Type="{k}customXml" Target="../customXml/item1.xml"/>"#,
            r#"</Relationships>"#
        ),
        k = kinds
    );
    let mut bytes = fixture::with_body(main, Some(""), "styles.xml");
    for (name, xml) in [
        ("word/_rels/document.xml.rels", relationships),
        ("word/header1.xml", story("hdr", 40)),
        ("word/footnotes.xml", story("footnotes", 25)),
        // A part the relationships do not name as a story does not count.
        ("customXml/item1.xml", story("hdr", 900)),
    ] {
        bytes = fixture::with_part(&bytes, name, xml.as_bytes());
    }
    let mut document = Document::open(bytes).expect("opens");
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    document
        .replace_text(&parse("p1"), "one", "1")
        .expect("replaces");
    document.set_tracking(None);
    document.set_tracking(Some(Tracking::new("B").expect("an author")));
    let base = document.revision();
    document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p1"), "two", ""),
                Edit::replace_text(parse("p1"), "three", "3"),
            ],
        )
        .expect("applies");
    assert_eq!(
        ids(&document.save().expect("saves")),
        [3, 41, 42, 43, 44, 45, 3]
    );
}

/// A batch refused after a tracked replacement took ids leaves the counter as it was: the
/// next tracked edit takes the ids the refused batch took, as if it never ran. So does a
/// replacement refused by its own checks.
#[test]
fn a_refused_batch_leaves_the_ids_as_they_were() {
    let mut document = open(&format!("<w:p>{}</w:p>", run("alpha beta")));
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    let base = document.revision();
    let refused = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p1"), "alpha", "a"),
                Edit::replace_text(parse("p1"), "missing", "m"),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(refused, BatchError::Refused { index: 1, .. }),
        "{refused:?}"
    );
    assert_eq!(document.revision(), base);
    assert!(!document.is_edited());
    document
        .replace_text(&parse("p1"), "beta", "b")
        .expect("replaces");
    assert_eq!(ids(&document.save().expect("saves")), [1, 2]);
}

/// Ids stop at `i32::MAX`: an edit that would need one past it is refused as an unusable
/// part, and changes nothing.
#[test]
fn ids_past_the_largest_signed_32_bit_number_are_refused() {
    let at = |id: u64| {
        let mut document = open(&format!(
            r#"<w:p><w:bookmarkStart w:id="{id}" w:name="b"/><w:bookmarkEnd w:id="{id}"/>{}</w:p>"#,
            run("old")
        ));
        document.set_tracking(Some(Tracking::new("A").expect("an author")));
        document
    };
    let max = u64::from(i32::MAX.unsigned_abs());
    let mut document = at(max - 1);
    let refused = document
        .replace_text(&parse("p1"), "old", "new")
        .expect_err("needs two ids");
    assert_eq!(refused.code(), "unusable_part");
    assert!(!document.is_edited());
    document
        .replace_text(&parse("p1"), "old", "")
        .expect("one id is left");
    assert_eq!(
        *ids(&document.save().expect("saves")).last().expect("an id"),
        max
    );
    let mut document = at(max);
    assert_eq!(
        document
            .replace_text(&parse("p1"), "old", "")
            .expect_err("no id left")
            .code(),
        "unusable_part"
    );
}

/// Every edit without a tracked form is refused while tracking, alone or in a batch, and
/// applies once tracking is off. Turning tracking on or off is not an edit.
#[test]
fn edits_without_a_tracked_form_are_refused_while_tracking() {
    let mut document = Document::open(fixture::word_like()).expect("opens");
    let picture = Picture::new(&include_bytes!("../fixtures/word-like/word/media/image1.png")[..]);
    let edits = vec![
        Edit::fill_text(parse("p12"), "text"),
        Edit::format_text(parse("p2"), "Delivery", docxee::Format::new().bold(true)),
        Edit::set_paragraph_style(
            parse("p2"),
            docxee::ParagraphStyle::heading(1).expect("a level"),
        ),
        Edit::insert_picture(parse("p2"), "Delivery", picture),
        Edit::replace_picture(
            parse("p9"),
            0,
            &include_bytes!("../fixtures/word-like/word/media/image1.png")[..],
        ),
        Edit::delete_block(parse("p2")),
        Edit::insert_row(parse("t1.r1"), Position::After),
    ];
    #[cfg(feature = "markdown")]
    let edits = [
        edits,
        vec![Edit::insert_markdown(parse("p2"), Position::After, "text")],
    ]
    .concat();
    let revision = document.revision();
    document.set_tracking(Some(Tracking::new("A").expect("an author")));
    assert_eq!(document.revision(), revision);
    for (index, edit) in edits.iter().enumerate() {
        let refused = document
            .apply(revision, std::slice::from_ref(edit))
            .expect_err("refused");
        assert!(
            matches!(
                refused,
                BatchError::Refused {
                    index: 0,
                    error: EditError::TrackingUnsupported,
                    ..
                }
            ),
            "edit {index}: {refused:?}"
        );
    }
    let refused = document
        .delete_block(&parse("p2"))
        .expect_err("refused alone too");
    assert_eq!(refused.code(), "tracking_unsupported");
    assert_eq!(refused.address(), None);
    assert!(!document.is_edited());
    document.set_tracking(None);
    assert_eq!(document.revision(), revision);
    for edit in &edits {
        document
            .apply(document.revision(), std::slice::from_ref(edit))
            .unwrap_or_else(|error| panic!("{edit:?}: {error}"));
    }
}

/// The settings part the main part's relationships name reports whether Word tracks
/// changes and whether protection requires it; tracking does not change it.
#[test]
fn settings_report_what_word_is_asked() {
    let settings = |children: &str| {
        let kinds = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
        let relationships = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="{kinds}styles" Target="styles.xml"/><Relationship Id="rId2" Type="{kinds}settings" Target="settings.xml"/></Relationships>"#
        );
        let mut bytes =
            fixture::with_body(&format!("<w:p>{}</w:p>", run("a")), Some(""), "styles.xml");
        bytes = fixture::with_part(
            &bytes,
            "word/_rels/document.xml.rels",
            relationships.as_bytes(),
        );
        let xml = format!(r#"<w:settings xmlns:w="{W}">{children}</w:settings>"#);
        bytes = fixture::with_part(&bytes, "word/settings.xml", xml.as_bytes());
        let mut document = Document::open(bytes).expect("opens");
        let asked = (
            document.word_tracks_changes(),
            document.requires_tracked_changes(),
        );
        document.set_tracking(Some(Tracking::new("A").expect("an author")));
        document
            .replace_text(&parse("p1"), "a", "b")
            .expect("replaces");
        assert_eq!(
            compare::parts(&document.save().expect("saves"))["word/settings.xml"],
            xml.as_bytes(),
            "the settings stay as they were"
        );
        asked
    };
    assert_eq!(settings(""), (false, false));
    assert_eq!(settings("<w:trackRevisions/>"), (true, false));
    assert_eq!(
        settings(
            r#"<w:trackRevisions w:val="0"/><w:documentProtection w:edit="trackedChanges" w:enforcement="1"/>"#
        ),
        (false, true)
    );
    let word_like = Document::open(fixture::word_like()).expect("opens");
    assert_eq!(
        (
            word_like.word_tracks_changes(),
            word_like.requires_tracked_changes()
        ),
        (false, false)
    );
}

/// The tracking a document records under, and the author's and date's checks.
#[test]
fn tracking_holds_its_author_and_date() {
    let mut document = open(&format!("<w:p>{}</w:p>", run("a")));
    assert_eq!(document.tracking(), None);
    let tracking = dated("Docxee");
    document.set_tracking(Some(tracking.clone()));
    assert_eq!(document.tracking(), Some(&tracking));
    assert_eq!(tracking.author(), "Docxee");
    assert_eq!(tracking.date(), Some("2026-12-04T15:30:00"));
    assert_eq!(
        Tracking::new("").expect_err("refused").code(),
        "invalid_tracking"
    );
}

/// The ids of every `w:id` of the main part of `docx`, in document order.
fn ids(docx: &[u8]) -> Vec<u64> {
    let xml = main(docx);
    xml.match_indices(r#"w:id=""#)
        .map(|(at, found)| {
            let rest = &xml[at + found.len()..];
            rest[..rest.find('"').expect("a closing quote")]
                .parse()
                .expect("a number")
        })
        .collect()
}

fn main(docx: &[u8]) -> String {
    String::from_utf8(compare::parts(docx)["word/document.xml"].clone()).expect("UTF-8")
}

/// What the body of the main part of `docx` holds.
fn body(docx: &[u8]) -> String {
    let xml = main(docx);
    let start = xml.find("<w:body>").expect("a body") + "<w:body>".len();
    let end = xml.rfind("</w:body>").expect("a body's end");
    xml[start..end].to_owned()
}

fn dated(author: &str) -> Tracking {
    Tracking::new(author)
        .and_then(|tracking| tracking.with_date("2026-12-04T15:30:00"))
        .expect("an author and a date")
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

#[test]
fn replace_all_uses_original_non_overlapping_matches_and_keeps_their_runs() {
    for tracking in [None, Some(dated("Author"))] {
        let mut document = open(
            r#"<w:p><w:r><w:rPr><w:b/></w:rPr><w:t>яяяяя</w:t></w:r><w:r><w:t>я</w:t></w:r></w:p>"#,
        );
        document.set_tracking(tracking.clone());
        let revision = document.revision();
        assert_eq!(document.replace_all(&parse("p1"), "яя", "яя!").unwrap(), 3);
        assert_eq!(document.revision().number(), revision.number() + 1);
        let saved = document.save().unwrap();
        assert!(main(&saved).contains("<w:b"));
        if tracking.is_some() {
            let mut changes = ids(&saved);
            changes.sort_unstable();
            changes.dedup();
            assert_eq!(changes.len(), 6);
        }
        assert_eq!(Document::open(saved).unwrap().text(), "яя!яя!яя!");
    }
}

#[test]
fn replace_all_refuses_a_cut_and_rolls_back_the_whole_batch() {
    let mut document = open(
        r#"<w:p><w:r><w:t>ab a</w:t></w:r><w:bookmarkStart w:id="7" w:name="term"/><w:r><w:t>b ab</w:t></w:r><w:bookmarkEnd w:id="7"/></w:p>"#,
    );
    document.set_tracking(Some(dated("Reviewer")));
    let before = document.save().unwrap();
    let base = document.revision();
    let edits = [
        Edit::replace_all(parse("p1"), "a", "A"),
        Edit::replace_all(parse("p1"), "Ab", "x"),
    ];
    assert!(matches!(
        document.apply(base, &edits),
        Err(BatchError::Refused { index: 1, .. })
    ));
    assert_eq!(document.revision(), base);
    assert_eq!(document.save().unwrap(), before);
}

#[test]
fn replace_all_takes_leftmost_matches_and_does_not_revisit_inserted_text() {
    let mut document = open(&format!("<w:p>{}</w:p>", run("ababa aba")));
    assert_eq!(
        document.replace_all(&parse("p1"), "aba", "aba!").unwrap(),
        2
    );
    assert_eq!(document.text(), "aba!ba aba!");
    assert_eq!(document.replace_all(&parse("p1"), "aba!", "").unwrap(), 2);
    assert_eq!(document.text(), "ba ");
    assert!(matches!(
        document.replace_all(&parse("p1"), "missing", ""),
        Err(EditError::FragmentNotFound { .. })
    ));
    assert!(matches!(
        document.replace_all(&parse("p1"), "", "x"),
        Err(EditError::EmptyFragment)
    ));
}
