//! What lies between a fragment's ends besides text, and what an edit keeps around it: an
//! edit changes the text it names and nothing else, or it is refused.

use docxee::{Address, Boundary, Document, EditError};

use crate::compare;
use crate::fixture;

fn open(body: &str) -> Document {
    Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens")
}

/// The main part of the document after saving it.
fn saved_main(document: &Document) -> String {
    let bytes = compare::parts(&document.save().expect("saves"))
        .remove("word/document.xml")
        .expect("a main part");
    String::from_utf8(bytes).expect("UTF-8")
}

fn p1() -> Address {
    "p1".parse().expect("an address")
}

/// Content that is not text sits between the ends of each fragment. Replacing used to put
/// the new text before it, so a symbol, a note mark or a picture jumped to after the new
/// text, and a page break became a line break.
#[test]
fn content_between_the_ends_that_is_not_text_refuses_the_edit() {
    let cases = [
        (
            r#"<w:r><w:t xml:space="preserve">Price </w:t><w:sym w:font="Symbol" w:char="F0B1"/><w:t>5 units</w:t></w:r>"#,
            "Price 5",
            Boundary::InlineContent,
        ),
        (
            r#"<w:r><w:t>Clause</w:t></w:r><w:r><w:footnoteReference w:id="1"/></w:r><w:r><w:t xml:space="preserve"> applies</w:t></w:r>"#,
            "Clause applies",
            Boundary::InlineContent,
        ),
        (
            r#"<w:r><w:t>See</w:t><w:drawing/><w:t xml:space="preserve"> above</w:t></w:r>"#,
            "See above",
            Boundary::InlineContent,
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Area </w:t></w:r><m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>x</m:t></m:r></m:oMath><w:r><w:t xml:space="preserve"> grows</w:t></w:r>"#,
            "Area  grows",
            Boundary::InlineContent,
        ),
        (
            r#"<w:r><w:t>End of intro</w:t></w:r><w:r><w:br w:type="page"/></w:r><w:r><w:t>Chapter 1</w:t></w:r>"#,
            "intro\nChapter",
            Boundary::Break,
        ),
        (
            r#"<w:r><w:t>Left</w:t><w:br w:type="column"/><w:t>Right</w:t></w:r>"#,
            "\n",
            Boundary::Break,
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Fixed </w:t></w:r><w:permStart w:id="1" w:edGrp="everyone"/><w:r><w:t>editable</w:t></w:r><w:permEnd w:id="1"/>"#,
            "Fixed editable",
            Boundary::Permission,
        ),
        (
            r#"<w:r><w:t xml:space="preserve">Call </w:t></w:r><w:smartTag w:uri="urn:s" w:element="place"><w:r><w:t>London</w:t></w:r></w:smartTag>"#,
            "Call London",
            Boundary::Markup,
        ),
        (
            r#"<w:ruby><w:rubyPr/><w:rt><w:r><w:t>kana</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>base</w:t></w:r></w:rubyBase></w:ruby>"#,
            "kanabase",
            Boundary::Ruby,
        ),
        (
            r#"<w:r><w:t xml:space="preserve">a </w:t></w:r><mc:AlternateContent><mc:Choice Requires="x"><w:r><w:t>new</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>old</w:t></w:r></mc:Fallback></mc:AlternateContent><w:r><w:t xml:space="preserve"> z</w:t></w:r>"#,
            "a new z",
            Boundary::AlternateContent,
        ),
        (
            r#"<w:r><w:t xml:space="preserve">a </w:t></w:r><mc:AlternateContent><mc:Choice Requires="x"><w:r><w:t>new</w:t></w:r></mc:Choice><mc:Fallback><w:r><w:t>old</w:t></w:r></mc:Fallback></mc:AlternateContent>"#,
            "new",
            Boundary::AlternateContent,
        ),
    ];
    for (runs, fragment, boundary) in cases {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        let before = saved_main(&document);
        let error = document.replace_text(&p1(), fragment, "x").expect_err(runs);
        assert!(
            matches!(error, EditError::CutsBoundary { boundary: cut, ref address, .. }
                if cut == boundary && *address == p1()),
            "{runs}: {error:?}"
        );
        assert!(!document.is_edited(), "{runs}");
        assert_eq!(saved_main(&document), before, "{runs}");
    }
}

