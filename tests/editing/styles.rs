//! Paragraph styles by built-in name: found in the styles part, added to it when missing,
//! set on every paragraph of a block, and refused where the result would be unclear or
//! would hide or show text.

use docxee::{Address, BatchError, Boundary, Document, Edit, EditError, Limits, ParagraphStyle};

use crate::compare::{self, Status};
use crate::fixture;

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";

/// A tracked change of a paragraph's properties, which had none before it.
const CHANGED: &str = r#"<w:pPrChange w:id="1" w:author="Reviewer" w:date="2026-12-01T10:00:00Z"><w:pPr/></w:pPrChange>"#;

fn heading(level: u8) -> ParagraphStyle {
    ParagraphStyle::heading(level).expect("a heading level")
}

/// p2 and p3 of the Word-like fixture take a heading and a quote, which its styles part
/// lacks, and p11 the heading again. Only those paragraphs and the styles part change;
/// the styles part gains the two definitions before its end, once each, and a reader
/// finds them again after reopening instead of adding copies.
#[test]
fn missing_styles_are_added_once_and_found_again_after_reopening() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .set_paragraph_style(&parse("p2"), heading(1))
        .expect("sets");
    document
        .set_paragraph_style(&parse("p3"), ParagraphStyle::Quote)
        .expect("sets");
    document
        .set_paragraph_style(&parse("p11"), heading(1))
        .expect("sets");
    let saved = document.save().expect("saves");

    let before = part(&bytes, "word/document.xml");
    let expected = before
        .replacen(
            r#"<w:p w14:paraId="1A2B3C02" w14:textId="77777777">"#,
            r#"<w:p w14:paraId="1A2B3C02" w14:textId="77777777"><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#,
            1,
        )
        .replacen(
            r#"<w:p w14:paraId="1A2B3C03" w14:textId="77777777">"#,
            r#"<w:p w14:paraId="1A2B3C03" w14:textId="77777777"><w:pPr><w:pStyle w:val="Quote"/></w:pPr>"#,
            1,
        )
        .replacen(
            "<w:p><w:r><w:t>Codes:",
            r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Codes:"#,
            1,
        );
    assert_eq!(part(&saved, "word/document.xml"), expected);

    let definitions = inserted(
        &part(&bytes, "word/styles.xml"),
        &part(&saved, "word/styles.xml"),
    );
    let profile = compare::profile(format!(r#"<r xmlns:w="{W}">{definitions}</r>"#).as_bytes());
    let count = |key: &str| profile.attributes.get(key).copied().unwrap_or(0);
    assert_eq!(profile.elements.get(&format!("{{{W}}}style")), Some(&2));
    assert_eq!(count(&format!("{{{W}}}name@{{{W}}}val=heading 1")), 1);
    assert_eq!(count(&format!("{{{W}}}name@{{{W}}}val=Quote")), 1);
    assert_eq!(count(&format!("{{{W}}}style@{{{W}}}styleId=Heading1")), 1);
    assert_eq!(count(&format!("{{{W}}}basedOn@{{{W}}}val=Normal")), 2);
    assert_eq!(count(&format!("{{{W}}}outlineLvl@{{{W}}}val=0")), 1);

    let before = compare::raw_entries(&bytes);
    let after = compare::raw_entries(&saved);
    assert_eq!(before.len(), after.len());
    for (before, after) in before.iter().zip(&after) {
        if !["word/document.xml", "word/styles.xml"].contains(&before.name.as_str()) {
            assert_eq!(after, before, "{} is copied as it was", before.name);
        }
    }

    let original = Document::open(bytes.as_slice()).expect("opens");
    let mut reopened = Document::open(saved.as_slice()).expect("reopens");
    assert_eq!(reopened.text(), original.text());
    reopened
        .set_paragraph_style(&parse("p4"), heading(1))
        .expect("sets");
    reopened
        .set_paragraph_style(&parse("p5"), ParagraphStyle::Quote)
        .expect("sets");
    let resaved = reopened.save().expect("saves");
    assert_eq!(
        part(&resaved, "word/styles.xml"),
        part(&saved, "word/styles.xml")
    );
}

/// Ids are translated in documents made in other languages; names of built-in styles
/// are not. The heading is the style named so, whatever its id and the case of its name,
/// and not the style whose id merely looks like Word's English one; a new style is based
/// on `Normal` by that style's own id.
#[test]
fn a_style_is_found_by_its_name_whatever_its_id() {
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Standard"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="Custom heading"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Überschrift1"><w:name w:val="HEADING 1"/><w:basedOn w:val="Standard"/></w:style>"#
    );
    let body = r#"<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p>"#;
    let bytes = fixture::with_body(body, Some(styles), "styles.xml");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .set_paragraph_style(&parse("p1"), heading(1))
        .expect("sets");
    let saved = document.save().expect("saves");
    assert_eq!(
        compare::compare(&bytes, &saved).remove("word/styles.xml"),
        Some(Status::Same)
    );
    assert!(part(&saved, "word/document.xml").contains(
        r#"<w:p><w:pPr><w:pStyle w:val="Überschrift1"/></w:pPr><w:r><w:t>One</w:t></w:r></w:p>"#
    ));

    document
        .set_paragraph_style(&parse("p2"), ParagraphStyle::Quote)
        .expect("sets");
    let saved = document.save().expect("saves");
    let definition = inserted(
        &part(&bytes, "word/styles.xml"),
        &part(&saved, "word/styles.xml"),
    );
    assert!(
        definition.contains(r#"<w:basedOn w:val="Standard"/><w:next w:val="Standard"/>"#),
        "{definition}"
    );
}

/// `w:pPr` is the paragraph's first child and `w:pStyle` the first child of `w:pPr`. An
/// existing `w:pStyle` changes in place, with whatever else it carries, even out of its
/// schema position, where both of docxee's readers take it from; a second `w:pPr` or
/// `w:pStyle` would leave readers disagreeing.
#[test]
fn the_style_goes_where_the_schema_puts_it_or_changes_in_place() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="T"><w:name w:val="Title"/></w:style>"#;
    let cases = [
        (
            r#"<w:p><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="T"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        ),
        (
            r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="T"/><w:jc w:val="center"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        ),
        (
            r#"<w:p><w:pPr><w:pStyle x:keep="1" w:val="Old"/><w:jc w:val="center"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle x:keep="1" w:val="T"/><w:jc w:val="center"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        ),
        (
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:pStyle w:val="Old"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/><w:pStyle w:val="T"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        ),
        // Readers could take either of two; both name the new style.
        (
            r#"<w:p><w:pPr><w:pStyle w:val="A"/><w:pStyle w:val="B"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="T"/><w:pStyle w:val="T"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
        ),
        (
            "<w:p/>",
            r#"<w:p><w:pPr><w:pStyle w:val="T"/></w:pPr></w:p>"#,
        ),
    ];
    for (body, expected) in cases {
        let mut document =
            Document::open(fixture::with_body(body, Some(styles), "styles.xml")).expect("opens");
        document
            .set_paragraph_style(&parse("p1"), ParagraphStyle::Title)
            .unwrap_or_else(|error| panic!("{body}: {error}"));
        let saved = document.save().expect("saves");
        let main = part(&saved, "word/document.xml");
        assert!(
            main.contains(&format!("<w:body>{expected}</w:body>")),
            "{main}"
        );
        let reopened = Document::open(saved).expect("reopens");
        assert_eq!(
            reopened.block_text(&parse("p1")),
            document.block_text(&parse("p1"))
        );
    }
}

/// A content control and a cell style every paragraph they hold. A table has styles of
/// its own, so a table, or a cell or content control that holds one, is refused rather
/// than restyling the table's paragraphs along with the rest.
#[test]
fn a_content_control_or_cell_styles_every_paragraph_and_a_table_refuses() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .set_paragraph_style(&parse("sdt1"), ParagraphStyle::Quote)
        .expect("sets");
    document
        .set_paragraph_style(&parse("t1.r2.c1"), ParagraphStyle::Quote)
        .expect("sets");
    let main = part(&document.save().expect("saves"), "word/document.xml");
    for paragraph in [
        "Signed for the seller:",
        "Signed for the buyer:",
        "Paper A4",
    ] {
        assert!(
            main.contains(&format!(
                r#"<w:p><w:pPr><w:pStyle w:val="Quote"/></w:pPr><w:r><w:t>{paragraph}</w:t>"#
            )),
            "{paragraph}"
        );
    }

    for address in ["t1", "t1.r4.c1"] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .set_paragraph_style(&parse(address), ParagraphStyle::Quote)
            .expect_err(address);
        assert_eq!(error.code(), "table_block", "{address}: {error}");
        assert_eq!(error.address(), Some(&parse(address)));
        assert_unchanged(&document);
    }
}

