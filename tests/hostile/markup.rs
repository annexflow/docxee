//! Markup that would make the scanner or the index do far more work than the size of the
//! part, or that an XML reader would read differently from docxee.

use std::fmt::Write;

use docxee::{Document, Limits, OpenError, XmlError};

use crate::archive::{Entry, docx_parts, zip};
use crate::{BUDGET, alone, bounded, document, open_bounded};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// A minimal DOCX with `xml` as its main part.
fn with_main(xml: &str) -> Vec<u8> {
    zip(&docx_parts(document(xml.as_bytes())))
}

/// An element is refused at the first attribute past the limit. Each attribute name is
/// checked against the ones before it, and with no limit a million attributes held a set
/// of names larger than the budget.
#[test]
fn an_element_with_too_many_attributes_is_refused() {
    let _alone = alone();
    let mut xml = format!(r#"<w:document xmlns:w="{W}"><w:body><w:p"#);
    for index in 0..1_000_000 {
        write!(xml, r#" a{index}="""#).expect("a string accepts writes");
    }
    xml.push_str("/></w:body></w:document>");
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let error = bounded(BUDGET, move || Document::open(bytes)).expect_err("refused");
    assert!(
        matches!(
            error,
            OpenError::Xml { ref name, error: XmlError::TooManyAttributes { limit, .. }, .. }
                if name == "word/document.xml" && limit == Limits::DEFAULT_MAX_ATTRIBUTES
        ),
        "{error:?}"
    );
}

/// A prefix is found in constant time however many declarations are in scope and however
/// many prefixes are in use. Searching the declarations in scope, and a cache of every
/// prefix in use, each made this document of four megabytes take minutes.
#[test]
fn prefix_lookups_do_not_grow_with_the_declarations_in_scope() {
    let _alone = alone();
    let (levels, prefixes) = (100, 500);
    let mut body = String::new();
    for level in 0..levels {
        body.push_str("<w:sdt");
        for index in 0..prefixes {
            write!(body, r#" xmlns:n{level}_{index}="urn:n:{level}:{index}""#)
                .expect("a string accepts writes");
        }
        body.push_str("><w:sdtContent>");
    }
    // Each paragraph declares a namespace, which changes the bindings in scope, and then
    // looks up `w`, declared outside all of them.
    for _ in 0..40_000 {
        body.push_str(r#"<w:p xmlns:a="urn:a"><w:r><w:t>x</w:t></w:r></w:p>"#);
    }
    // One paragraph uses every declared prefix once, with no declaration in between.
    body.push_str("<w:p>");
    for level in 0..levels {
        for index in 0..prefixes {
            write!(body, "<n{level}_{index}:x/>").expect("a string accepts writes");
        }
    }
    body.push_str("</w:p>");
    body.push_str(&"</w:sdtContent></w:sdt>".repeat(levels));
    let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let document = open_bounded(&with_main(&xml)).expect("opens");
    assert_eq!(document.text().matches('x').count(), 40_000);
}

/// docxee reads every part as UTF-8, so a part that declares another encoding would read
/// differently here and in a reader that follows the declaration.
#[test]
fn a_part_declaring_an_encoding_other_than_utf8_is_refused() {
    let _alone = alone();
    let xml = |encoding: &str| {
        format!(
            r#"<?xml version="1.0" encoding="{encoding}"?><w:document xmlns:w="{W}"><w:body/></w:document>"#
        )
    };
    for encoding in ["ISO-8859-1", "windows-1251", "UTF-16"] {
        let error = open_bounded(&with_main(&xml(encoding))).expect_err(encoding);
        assert!(
            matches!(error, OpenError::Xml { ref name, error: XmlError::NotUtf8, .. } if name == "word/document.xml"),
            "{encoding}: {error:?}"
        );
    }
    for encoding in ["UTF-8", "utf-8"] {
        open_bounded(&with_main(&xml(encoding))).unwrap_or_else(|error| panic!("{error}"));
    }
}

/// One byte order mark is skipped and counted; the XML reader would drop a second one
/// without counting it, and every byte offset into the part, where edits are spliced in,
/// would be off by three.
#[test]
fn a_part_starting_with_two_byte_order_marks_is_refused() {
    let _alone = alone();
    let root = format!(r#"<w:document xmlns:w="{W}"><w:body/></w:document>"#);
    open_bounded(&with_main(&format!("\u{feff}{root}"))).expect("one mark is fine");
    let error = open_bounded(&with_main(&format!("\u{feff}\u{feff}{root}"))).expect_err("refused");
    assert!(
        matches!(error, OpenError::Xml { ref name, error: XmlError::Malformed { .. }, .. } if name == "word/document.xml"),
        "{error:?}"
    );
}

/// A tree parser refuses text outside the root element, so a part with some cannot be
/// opened by the reader the edited document is for.
#[test]
fn text_outside_the_root_element_is_refused() {
    let _alone = alone();
    let root = format!(r#"<w:document xmlns:w="{W}"><w:body/></w:document>"#);
    let cases = [
        format!("before{root}"),
        format!("{root}after"),
        format!("{root}<![CDATA[after]]>"),
        format!("{root}&amp;"),
    ];
    for xml in cases {
        let error = open_bounded(&with_main(&xml)).expect_err(&xml);
        assert!(
            matches!(
                error,
                OpenError::Xml {
                    error: XmlError::Malformed { .. },
                    ..
                }
            ),
            "{xml}: {error:?}"
        );
    }
    open_bounded(&with_main(&format!("\n{root}\n"))).expect("whitespace is fine");
}

/// Whether text is a field's code is kept as a count of the open fields in their code, so
/// it costs the same however many fields are open, while opening and while editing a
/// paragraph that starts inside them. Searching every open field for each child of a run
/// made this part of 5 MB take a quarter of a minute to open in a debug build, and 200,000
/// fields before a million empty texts, 22 MB, half a minute in a release build.
#[test]
fn text_after_many_open_fields_is_read_in_linear_time() {
    let _alone = alone();
    let mut xml = format!(r#"<w:document xmlns:w="{W}"><w:body><w:p>"#);
    for _ in 0..60_000 {
        xml.push_str(
            r#"<w:r><w:fldChar w:fldCharType="begin"/><w:fldChar w:fldCharType="separate"/></w:r>"#,
        );
    }
    xml.push_str("</w:p><w:p><w:r>");
    xml.push_str(&"<w:t/>".repeat(100_000));
    xml.push_str("<w:t>shown</w:t></w:r></w:p></w:body></w:document>");
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let mut document = bounded(BUDGET, move || Document::open(bytes)).expect("opens");
    let second = "p2".parse().expect("an address");
    bounded(BUDGET, || document.replace_text(&second, "shown", "seen")).expect("replaces");
    assert_eq!(document.text(), "\nseen");
}

/// The fields open where each paragraph starts are stored as a tree, a node per field
/// character, rather than copied for each paragraph: 60,000 paragraphs that each open a
/// field, a part of 5 MB, held gigabytes of copies. The last paragraph, inside all of their
/// results, shows and can be edited.
#[test]
fn fields_open_across_many_paragraphs_are_stored_once() {
    let _alone = alone();
    let mut body = r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/><w:fldChar w:fldCharType="separate"/></w:r></w:p>"#
        .repeat(60_000);
    body.push_str("<w:p><w:r><w:t>shown</w:t></w:r></w:p>");
    let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let mut document = open_bounded(&with_main(&xml)).expect("opens");
    let last = "p60001".parse().expect("an address");
    bounded(BUDGET, || document.replace_text(&last, "shown", "seen")).expect("replaces");
    assert_eq!(document.block_text(&last).as_deref(), Some("seen"));
    assert!(!document.has_hidden_text());
}
