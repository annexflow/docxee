//! Hidden text through every route Word hides it by, and the tricks that must not reveal
//! it.

use docxee::{Address, Document, OpenError};

use crate::fixture;

/// Styles the cases below use: a hiding character style, a hiding paragraph style, a
/// hiding table style and one that hides only its header row.
const STYLES: &str = concat!(
    r#"<w:style w:type="character" w:styleId="H"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="paragraph" w:styleId="PH"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="table" w:styleId="TH"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    r#"<w:style w:type="table" w:styleId="THeader"><w:tblStylePr w:type="firstRow"><w:rPr><w:vanish/></w:rPr></w:tblStylePr></w:style>"#
);

fn open(body: &str, styles: &str) -> Document {
    Document::open(fixture::with_body(body, Some(styles), "styles.xml")).expect("opens")
}

/// The text of the first paragraph, whether it has hidden text, and whether an edit of its
/// whole text is not refused as malformed — the sign that both readers agree.
fn read(document: &mut Document, address: &str) -> (String, bool, bool) {
    let address: Address = address.parse().expect("an address");
    let block = document
        .blocks()
        .find(|block| block.address() == &address)
        .expect("the block exists");
    let (text, hidden) = (block.text().into_owned(), block.has_hidden_text());
    let agrees = match text.is_empty() {
        true => true,
        false => !matches!(
            document.replace_text(&address, &text, &text),
            Err(error) if error.code() == "malformed_block"
        ),
    };
    (text, hidden, agrees)
}

#[test]
fn attributes_count_by_namespace_not_by_local_name() {
    let cases = [
        r#"<w:p><w:r><w:t xml:space="preserve">vis </w:t></w:r><w:r><w:rPr><w:vanish xmlns:val="0"/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">vis </w:t></w:r><w:r><w:rPr><w:vanish x:val="0"/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">vis </w:t></w:r><w:r><w:rPr><w:rStyle xmlns:val="urn:q" w:val="H"/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
    ];
    for body in cases {
        let mut document = open(body, STYLES);
        assert_eq!(
            read(&mut document, "p1"),
            ("vis ".to_owned(), true, true),
            "{body}"
        );
    }
    let mut document = open(
        r#"<w:p><w:pPr><w:pStyle xmlns:val="urn:q" w:val="PH"/></w:pPr><w:r><w:t>SECRET</w:t></w:r></w:p>"#,
        STYLES,
    );
    assert_eq!(read(&mut document, "p1"), (String::new(), true, true));
    let mut document = open(
        r#"<w:p><w:r><w:rPr><w:rStyle w:val="H2"/></w:rPr><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:style xmlns:type="urn:q" w:type="character" w:styleId="H2"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    );
    assert_eq!(read(&mut document, "p1"), (String::new(), true, true));
}

#[test]
fn both_readers_agree_on_markup_out_of_place() {
    let cases = [
        // A run nested in a property element is not part of the text.
        (
            r#"<w:p><w:r><w:rPr><w:vanish><w:r><w:t>GHOST</w:t></w:r></w:vanish></w:rPr><w:t>SECRET</w:t></w:r><w:r><w:t>shown</w:t></w:r></w:p>"#,
            "shown",
            true,
        ),
        (
            r#"<w:p><w:pPr><w:pStyle w:val="x"><w:r><w:t>GHOST</w:t></w:r></w:pStyle></w:pPr><w:r><w:t>real</w:t></w:r></w:p>"#,
            "real",
            false,
        ),
        // An empty run nested in a hidden run leaves the outer run hidden.
        (
            r#"<w:p><w:r><w:rPr><w:vanish/></w:rPr><w:r/><w:t>SECRET</w:t></w:r><w:r><w:t>shown</w:t></w:r></w:p>"#,
            "shown",
            true,
        ),
        // Properties count only where the schema puts them, first in their element.
        (
            r#"<w:p><w:r><w:t>after</w:t><w:rPr><w:vanish/></w:rPr></w:r></w:p>"#,
            "after",
            false,
        ),
        (
            r#"<w:p><w:r><w:t>before</w:t></w:r><w:pPr><w:pStyle w:val="PH"/></w:pPr></w:p>"#,
            "before",
            false,
        ),
        // `w:specVanish` hides whatever `w:vanish` says.
        (
            r#"<w:p><w:r><w:rPr><w:specVanish/><w:vanish w:val="0"/></w:rPr><w:t>SECRET</w:t></w:r><w:r><w:t>shown</w:t></w:r></w:p>"#,
            "shown",
            true,
        ),
    ];
    for (body, text, hidden) in cases {
        let mut document = open(body, STYLES);
        assert_eq!(
            read(&mut document, "p1"),
            (text.to_owned(), hidden, true),
            "{body}"
        );
    }
}

#[test]
fn styles_hide_as_word_resolves_them() {
    // A style without a type is a paragraph style.
    let mut document = open(
        r#"<w:p><w:pPr><w:pStyle w:val="Untyped"/></w:pPr><w:r><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:style w:styleId="Untyped"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    );
    assert_eq!(read(&mut document, "p1"), (String::new(), true, true));
    // A paragraph naming a style that does not exist has the default paragraph style.
    let mut document = open(
        r#"<w:p><w:pPr><w:pStyle w:val="Nope"/></w:pPr><w:r><w:t>SECRET</w:t></w:r></w:p>"#,
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    );
    assert_eq!(read(&mut document, "p1"), (String::new(), true, true));
    // A table style hides the text of its cells; a conditional part errs toward hiding.
    for style in ["TH", "THeader"] {
        let body = format!(
            r#"<w:tbl><w:tblPr><w:tblStyle w:val="{style}"/></w:tblPr><w:tr><w:tc><w:p><w:r><w:t>SECRET</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>outside</w:t></w:r></w:p>"#
        );
        let mut document = open(&body, STYLES);
        assert_eq!(
            read(&mut document, "t1.r1.c1.p1"),
            (String::new(), true, true),
            "{style}"
        );
        assert_eq!(
            read(&mut document, "p1"),
            ("outside".to_owned(), false, true),
            "{style}"
        );
    }
}

#[test]
fn the_styles_part_is_found_as_a_reader_of_relationships_finds_it() {
    let body = r#"<w:p><w:pPr><w:pStyle w:val="PH"/></w:pPr><w:r><w:t>SECRET</w:t></w:r></w:p>"#;
    for target in [
        "styles%2Exml",
        "styles.xml#part",
        "./styles.xml",
        "/word/styles.xml",
    ] {
        let document =
            Document::open(fixture::with_body(body, Some(STYLES), target)).expect("opens");
        assert!(!document.text().contains("SECRET"), "{target}");
    }
    let error = Document::open(fixture::with_body(body, Some(STYLES), "missing.xml"))
        .expect_err("a named styles part that is missing refuses the document");
    assert!(
        matches!(error, OpenError::MissingPart { ref name } if name == "word/missing.xml"),
        "{error:?}"
    );
}
