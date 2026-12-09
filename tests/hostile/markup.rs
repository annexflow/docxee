//! Markup that would make the scanner or the index do far more work than the size of the
//! part, or that an XML reader would read differently from docxee.

use std::fmt::Write;
use std::io;

use docxee::{Address, Document, EditError, Limits, OpenError, Picture, XmlError, extract_text};

use crate::archive::{Entry, docx_parts, zip};
use crate::{BUDGET, alone, bounded, document, open_bounded};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const XML: &str = "http://www.w3.org/XML/1998/namespace";
const CONTENT_TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const STYLES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const HEADER: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";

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

/// Namespaces in XML forbids two attributes of one element with one namespace and local
/// name, under one prefix or two: `w:val` and `v:val`, with `v` bound to the
/// WordprocessingML namespace too, are one attribute written twice. Readers disagree on
/// which value counts: docxee read the first, so `<w:vanish w:val="0" v:val="1"/>` showed
/// it text that a reader taking the last value hides. Every part that opening reads
/// refuses such an element as malformed, wherever its prefixes are declared, and the
/// message names both attributes.
#[test]
fn an_attribute_repeated_under_another_prefix_is_refused() {
    let _alone = alone();
    let main =
        |body: &str| format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let relationships = |kind: &str, target: &str, attributes: &str| {
        format!(
            concat!(
                r#"<Relationships xmlns="{RELATIONSHIPS}"><Relationship Id="rId1" Type="{kind}" "#,
                r#"Target="{target}"{attributes}/></Relationships>"#
            ),
            RELATIONSHIPS = RELATIONSHIPS,
            kind = kind,
            target = target,
            attributes = attributes,
        )
    };
    // The package is honest but for `part`, which holds `xml`.
    let package = |part: &str, xml: &str| {
        let mut entries = docx_parts(document(main("<w:p/>").as_bytes()));
        let styles_relationship = relationships(STYLES, "styles.xml", "");
        entries.push(Entry::stored(
            "word/_rels/document.xml.rels",
            styles_relationship.as_bytes(),
        ));
        let styles = format!(r#"<w:styles xmlns:w="{W}"/>"#);
        entries.push(Entry::stored("word/styles.xml", styles.as_bytes()));
        let entry = entries
            .iter_mut()
            .find(|entry| entry.name == part)
            .expect("a part of the package");
        *entry = Entry::stored(part, xml.as_bytes());
        zip(&entries)
    };
    let repeated = r#" xmlns:a="urn:z" xmlns:b="urn:z" a:mode="1" b:mode="2""#;
    let cases = [
        (
            "word/document.xml",
            main(&format!(
                r#"<w:p xmlns:v="{W}"><w:pPr><w:pStyle w:val="Normal" v:val="Secret"/></w:pPr></w:p>"#
            )),
            ["w:val", "v:val"],
        ),
        (
            // Declared on the element itself, after the attributes that use it.
            "word/document.xml",
            main(&format!(
                r#"<w:p><w:r><w:rPr><w:vanish w:val="0" v:val="1" xmlns:v="{W}"/></w:rPr><w:t>x</w:t></w:r></w:p>"#
            )),
            ["w:val", "v:val"],
        ),
        (
            // `xml` is bound by definition, and a second prefix for its namespace repeats
            // `xml:space`.
            "word/document.xml",
            main(&format!(
                r#"<w:p><w:r><w:t xmlns:v="{XML}" xml:space="preserve" v:space="default"> x </w:t></w:r></w:p>"#
            )),
            ["xml:space", "v:space"],
        ),
        (
            "word/styles.xml",
            format!(
                r#"<w:styles xmlns:w="{W}" xmlns:v="{W}"><w:style w:type="paragraph" v:type="character" w:styleId="S"/></w:styles>"#
            ),
            ["w:type", "v:type"],
        ),
        (
            "word/_rels/document.xml.rels",
            relationships(STYLES, "styles.xml", repeated),
            ["a:mode", "b:mode"],
        ),
        (
            "_rels/.rels",
            relationships(OFFICE_DOCUMENT, "word/document.xml", repeated),
            ["a:mode", "b:mode"],
        ),
    ];
    open_bounded(&package("word/document.xml", &main("<w:p/>"))).expect("an honest package opens");
    for (part, xml, [first, second]) in cases {
        let error = open_bounded(&package(part, &xml))
            .map(drop)
            .expect_err(&xml);
        let OpenError::Xml {
            ref name,
            error: XmlError::Malformed { ref message, .. },
            ..
        } = error
        else {
            panic!("{xml}: {error:?}");
        };
        assert_eq!(name, part, "{xml}");
        assert_eq!(error.code(), "xml_malformed", "{xml}");
        assert!(
            message.contains(&format!("attribute {first} is repeated as {second}")),
            "{xml}: {message}"
        );
    }
}

/// A part that only an edit reads is checked as opening checks one. Inserting a picture
/// reads the content types and, for their drawing ids, the headers the main part names;
/// when one of them repeats an attribute under another prefix, the insertion is refused
/// with the part and both attributes named, and the document stays as it was.
#[test]
fn an_edit_refuses_a_part_it_reads_that_repeats_an_attribute_under_another_prefix() {
    let _alone = alone();
    let repeated = r#" xmlns:a="urn:z" xmlns:b="urn:z" a:mode="1" b:mode="2""#;
    let types = |attributes: &str| {
        format!(
            r#"<Types xmlns="{CONTENT_TYPES}"><Default Extension="xml" ContentType="application/xml"{attributes}/></Types>"#
        )
    };
    let header = |attributes: &str| format!(r#"<w:hdr xmlns:w="{W}"><w:p{attributes}/></w:hdr>"#);
    let package = |types: &str, header: &str| {
        let main = format!(
            r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>Seal</w:t></w:r></w:p></w:body></w:document>"#
        );
        let relationships = format!(
            r#"<Relationships xmlns="{RELATIONSHIPS}"><Relationship Id="rId1" Type="{HEADER}" Target="header1.xml"/></Relationships>"#
        );
        let mut entries = docx_parts(document(main.as_bytes()));
        let entry = entries
            .iter_mut()
            .find(|entry| entry.name == "[Content_Types].xml")
            .expect("a content types part");
        *entry = Entry::stored("[Content_Types].xml", types.as_bytes());
        entries.push(Entry::stored(
            "word/_rels/document.xml.rels",
            relationships.as_bytes(),
        ));
        entries.push(Entry::stored("word/header1.xml", header.as_bytes()));
        zip(&entries)
    };
    let picture = Picture::new(b"GIF89a\x01\x00\x01\x00".to_vec());
    let p1: Address = "p1".parse().expect("an address");
    let insert = |bytes: Vec<u8>| {
        let mut document = open_bounded(&bytes).expect("opens");
        let result = bounded(BUDGET, || document.insert_picture(&p1, "Seal", &picture));
        (document, result)
    };

    let (_, honest) = insert(package(&types(""), &header("")));
    honest.expect("an honest package takes the picture");
    for (part, bytes) in [
        (
            "[Content_Types].xml",
            package(&types(repeated), &header("")),
        ),
        ("word/header1.xml", package(&types(""), &header(repeated))),
    ] {
        let (document, result) = insert(bytes);
        let error = result.expect_err(part);
        let EditError::UnusablePart {
            ref name,
            ref message,
            ..
        } = error
        else {
            panic!("{part}: {error:?}");
        };
        assert_eq!(name, part);
        assert!(
            message.contains("attribute a:mode is repeated as b:mode"),
            "{part}: {message}"
        );
        assert!(!document.is_edited(), "{part}");
    }
}

/// A paragraph, table, content control, row or cell inside a tracked change between
/// blocks, rows or cells is refused when the document opens and when its text is
/// extracted. The schema lets such a change hold runs only, but Word for the web shows a
/// paragraph inside a `w:ins` of the body as inserted, and docxee left it out of the text
/// and the outline: the person saw a paragraph the program did not. Runs alone in such a
/// change still open, as before.
#[test]
fn blocks_inside_a_change_between_blocks_are_refused() {
    let _alone = alone();
    let paragraph = "<w:p><w:r><w:t>unseen</w:t></w:r></w:p>";
    let cell = format!("<w:tc>{paragraph}</w:tc>");
    let row = format!("<w:tr>{cell}</w:tr>");
    let table = format!("<w:tbl>{row}</w:tbl>");
    let control = format!("<w:sdt><w:sdtContent>{paragraph}</w:sdtContent></w:sdt>");
    let custom = format!(r#"<w:customXml w:element="x">{paragraph}</w:customXml>"#);
    for change in ["ins", "del", "moveFrom", "moveTo"] {
        let wrap =
            |inner: &str| format!(r#"<w:{change} w:id="90" w:author="Test">{inner}</w:{change}>"#);
        for (body, element) in [
            (format!("{}<w:p/>", wrap(paragraph)), "w:p"),
            (format!("{}<w:p/>", wrap(&table)), "w:tbl"),
            (format!("{}<w:p/>", wrap(&control)), "w:sdt"),
            (format!("{}<w:p/>", wrap(&custom)), "w:p"),
            (format!("<w:tbl>{}</w:tbl><w:p/>", wrap(&row)), "w:tr"),
            (
                format!("<w:tbl><w:tr>{}</w:tr></w:tbl><w:p/>", wrap(&cell)),
                "w:tc",
            ),
            (
                format!(
                    "<w:tbl><w:tr><w:tc>{}<w:p/></w:tc></w:tr></w:tbl><w:p/>",
                    wrap(paragraph)
                ),
                "w:p",
            ),
        ] {
            let bytes = with_main(&format!(
                r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#
            ));
            let error = Document::open(bytes.clone()).expect_err("refused");
            assert!(
                matches!(
                    &error,
                    OpenError::BlockInsideChange { name, element: found, .. }
                        if name == "word/document.xml" && found == element
                ),
                "{body}: {error:?}"
            );
            assert_eq!(error.code(), "block_inside_change", "{body}");
            let error = extract_text(&bytes, &Limits::default(), io::sink()).expect_err("refused");
            assert_eq!(error.code(), "block_inside_change", "{body}");
        }
    }
    let bytes = with_main(&format!(
        r#"<w:document xmlns:w="{W}"><w:body><w:ins w:id="90" w:author="Test"><w:r><w:t>run</w:t></w:r></w:ins><w:p><w:r><w:t>text</w:t></w:r></w:p></w:body></w:document>"#
    ));
    let mut text = Vec::new();
    extract_text(&bytes, &Limits::default(), &mut text).expect("extracts");
    assert_eq!(text, b"text");
    let document = Document::open(bytes).expect("opens");
    assert_eq!(document.text(), "text");
}