/// Every refusal has its code, names the block when it is about the block, and leaves
/// the document, its styles part included, as it was opened.
#[test]
fn refusals_say_why_and_leave_the_document_as_it_was() {
    let text = r#"<w:p><w:r><w:t>Text</w:t></w:r></w:p>"#;
    let styled = |styles: &str| fixture::with_body(text, Some(styles), "styles.xml");
    let normal = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#;
    let cases: Vec<(&str, Vec<u8>, &str, ParagraphStyle, &str)> = vec![
        (
            "no styles part",
            fixture::textutil("report-en.docx"),
            "p1",
            ParagraphStyle::Title,
            "no_styles_part",
        ),
        (
            "no such block",
            fixture::word_like(),
            "p99",
            ParagraphStyle::Title,
            "no_such_block",
        ),
        (
            "a paragraph style that hides runs, which a heading would show",
            fixture::word_like(),
            "p14",
            heading(1),
            "changes_hidden_text",
        ),
        (
            "a quote style that hides text, on an empty paragraph",
            fixture::with_body(
                "<w:p/>",
                Some(concat!(
                    r#"<w:style w:type="paragraph" w:styleId="Q"><w:name w:val="Quote"/>"#,
                    r#"<w:rPr><w:vanish/></w:rPr></w:style>"#
                )),
                "styles.xml",
            ),
            "p1",
            ParagraphStyle::Quote,
            "changes_hidden_text",
        ),
        (
            "a quote style based on one that hides text",
            styled(concat!(
                r#"<w:style w:type="paragraph" w:styleId="Secret"><w:name w:val="Secret"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="Q"><w:name w:val="Quote"/><w:basedOn w:val="Secret"/></w:style>"#
            )),
            "p1",
            ParagraphStyle::Quote,
            "changes_hidden_text",
        ),
        (
            "a new style based on a Normal that hides text",
            styled(
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="N"><w:name w:val="Normal"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
            ),
            "p1",
            ParagraphStyle::Quote,
            "changes_hidden_text",
        ),
        (
            // Read while indexing as the default style, which hides; read again from the
            // saved file as itself, which does not.
            "a new style where the default paragraph style hides text",
            styled(
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="Body"><w:name w:val="Body Text"/><w:rPr><w:vanish/></w:rPr></w:style>"#,
            ),
            "p1",
            ParagraphStyle::Quote,
            "changes_hidden_text",
        ),
        (
            "two styles of the name",
            styled(concat!(
                r#"<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1"/></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="H2"><w:name w:val="Heading 1"/></w:style>"#
            )),
            "p1",
            heading(1),
            "style_conflict",
        ),
        (
            "a second style of the name with spaces around it",
            styled(concat!(
                r#"<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1"/></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="H2"><w:name w:val=" heading 1 "/></w:style>"#
            )),
            "p1",
            heading(1),
            "style_conflict",
        ),
        (
            "the name only with spaces around it",
            styled(
                r#"<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1&#9;"/></w:style>"#,
            ),
            "p1",
            heading(1),
            "style_conflict",
        ),
        (
            "a character style of the name",
            styled(
                r#"<w:style w:type="character" w:styleId="TitleChar"><w:name w:val="Title"/></w:style>"#,
            ),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            "a table style of the name",
            styled(r#"<w:style w:type="table" w:styleId="T"><w:name w:val="Title"/></w:style>"#),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            "a style with a second name",
            styled(
                r#"<w:style w:type="paragraph" w:styleId="T"><w:name w:val="Title"/><w:name w:val="Plain"/></w:style>"#,
            ),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            "a style of the name without an id",
            styled(r#"<w:style w:type="paragraph"><w:name w:val="Title"/></w:style>"#),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            "a style of the name with an empty id",
            styled(r#"<w:style w:type="paragraph" w:styleId=""><w:name w:val="Title"/></w:style>"#),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            // Word 2003 wrote aliases into the name after a comma.
            "a style that carries the name with an alias",
            styled(
                r#"<w:style w:type="paragraph" w:styleId="H1"><w:name w:val="heading 1,H1"/></w:style>"#,
            ),
            "p1",
            heading(1),
            "style_conflict",
        ),
        (
            "an empty content control where the name is unclear",
            fixture::with_body(
                "<w:sdt><w:sdtContent/></w:sdt>",
                Some(concat!(
                    r#"<w:style w:type="paragraph" w:styleId="Q1"><w:name w:val="Quote"/></w:style>"#,
                    r#"<w:style w:type="paragraph" w:styleId="Q2"><w:name w:val="quote"/></w:style>"#
                )),
                "styles.xml",
            ),
            "sdt1",
            ParagraphStyle::Quote,
            "style_conflict",
        ),
        (
            "an empty content control in a document without a styles part",
            fixture::with_part(
                &fixture::with_body("<w:sdt><w:sdtContent/></w:sdt>", Some(""), "styles.xml"),
                "word/_rels/document.xml.rels",
                br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"/>"#,
            ),
            "sdt1",
            ParagraphStyle::Quote,
            "no_styles_part",
        ),
        (
            "a content control that holds a table",
            fixture::with_body(
                concat!(
                    r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>Above</w:t></w:r></w:p>"#,
                    r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>Cell</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#,
                    r#"</w:sdtContent></w:sdt>"#
                ),
                Some(normal),
                "styles.xml",
            ),
            "sdt1",
            ParagraphStyle::Quote,
            "table_block",
        ),
        (
            "a style of the name whose id another style shares",
            styled(concat!(
                r#"<w:style w:type="paragraph" w:styleId="T"><w:name w:val="Title"/></w:style>"#,
                r#"<w:style w:type="paragraph" w:styleId="t"><w:name w:val="Other"/></w:style>"#
            )),
            "p1",
            ParagraphStyle::Title,
            "style_conflict",
        ),
        (
            "a new style and two Normal styles to base it on",
            styled(&format!(
                r#"{normal}<w:style w:type="paragraph" w:styleId="N2"><w:name w:val="normal"/></w:style>"#
            )),
            "p1",
            ParagraphStyle::Quote,
            "style_conflict",
        ),
        (
            "paragraph properties out of place",
            fixture::with_body(
                r#"<w:p><w:r><w:t>Text</w:t></w:r><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#,
                Some(normal),
                "styles.xml",
            ),
            "p1",
            ParagraphStyle::Quote,
            "malformed_block",
        ),
        (
            // Rejecting the change puts back the properties it recorded, which name no
            // style, and the style set here would go with them.
            "a paragraph whose properties are a tracked change",
            fixture::with_body(
                &format!(
                    r#"<w:p><w:pPr><w:jc w:val="center"/>{CHANGED}</w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#
                ),
                Some(normal),
                "styles.xml",
            ),
            "p1",
            ParagraphStyle::Quote,
            "cuts_tracked_change",
        ),
        (
            "a paragraph whose properties are a tracked change under another prefix",
            fixture::with_body(
                &format!(
                    concat!(
                        r#"<w:p xmlns:v="{W}"><w:pPr><v:pStyle v:val="Normal"/><v:pPrChange v:id="1" v:author="Reviewer">"#,
                        r#"<v:pPr/></v:pPrChange></w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#
                    ),
                    W = W
                ),
                Some(normal),
                "styles.xml",
            ),
            "p1",
            ParagraphStyle::Quote,
            "cuts_tracked_change",
        ),
        (
            // The first paragraph takes the style, which is added for it, before the
            // second refuses: both are undone.
            "a content control whose second paragraph's properties are a tracked change",
            fixture::with_body(
                &format!(
                    concat!(
                        r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>First</w:t></w:r></w:p>"#,
                        r#"<w:p><w:pPr>{CHANGED}</w:pPr><w:r><w:t>Second</w:t></w:r></w:p>"#,
                        r#"</w:sdtContent></w:sdt>"#
                    ),
                    CHANGED = CHANGED
                ),
                Some(normal),
                "styles.xml",
            ),
            "sdt1",
            heading(1),
            "cuts_tracked_change",
        ),
        (
            "a styles relationship to the main part",
            fixture::with_body(text, None, "document.xml"),
            "p1",
            ParagraphStyle::Quote,
            "unusable_part",
        ),
        (
            "a styles part whose root is not w:styles",
            fixture::with_part(
                &styled(""),
                "word/styles.xml",
                format!(r#"<w:document xmlns:w="{W}"/>"#).as_bytes(),
            ),
            "p1",
            ParagraphStyle::Quote,
            "unusable_part",
        ),
    ];
    for (case, bytes, address, style, code) in cases {
        let mut document = Document::open(bytes).unwrap_or_else(|error| panic!("{case}: {error}"));
        let revision = document.revision();
        let error = document
            .set_paragraph_style(&parse(address), style)
            .expect_err(case);
        assert_eq!(error.code(), code, "{case}: {error}");
        let about_the_block =
            !matches!(code, "no_styles_part" | "style_conflict" | "unusable_part");
        assert_eq!(
            error.address(),
            about_the_block.then(|| parse(address)).as_ref(),
            "{case}"
        );
        assert_eq!(document.revision(), revision, "{case}");
        assert_unchanged(&document);
    }
}

/// A new style takes an id that no style has, of any type, and that no style names. A
/// style based on a missing id resolves to nothing; giving that id to a new style based
/// on `Normal` would make it resolve to `Normal` and show the text the document defaults
/// hide.
#[test]
fn a_new_style_takes_an_id_that_no_style_has_or_names() {
    let styles = concat!(
        r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#,
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/><w:rPr><w:vanish w:val="0"/></w:rPr></w:style>"#,
        r#"<w:style w:type="character" w:styleId="Heading1"><w:name w:val="Heading 1 Char"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Child"><w:name w:val="Child"/><w:basedOn w:val="Quote"/></w:style>"#
    );
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Child"/></w:pPr><w:r><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Heading</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Quoted</w:t></w:r></w:p>"#
    );
    let mut document =
        Document::open(fixture::with_body(body, Some(styles), "styles.xml")).expect("opens");
    assert_eq!(document.text(), "\nHeading\nQuoted");
    document
        .set_paragraph_style(&parse("p2"), heading(1))
        .expect("sets");
    document
        .set_paragraph_style(&parse("p3"), ParagraphStyle::Quote)
        .expect("sets");
    let saved = document.save().expect("saves");
    let main = part(&saved, "word/document.xml");
    assert!(main.contains(r#"<w:pStyle w:val="Heading1_1"/>"#), "{main}");
    assert!(main.contains(r#"<w:pStyle w:val="Quote_1"/>"#), "{main}");
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(reopened.text(), "\nHeading\nQuoted");
    assert!(reopened.has_hidden_text());
}

/// A paragraph that names a style the document lacks has the default style. A new style
/// takes no id that any part names, the main part or another, ignoring ASCII case, nor one
/// that a style names as the one after it or linked to it, so that such a paragraph keeps
/// the style it has. A style without a type is a paragraph style, and is found by its
/// name.
#[test]
fn a_new_style_takes_no_id_that_a_part_names() {
    let styles = concat!(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:styleId="Sub"><w:name w:val="Subtitle"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="Body"><w:name w:val="Body"/><w:next w:val="title"/><w:link w:val="NOSPACING"/></w:style>"#,
        r#"<w:style w:type="character" w:styleId="caption"><w:name w:val="Caption Char"/></w:style>"#
    );
    let paragraph = |text: &str| format!(r#"<w:p><w:r><w:t>{text}</w:t></w:r></w:p>"#);
    let mut body: String = ["One", "Two", "Three", "Four", "Five", "Six", "Seven"]
        .map(paragraph)
        .concat();
    body.push_str(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plain</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="quote"/></w:pPr><w:r><w:t>Plain too</w:t></w:r></w:p>"#
    ));
    let numbering = format!(
        concat!(
            r#"<w:numbering xmlns:w="{W}"><w:abstractNum w:abstractNumId="0">"#,
            r#"<w:lvl w:ilvl="0"><w:pStyle w:val="ListBullet"/></w:lvl></w:abstractNum></w:numbering>"#
        ),
        W = W
    );
    let bytes = fixture::with_part(
        &fixture::with_body(&body, Some(styles), "styles.xml"),
        "word/numbering.xml",
        numbering.as_bytes(),
    );
    let mut document = Document::open(bytes).expect("opens");
    let styles = [
        ("p1", heading(1), "Heading1_1"),
        ("p2", ParagraphStyle::Quote, "Quote_1"),
        ("p3", ParagraphStyle::ListBullet, "ListBullet_1"),
        ("p4", ParagraphStyle::Title, "Title_1"),
        ("p5", ParagraphStyle::NoSpacing, "NoSpacing_1"),
        ("p6", ParagraphStyle::Caption, "Caption_1"),
        ("p7", ParagraphStyle::Subtitle, "Sub"),
    ];
    for (address, style, _) in styles {
        document
            .set_paragraph_style(&parse(address), style)
            .expect(address);
    }
    let saved = document.save().expect("saves");
    let main = part(&saved, "word/document.xml");
    for (address, _, id) in styles {
        assert!(
            main.contains(&format!(r#"<w:pStyle w:val="{id}"/>"#)),
            "{address}: {main}"
        );
    }
    assert!(main.contains(r#"<w:pStyle w:val="Heading1"/></w:pPr><w:r><w:t>Plain</w:t>"#));
    assert!(main.contains(r#"<w:pStyle w:val="quote"/></w:pPr><w:r><w:t>Plain too</w:t>"#));
    let styles = part(&saved, "word/styles.xml");
    for id in [
        "Heading1",
        "Quote",
        "ListBullet",
        "Title",
        "NoSpacing",
        "Caption",
    ] {
        assert!(!styles.contains(&format!(r#"w:styleId="{id}""#)), "{id}");
    }
    assert!(!styles.contains(r#"<w:name w:val="Subtitle"/><w:basedOn"#));
}

/// A content control that holds no paragraph changes nothing, though it is refused as
/// one that holds some would be: no style is added that no paragraph uses.
#[test]
fn an_empty_content_control_adds_no_style() {
    let bytes = fixture::with_body("<w:sdt><w:sdtContent/></w:sdt>", Some(""), "styles.xml");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let revision = document.revision();
    document
        .set_paragraph_style(&parse("sdt1"), ParagraphStyle::Quote)
        .expect("sets");
    assert_eq!(document.revision().number(), revision.number() + 1);
    assert_unchanged(&document);
}

/// Setting the style a paragraph has is an edit like any other: the revision moves, the
/// paragraph reads and means the same, and the styles part is not touched.
#[test]
fn setting_the_style_a_paragraph_has_changes_nothing_else() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let revision = document.revision();
    document
        .set_paragraph_style(&parse("p1"), ParagraphStyle::Title)
        .expect("sets");
    assert_eq!(document.revision().number(), revision.number() + 1);
    let saved = document.save().expect("saves");
    for (name, status) in compare::compare(&bytes, &saved) {
        if name == "word/document.xml" {
            assert!(
                matches!(status, Status::Same | Status::XmlEqual),
                "{status:?}"
            );
        } else {
            assert_eq!(status, Status::Same, "{name}");
        }
    }
}

/// A batch whose last edit is refused after an earlier one added a style undoes the
/// added style too.
#[test]
fn a_batch_refused_after_a_style_was_added_is_undone_with_the_styles_part() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p2"), "15 days", "30 days"),
                Edit::set_paragraph_style(parse("p3"), heading(2)),
                Edit::set_paragraph_style(parse("t1"), heading(2)),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 2,
                error: EditError::TableBlock { .. },
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(document.revision(), base);
    assert_unchanged(&document);
    assert_eq!(
        compare::raw_entries(&document.save().expect("saves")),
        compare::raw_entries(&bytes)
    );
}

/// A block of several paragraphs is one edit: when a later paragraph refuses, the
/// earlier one and the added style are undone.
#[test]
fn a_block_refused_on_a_later_paragraph_leaves_nothing_behind() {
    let body = concat!(
        r#"<w:sdt><w:sdtContent><w:p><w:r><w:t>First</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>Second</w:t></w:r><w:pPr><w:jc w:val="center"/></w:pPr></w:p>"#,
        r#"</w:sdtContent></w:sdt>"#
    );
    let mut document =
        Document::open(fixture::with_body(body, Some(""), "styles.xml")).expect("opens");
    let error = document
        .set_paragraph_style(&parse("sdt1"), heading(1))
        .expect_err("refused");
    assert_eq!(error.code(), "malformed_block", "{error}");
    assert_unchanged(&document);
}

/// A batch that reaches a paragraph whose properties are a tracked change is refused
/// there, and the replacement and the style added before it are undone: the document
/// saves byte for byte as it was opened.
#[test]
fn a_batch_refused_on_tracked_paragraph_properties_leaves_the_bytes_as_they_were() {
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:t>First</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:jc w:val="center"/>{CHANGED}</w:pPr><w:r><w:t>Second</w:t></w:r></w:p>"#
        ),
        CHANGED = CHANGED
    );
    let bytes = fixture::with_body(&body, Some(""), "styles.xml");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_text(parse("p1"), "First", "One"),
                Edit::set_paragraph_style(parse("p1"), heading(1)),
                Edit::set_paragraph_style(parse("p2"), heading(1)),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 2,
                error: EditError::CutsBoundary {
                    boundary: Boundary::TrackedChange,
                    ..
                },
                ..
            }
        ),
        "{error:?}"
    );
    assert_eq!(error.code(), "cuts_tracked_change");
    assert_eq!(document.revision(), base);
    assert_unchanged(&document);
    assert_eq!(document.save().expect("saves"), bytes);
}

/// Only a change of the paragraph's own properties refuses a style. A tracked change of
/// the paragraph mark's formatting (`w:rPrChange` in the paragraph's `w:rPr`) keeps no
/// style, and an element of another namespace that shares the local name is not a
/// tracked change.
#[test]
fn other_tracked_formatting_in_the_properties_does_not_refuse_a_style() {
    let styles = r#"<w:style w:type="paragraph" w:styleId="Q"><w:name w:val="Quote"/></w:style>"#;
    let properties = concat!(
        r#"<w:jc w:val="center"/><w:rPr><w:b/><w:rPrChange w:id="2" w:author="Reviewer"><w:rPr/></w:rPrChange></w:rPr>"#,
        r#"<x:pPrChange><w:pPr/></x:pPrChange>"#
    );
    let body = format!(r#"<w:p><w:pPr>{properties}</w:pPr><w:r><w:t>Text</w:t></w:r></w:p>"#);
    let mut document =
        Document::open(fixture::with_body(&body, Some(styles), "styles.xml")).expect("opens");
    document
        .set_paragraph_style(&parse("p1"), ParagraphStyle::Quote)
        .expect("sets");
    let main = part(&document.save().expect("saves"), "word/document.xml");
    assert!(
        main.contains(&format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Q"/>{properties}</w:pPr>"#
        )),
        "{main}"
    );
}

/// A styles part may bind the WordprocessingML namespace to any prefix, to the default
/// namespace, or `w` to another namespace; it may be strict, start with a byte order mark,
/// be one empty tag, or have markup after its root. The definition is written in the root's
/// namespace, declaring `w` where it is not bound to it, so that the saved file opens and
/// a later edit finds the style instead of adding it again.
#[test]
fn a_definition_binds_its_namespace_whatever_prefix_the_styles_part_uses() {
    let normal = |prefix: &str| {
        format!(
            r#"<{prefix}style {prefix}type="paragraph" {prefix}default="1" {prefix}styleId="Normal"><{prefix}name {prefix}val="Normal"/></{prefix}style>"#
        )
    };
    let cases = [
        (
            W,
            format!(r#"<s:styles xmlns:s="{W}">{}</s:styles>"#, normal("s:")),
        ),
        (W, format!(r#"<styles xmlns="{W}"/>"#)),
        (
            W,
            format!(
                r#"<x:styles xmlns:x="{W}" xmlns:w="urn:not-word">{}</x:styles>"#,
                normal("x:")
            ),
        ),
        (
            W,
            format!(
                "\u{feff}<w:styles xmlns:w=\"{W}\">\n  {}\n</w:styles>\n<!-- after the root -->\n",
                normal("w:")
            ),
        ),
        (
            W_STRICT,
            format!(
                r#"<w:styles xmlns:w="{W_STRICT}">{}</w:styles>"#,
                normal("w:")
            ),
        ),
    ];
    for (word, styles) in cases {
        let body = r#"<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p>"#;
        let mut bytes = fixture::with_body(body, Some(""), "styles.xml");
        bytes = fixture::with_part(&bytes, "word/styles.xml", styles.as_bytes());
        if word == W_STRICT {
            let main = part(&bytes, "word/document.xml").replace(W, W_STRICT);
            bytes = fixture::with_part(&bytes, "word/document.xml", main.as_bytes());
        }
        let mut document =
            Document::open(bytes).unwrap_or_else(|error| panic!("{styles}: {error}"));
        document
            .set_paragraph_style(&parse("p1"), heading(1))
            .unwrap_or_else(|error| panic!("{styles}: {error}"));
        let saved = document.save().expect("saves");
        let profile = compare::profile(part(&saved, "word/styles.xml").as_bytes());
        assert_eq!(
            profile
                .attributes
                .get(&format!("{{{word}}}name@{{{word}}}val=heading 1")),
            Some(&1),
            "{styles}"
        );

        let mut reopened =
            Document::open(saved.as_slice()).unwrap_or_else(|error| panic!("{styles}: {error}"));
        assert_eq!(reopened.text(), "One\nTwo", "{styles}");
        reopened
            .set_paragraph_style(&parse("p2"), heading(1))
            .unwrap_or_else(|error| panic!("{styles}: {error}"));
        let resaved = reopened.save().expect("saves");
        assert_eq!(
            part(&resaved, "word/styles.xml"),
            part(&saved, "word/styles.xml"),
            "{styles}"
        );
    }
}

/// A main part whose WordprocessingML namespace is only the default one has no prefix
/// for `w:val`, and an unprefixed `val` is in no namespace, which Word ignores: the new
/// `w:pStyle` declares one.
#[test]
fn a_main_part_without_a_prefix_for_wordprocessingml_gets_one_declared() {
    let bytes = fixture::with_part(
        &fixture::with_body(
            "",
            Some(r#"<w:style w:type="paragraph" w:styleId="T"><w:name w:val="Title"/></w:style>"#),
            "styles.xml",
        ),
        "word/document.xml",
        format!(r#"<document xmlns="{W}"><body><p><r><t>Text</t></r></p></body></document>"#)
            .as_bytes(),
    );
    let mut document = Document::open(bytes).expect("opens");
    document
        .set_paragraph_style(&parse("p1"), ParagraphStyle::Title)
        .expect("sets");
    let saved = document.save().expect("saves");
    let main = part(&saved, "word/document.xml");
    assert!(
        main.contains(&format!(
            r#"<p><pPr><pStyle xmlns:w="{W}" w:val="T"/></pPr>"#
        )),
        "{main}"
    );
    let profile = compare::profile(main.as_bytes());
    assert_eq!(
        profile
            .attributes
            .get(&format!("{{{W}}}pStyle@{{{W}}}val=T")),
        Some(&1)
    );
    assert_eq!(Document::open(saved).expect("reopens").text(), "Text");
}

/// A definition that would make the styles part, or the package, larger than the limits
/// the document was opened with is refused, so that the saved file opens again.
#[test]
fn a_definition_past_the_limits_is_refused() {
    let padding = format!(
        r#"<w:style w:type="paragraph" w:styleId="Pad"><w:name w:val="{}"/></w:style>"#,
        "p".repeat(20_000)
    );
    let bytes = fixture::with_body("<w:p/>", Some(&padding), "styles.xml");
    let size = |name: &str| {
        compare::parts(&bytes)
            .get(name)
            .map(|part| part.len() as u64)
            .expect("the part")
    };
    let total: u64 = compare::parts(&bytes)
        .values()
        .map(|part| part.len() as u64)
        .sum();
    for limits in [
        Limits::default().with_max_part_bytes(size("word/styles.xml")),
        Limits::default().with_max_total_bytes(total),
    ] {
        let mut document = Document::open_with_limits(bytes.as_slice(), &limits).expect("opens");
        let error = document
            .set_paragraph_style(&parse("p1"), heading(1))
            .expect_err("refused");
        assert_eq!(error.code(), "unusable_part", "{error}");
        assert_unchanged(&document);
    }
}

/// Thousands of styles taking the usual id and its numbered variants still leave the
/// new definition an id of its own.
#[test]
fn a_crowded_styles_part_still_gives_a_new_style_a_free_id() {
    let mut styles = String::from(
        r#"<w:style w:type="paragraph" w:styleId="Heading1"><w:name w:val="Custom"/></w:style>"#,
    );
    for number in 1..5_000 {
        styles.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="Heading1_{number}"><w:name w:val="Custom {number}"/></w:style>"#
        ));
    }
    let mut document =
        Document::open(fixture::with_body("<w:p/>", Some(&styles), "styles.xml")).expect("opens");
    document
        .set_paragraph_style(&parse("p1"), heading(1))
        .expect("sets");
    let main = part(&document.save().expect("saves"), "word/document.xml");
    assert!(
        main.contains(r#"<w:pStyle w:val="Heading1_5000"/>"#),
        "{main}"
    );
}

/// A refused edit leaves nothing behind: no edit is recorded and saving copies the
/// package as it was opened.
fn assert_unchanged(document: &Document) {
    assert!(!document.is_edited());
    assert_eq!(
        document.save().expect("saves"),
        document.package().save().expect("saves")
    );
}

/// What `after` holds that `before` does not, when it holds it just before the end tag of
/// `before`'s root and is otherwise the same.
fn inserted(before: &str, after: &str) -> String {
    let at = before.rfind("</").expect("the root's end tag");
    assert!(after.starts_with(&before[..at]), "the start is kept");
    assert!(after.ends_with(&before[at..]), "the end is kept");
    after[at..after.len() - (before.len() - at)].to_owned()
}

/// A part of a saved package as text.
fn part(docx: &[u8], name: &str) -> String {
    let bytes = compare::parts(docx).remove(name).expect("the part");
    String::from_utf8(bytes).expect("UTF-8")
}

fn parse(text: &str) -> Address {
    text.parse().expect("a valid address")
}
