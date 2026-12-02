//! Markup that would make the scanner do far more work than the size of the part, or that
//! an XML reader would read differently from docxee.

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