/// One end of each fragment sits in a wrapper docxee does not know and the other outside
/// it, or a `w:t` the fragment touches holds more than text. Replacing used to pull the
/// new text into the wrapper when the fragment left it, and to drop what such a `w:t`
/// held besides its text, as it was written anew or removed.
#[test]
fn a_wrapper_left_or_a_text_element_holding_more_than_text_refuses_the_edit() {
    let cases = [
        (
            r#"<x:wrap><w:r><w:t>ab</w:t></w:r></x:wrap><w:r><w:t>cd</w:t></w:r>"#,
            "bc",
        ),
        (
            r#"<w:r><w:t>ab</w:t></w:r><x:wrap><w:r><w:t>cd</w:t></w:r></x:wrap>"#,
            "bc",
        ),
        (r#"<w:r><w:t>ab<x:y k="1"/>cd</w:t></w:r>"#, "bc"),
        (r#"<w:r><w:t>ab<!-- note -->cd</w:t></w:r>"#, "a"),
        (
            r#"<w:r><w:t>ab</w:t></w:r><w:r><w:t>c<?mark here?>d</w:t></w:r><w:r><w:t>ef</w:t></w:r>"#,
            "bcde",
        ),
    ];
    for (runs, fragment) in cases {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        let before = saved_main(&document);
        let error = document
            .replace_text(&p1(), fragment, "XY")
            .expect_err(runs);
        assert!(
            matches!(
                error,
                EditError::CutsBoundary {
                    boundary: Boundary::InlineContent,
                    ..
                }
            ),
            "{runs}: {error:?}"
        );
        assert!(!document.is_edited(), "{runs}");
        assert_eq!(saved_main(&document), before, "{runs}");
    }
}

/// A wrapper docxee does not know that holds both ends of the fragment, and a `w:t`
/// holding more than text that the fragment does not touch, let the edit through and stay
/// as they were.
#[test]
fn a_wrapper_around_the_whole_fragment_or_an_untouched_text_element_is_kept() {
    let cases = [
        (
            r#"<x:wrap><w:r><w:t>ab</w:t></w:r><w:r><w:t>cd</w:t></w:r></x:wrap>"#,
            "<x:wrap><w:r><w:t>aXY</w:t></w:r><w:r><w:t>d</w:t></w:r></x:wrap>",
        ),
        (
            r#"<w:r><w:t>ab<!-- note -->cd</w:t></w:r><w:r><w:t>ef</w:t></w:r>"#,
            "<w:r><w:t>ab<!-- note -->cd</w:t></w:r><w:r><w:t>XY</w:t></w:r>",
        ),
    ];
    for (runs, expected) in cases {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        let fragment = if runs.contains("x:wrap") { "bc" } else { "ef" };
        document
            .replace_text(&p1(), fragment, "XY")
            .unwrap_or_else(|error| panic!("{runs}: {error}"));
        let saved = saved_main(&document);
        assert!(saved.contains(&format!("<w:p>{expected}</w:p>")), "{saved}");
    }
}

/// Text beside such content, inside one part of a ruby, or across a plain line break,
/// proofing marks and rendering marks edits as before.
#[test]
fn edits_beside_content_that_is_not_text_are_allowed() {
    let cases = [
        (
            r#"<w:r><w:t xml:space="preserve">Price </w:t><w:sym w:font="Symbol" w:char="F0B1"/><w:t>5 units</w:t></w:r>"#,
            "5 units",
            "7 units",
            "Price 7 units",
        ),
        (
            r#"<w:r><w:t>End</w:t><w:br/><w:t>Next</w:t></w:r>"#,
            "End\nNext",
            "Last",
            "Last",
        ),
        (
            r#"<w:ruby><w:rubyPr/><w:rt><w:r><w:t>kana</w:t></w:r></w:rt><w:rubyBase><w:r><w:t>base</w:t></w:r></w:rubyBase></w:ruby>"#,
            "base",
            "root",
            "kanaroot",
        ),
        (
            r#"<w:proofErr w:type="spellStart"/><w:r><w:t>Teh</w:t></w:r><w:proofErr w:type="spellEnd"/><w:r><w:t xml:space="preserve"> end</w:t><w:lastRenderedPageBreak/><w:t>s</w:t></w:r>"#,
            "Teh ends",
            "The end",
            "The end",
        ),
    ];
    for (runs, fragment, replacement, expected) in cases {
        let mut document = open(&format!("<w:p>{runs}</w:p>"));
        document
            .replace_text(&p1(), fragment, replacement)
            .unwrap_or_else(|error| panic!("{runs}: {error}"));
        assert_eq!(document.text(), expected, "{runs}");
    }
}

/// `w:noBreakHyphen` reads as U+2011 and is written back from it, so the hyphen is part of
/// the text an edit can see and change, instead of content that moves.
#[test]
fn a_non_breaking_hyphen_is_a_character_of_the_text() {
    let mut document =
        open(r#"<w:p><w:r><w:t>non</w:t><w:noBreakHyphen/><w:t>stop flight</w:t></w:r></w:p>"#);
    assert_eq!(document.text(), "non\u{2011}stop flight");
    document
        .replace_text(&p1(), "non\u{2011}stop", "direct")
        .expect("replaces");
    document
        .replace_text(&p1(), "flight", "round\u{2011}trip")
        .expect("replaces");
    assert_eq!(document.text(), "direct round\u{2011}trip");
    let xml = saved_main(&document);
    assert!(
        xml.contains(
            r#"<w:t>direct</w:t><w:t xml:space="preserve"> round</w:t><w:noBreakHyphen/><w:t>trip</w:t>"#
        ),
        "{xml}"
    );
}

/// The text around the fragment in a `w:t` stays as it was written: a literal tab or line
/// feed there stays a character, where it used to become a `w:tab` or `w:br`.
#[test]
fn text_around_the_fragment_is_kept_as_written() {
    let mut document = open(
        "<w:p><w:r><w:t>line one\nline\ttwo foo</w:t></w:r><w:r><w:t>cd\nef</w:t></w:r></w:p>",
    );
    document
        .replace_text(&p1(), "foo", "bar")
        .expect("replaces");
    let xml = saved_main(&document);
    assert!(xml.contains("<w:t>line one\nline\ttwo bar</w:t>"), "{xml}");

    document
        .replace_text(&p1(), "barcd", "baz")
        .expect("replaces");
    let xml = saved_main(&document);
    assert!(
        xml.contains(
            "<w:t>line one\nline\ttwo baz</w:t></w:r><w:r><w:t xml:space=\"preserve\">\nef</w:t>"
        ),
        "the cut-off rest keeps its line feed, now at its start, so it is preserved: {xml}"
    );
}

/// `xml:space="default"` lets Word trim the space an edit leaves at the start; it becomes
/// `preserve`.
#[test]
fn space_left_at_an_end_is_preserved_even_against_xml_space_default() {
    let mut document = open(r#"<w:p><w:r><w:t xml:space="default">foo bar</w:t></w:r></w:p>"#);
    document.replace_text(&p1(), "foo", "").expect("replaces");
    assert_eq!(document.text(), " bar");
    let xml = saved_main(&document);
    assert!(
        xml.contains(r#"<w:t xml:space="preserve"> bar</w:t>"#),
        "{xml}"
    );
}

/// Run properties out of their place are ignored, but an edit that removed what stood
/// before them would put them in place and hide the rest of the run: the edit is refused
/// because the text outside the fragment would change.
#[test]
fn an_edit_that_would_change_text_outside_the_fragment_is_refused() {
    let mut document = open(r#"<w:p><w:r><w:tab/><w:rPr><w:vanish/></w:rPr><w:cr/></w:r></w:p>"#);
    assert_eq!(document.text(), "\t\n");
    let error = document.replace_text(&p1(), "\t", "").expect_err("refused");
    assert_eq!(error.code(), "malformed_block", "{error:?}");
    assert!(!document.is_edited());
}

/// A carriage return in a `w:t`, written `&#13;`, counts as a line feed when searching
/// and replacing, as one in the fragment does.
#[test]
fn a_carriage_return_in_the_text_matches_a_line_feed() {
    let mut document = open("<w:p><w:r><w:t>a&#13;b</w:t></w:r></w:p>");
    assert_eq!(document.text(), "a\rb");
    assert_eq!(document.find("a\nb").count(), 1);
    assert_eq!(document.find("a\r\nb").count(), 1);
    document.replace_text(&p1(), "a\nb", "c").expect("replaces");
    assert_eq!(document.text(), "c");
}
