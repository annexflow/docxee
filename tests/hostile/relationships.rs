//! Relationships that a reader could follow to another part than docxee does: decoy
//! types, a second relationship of a kind there is one of, and targets that name no part.

use docxee::OpenError;

use crate::archive::{Entry, zip};
use crate::{alone, open_bounded};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const STRICT_OFFICE_DOCUMENT: &str =
    "http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument";
const STYLES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";
const STRICT_STYLES: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/styles";
const SETTINGS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings";
const STRICT_SETTINGS: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships/settings";
/// The text of `word/document.xml` with its styles: the hidden paragraph is an empty line.
const SHOWN: &str = "\nshown";

/// A package whose relationships are `package` and, for the main part, `main`, each a list
/// of `(type, target)`. `word/document.xml` has a paragraph in the hiding style `Hidden`
/// and one reading "shown"; `word/styles.xml` defines that style, `word/plain.xml` defines
/// none, and `word/decoy.xml` is a second document reading "decoy".
fn package(package: &[(&str, &str)], main: &[(&str, &str)]) -> Vec<u8> {
    let relationships = |list: &[(&str, &str)]| {
        let mut xml = String::from(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
        );
        for (index, (kind, target)) in list.iter().enumerate() {
            xml.push_str(&format!(
                r#"<Relationship Id="rId{index}" Type="{kind}" Target="{target}"/>"#
            ));
        }
        xml + "</Relationships>"
    };
    let document =
        |body: &str| format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let shown = document(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Hidden"/></w:pPr><w:r><w:t>secret</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t>shown</w:t></w:r></w:p>"#
    ));
    let decoy = document(r#"<w:p><w:r><w:t>decoy</w:t></w:r></w:p>"#);
    let styles = format!(
        r#"<w:styles xmlns:w="{W}"><w:style w:type="paragraph" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style></w:styles>"#
    );
    let plain = format!(r#"<w:styles xmlns:w="{W}"/>"#);
    zip(&[
        Entry::stored(
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        ),
        Entry::stored("_rels/.rels", relationships(package).as_bytes()),
        Entry::stored("word/document.xml", shown.as_bytes()),
        Entry::stored(
            "word/_rels/document.xml.rels",
            relationships(main).as_bytes(),
        ),
        Entry::stored("word/styles.xml", styles.as_bytes()),
        Entry::stored("word/plain.xml", plain.as_bytes()),
        Entry::stored("word/decoy.xml", decoy.as_bytes()),
    ])
}

/// A type only ending like a known one names some other relationship, which Word ignores.
/// Matching on the ending made docxee read the decoy document, and the decoy styles that
/// hide nothing.
#[test]
fn relationship_types_are_compared_whole() {
    let _alone = alone();
    let bytes = package(
        &[
            ("urn:decoy/officeDocument", "word/decoy.xml"),
            (OFFICE_DOCUMENT, "word/document.xml"),
        ],
        &[("urn:decoy/styles", "plain.xml"), (STYLES, "styles.xml")],
    );
    let document = open_bounded(&bytes).expect("opens");
    assert_eq!(document.text(), SHOWN);

    let strict = package(
        &[(STRICT_OFFICE_DOCUMENT, "word/document.xml")],
        &[(STRICT_STYLES, "styles.xml")],
    );
    let document = open_bounded(&strict).expect("strict conformance opens");
    assert_eq!(document.text(), SHOWN);
}

/// A package has one main document and a main part one styles part and one settings part;
/// with two, readers could each pick a different one.
#[test]
fn a_second_relationship_of_a_unique_kind_is_refused() {
    let _alone = alone();
    let main = [(STYLES, "styles.xml")];
    let cases = [
        (
            package(
                &[
                    (OFFICE_DOCUMENT, "word/document.xml"),
                    (OFFICE_DOCUMENT, "word/decoy.xml"),
                ],
                &main,
            ),
            "_rels/.rels",
            "officeDocument",
        ),
        (
            package(
                &[(OFFICE_DOCUMENT, "word/document.xml")],
                &[(STYLES, "styles.xml"), (STRICT_STYLES, "plain.xml")],
            ),
            "word/_rels/document.xml.rels",
            "styles",
        ),
        (
            package(
                &[(OFFICE_DOCUMENT, "word/document.xml")],
                &[
                    (STYLES, "styles.xml"),
                    (SETTINGS, "plain.xml"),
                    (STRICT_SETTINGS, "decoy.xml"),
                ],
            ),
            "word/_rels/document.xml.rels",
            "settings",
        ),
    ];
    for (bytes, expected_part, expected_kind) in cases {
        let error = open_bounded(&bytes).expect_err(expected_kind);
        assert!(
            matches!(error, OpenError::AmbiguousRelationship { ref part, ref kind, .. }
                if part == expected_part && kind == expected_kind),
            "{error:?}"
        );
    }
}

/// A target names a part only if each of its segments does: an escaped separator, an empty
/// segment, or `..` above the package root leaves it naming none, and the document is
/// refused rather than read from a part some reader would not find.
#[test]
fn targets_that_name_no_part_are_refused() {
    let _alone = alone();
    let main = [(STYLES, "styles.xml")];
    for target in [
        "word%2Fdocument.xml",
        "word//document.xml",
        "word/document.xml/",
        "../word/document.xml",
    ] {
        let error = open_bounded(&package(&[(OFFICE_DOCUMENT, target)], &main)).expect_err(target);
        assert!(
            matches!(error, OpenError::MissingPart { ref name, .. } if name == target),
            "{target}: {error:?}"
        );
    }
    for target in ["..%2Fstyles.xml", "../../styles.xml", "styles.xml/"] {
        let bytes = package(
            &[(OFFICE_DOCUMENT, "word/document.xml")],
            &[(STYLES, target)],
        );
        let error = open_bounded(&bytes).expect_err(target);
        assert!(
            matches!(error, OpenError::MissingPart { ref name, .. } if name == target),
            "{target}: {error:?}"
        );
    }
}
