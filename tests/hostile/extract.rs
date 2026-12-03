//! Text extraction under the allocation cap: a package that opening refuses is refused
//! with the same error, the text of one it accepts is written in memory that does not
//! grow with the length of the document, its tables included, and no markup writes more
//! than a few times its length.

use std::fmt::Write as _;
use std::io::{self, Write};

use docxee::{Document, ExtractError, Extracted, Limits, extract_text};

use crate::archive::{Ending, Entry, docx_parts, mebibytes_to_bytes, zip, zip_with};
use crate::{BUDGET, alone, bounded, document};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const RELATIONSHIPS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const OFFICE_DOCUMENT: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument";
const STYLES: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles";

/// What extracting the text of the documents below may allocate, however long they are:
/// the archive's directory, the read buffers, the decompressor, the paragraph and the XML
/// event being read, and a byte for each complex field open at once. Their styles and
/// relationships are small; those cost extraction what they cost opening. It fits in a
/// quarter of a mebibyte and not in an eighth; holding the main part, an index of it or
/// a row of a table would take more than this.
const PASS_BUDGET: usize = 512 << 10;

/// A writer that counts what it is given, keeps none of it, and fails past `room` bytes.
struct Count {
    bytes: usize,
    room: usize,
}

impl Count {
    fn with_room(room: usize) -> Self {
        Self { bytes: 0, room }
    }
}

impl Write for Count {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.bytes += bytes.len();
        if self.bytes > self.room {
            return Err(io::Error::new(io::ErrorKind::StorageFull, "past the room"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// Extracts the text of `bytes` within [`PASS_BUDGET`] and the deadline, and returns its
/// length.
fn extract_counted(bytes: &[u8]) -> Result<(usize, Extracted), ExtractError> {
    let mut count = Count::with_room(usize::MAX);
    let extracted = bounded(PASS_BUDGET, || {
        extract_text(bytes, &Limits::default(), &mut count)
    })?;
    Ok((count.bytes, extracted))
}

/// A DOCX whose main part has `body` in its body, deflated as Word writes it.
fn deflated_docx(body: &str) -> Vec<u8> {
    let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )))
}

/// Extraction opens the package as opening a document does, so every package below is
/// refused with the error opening gives, before the work the check guards: bombs and
/// lying headers are never decompressed past their declared size, and a part that ends
/// short of its declared size or does not match its checksum is refused even after its
/// text was written.
#[test]
fn what_opening_refuses_extraction_refuses_with_the_same_error() {
    let _alone = alone();
    let main = |xml: &str| zip(&docx_parts(document(xml.as_bytes())));
    let honest = format!(
        r#"<w:document xmlns:w="{W}"><w:body><w:p><w:r><w:t>text</w:t></w:r></w:p></w:body></w:document>"#
    );
    let mut deep = format!(r#"<w:document xmlns:w="{W}"><w:body><w:p>"#);
    deep.push_str(&"<w:sdt><w:sdtContent>".repeat(10_000));
    let mut dtd = String::from(r#"<?xml version="1.0"?><!DOCTYPE w:document [<!ENTITY e "x">]>"#);
    dtd.push_str(&honest);
    let mut too_many = docx_parts(document(honest.as_bytes()));
    too_many.extend((0..5000).map(|index| Entry::stored(&format!("item{index}.xml"), b"")));
    let mut repeated = docx_parts(document(honest.as_bytes()));
    repeated.push(Entry::stored("Word/Document.xml", honest.as_bytes()));
    let mut heavy = docx_parts(document(honest.as_bytes()));
    heavy.extend(
        (0..5).map(|index| Entry::zeros(&format!("media/{index}.bin"), 60, mebibytes_to_bytes(60))),
    );
    let whole = main(&honest);
    let relationships =
        |list: &str| format!(r#"<Relationships xmlns="{RELATIONSHIPS}">{list}</Relationships>"#);
    let main_relationships = |targets: &[&str]| {
        let mut entries = docx_parts(document(honest.as_bytes()));
        let list: String = targets
            .iter()
            .enumerate()
            .map(|(index, target)| {
                format!(
                    r#"<Relationship Id="rId{index}" Type="{OFFICE_DOCUMENT}" Target="{target}"/>"#
                )
            })
            .collect();
        entries[1] = Entry::stored("_rels/.rels", relationships(&list).as_bytes());
        entries.push(Entry::stored("word/other.xml", honest.as_bytes()));
        zip(&entries)
    };
    let styles = |xml: &str| {
        let mut entries = docx_parts(document(honest.as_bytes()));
        let list = format!(r#"<Relationship Id="rId1" Type="{STYLES}" Target="styles.xml"/>"#);
        entries.push(Entry::stored(
            "word/_rels/document.xml.rels",
            relationships(&list).as_bytes(),
        ));
        entries.push(Entry::stored("word/styles.xml", xml.as_bytes()));
        zip(&entries)
    };
    let cases: Vec<(&str, Vec<u8>)> = vec![
        (
            "a main part declaring 512 MiB",
            zip(&docx_parts(Entry::zeros(
                "word/document.xml",
                512,
                mebibytes_to_bytes(512),
            ))),
        ),
        (
            "a main part inflating past its declared size",
            zip(&docx_parts(Entry::zeros("word/document.xml", 512, 1024))),
        ),
        ("parts declaring too much together", zip(&heavy)),
        ("too many entries", zip(&too_many)),
        ("a name repeated in another case", zip(&repeated)),
        (
            "records past the declared count",
            zip_with(
                &docx_parts(document(honest.as_bytes())),
                &Ending {
                    declared: Some(2),
                    ..Ending::default()
                },
            ),
        ),
        ("a truncated archive", whole[..whole.len() / 2].to_vec()),
        (
            "a main part shorter than it declares",
            zip(&docx_parts(
                Entry::deflated("word/document.xml", honest.as_bytes()).with_data_short_by(1),
            )),
        ),
        (
            "a main part with a wrong checksum",
            zip(&docx_parts(
                Entry::deflated("word/document.xml", honest.as_bytes()).with_wrong_crc(),
            )),
        ),
        ("no main document", main_relationships(&[])),
        (
            "two main documents",
            main_relationships(&["word/document.xml", "word/other.xml"]),
        ),
        (
            "a document type declaration in the styles",
            styles(&format!(
                r#"<?xml version="1.0"?><!DOCTYPE w:styles [<!ENTITY e "x">]><w:styles xmlns:w="{W}"/>"#
            )),
        ),
        (
            "malformed styles",
            styles(&format!(r#"<w:styles xmlns:w="{W}"><w:style>"#)),
        ),
        (
            "a main part declaring UTF-16",
            main(&format!(
                r#"<?xml version="1.0" encoding="UTF-16"?>{honest}"#
            )),
        ),
        (
            "a second byte order mark",
            main(&format!("\u{feff}\u{feff}{honest}")),
        ),
        ("deep nesting", main(&deep)),
        ("a document type declaration", main(&dtd)),
        ("text after the root", main(&format!("{honest}text"))),
        (
            "a second root",
            main(&format!(r#"{honest}<w:document xmlns:w="{W}"/>"#)),
        ),
        (
            "a root in another namespace",
            main(r#"<document xmlns="urn:x"><body/></document>"#),
        ),
        (
            "no body",
            main(&format!(r#"<w:document xmlns:w="{W}"><w:p/></w:document>"#)),
        ),
        (
            "an undeclared prefix",
            main(&format!(
                r#"<w:document xmlns:w="{W}"><w:body><x:p/></w:body></w:document>"#
            )),
        ),
        (
            "an attribute repeated under another prefix",
            main(&format!(
                r#"<w:document xmlns:w="{W}" xmlns:v="{W}"><w:body><w:p><w:r><w:rPr><w:vanish w:val="0" v:val="1"/></w:rPr></w:r></w:p></w:body></w:document>"#
            )),
        ),
    ];
    for (case, bytes) in cases {
        let opened = bounded(BUDGET, || Document::open(bytes.as_slice()))
            .map(drop)
            .expect_err(case);
        let error = bounded(PASS_BUDGET, || {
            extract_text(&bytes, &Limits::default(), io::sink())
        })
        .expect_err(case);
        assert!(matches!(error, ExtractError::Open(_)), "{case}: {error:?}");
        assert_eq!(error.code(), opened.code(), "{case}");
        assert_eq!(error.to_string(), opened.to_string(), "{case}");
    }
}

/// Neither the main part, nor an index of it, nor the text is held: a document of ten
/// thousand paragraphs and two hundred tables, its main part over three mebibytes, is
/// written out within half a mebibyte, all of it.
#[test]
fn a_large_document_is_written_without_holding_it() {
    let _alone = alone();
    let mut body = String::new();
    for index in 0..10_000 {
        if index % 50 == 49 {
            body.push_str("<w:tbl>");
            for row in 0..5 {
                body.push_str("<w:tr>");
                for column in 0..3 {
                    write!(
                        body,
                        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>cell {index}.{row}.{column}</w:t></w:r></w:p></w:tc>"#
                    )
                    .expect("a string accepts writes");
                }
                body.push_str("</w:tr>");
            }
            body.push_str("</w:tbl>");
        }
        write!(
            body,
            concat!(
                r#"<w:p w:rsidR="00A10001"><w:pPr><w:jc w:val="both"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/></w:rPr>"#,
                r#"<w:t xml:space="preserve">Clause {index}. The supplier shall deliver </w:t></w:r>"#,
                r#"<w:r><w:rPr><w:b/><w:sz w:val="22"/></w:rPr><w:t>within thirty days.</w:t></w:r></w:p>"#
            ),
            index = index
        )
        .expect("a string accepts writes");
    }
    assert!(body.len() > 6 * PASS_BUDGET);
    let bytes = deflated_docx(&body);
    drop(body);
    let (written, _) = extract_counted(&bytes).expect("extracts");
    let mut text = Vec::new();
    extract_text(&bytes, &Limits::default(), &mut text).expect("extracts");
    assert_eq!(written, text.len());
    let text = String::from_utf8(text).expect("UTF-8");
    assert!(text.starts_with("Clause 0. The supplier shall deliver within thirty days.\n"));
    assert!(text.contains("\n\n| cell 49.0.0 | cell 49.0.1 | cell 49.0.2 |\n|---|---|---|\n"));
    assert!(text.ends_with("\nClause 9999. The supplier shall deliver within thirty days."));
}

/// A row is written cell by cell as it is read, never held: a row of a hundred thousand
/// cells, longer than the budget, is written within it.
#[test]
fn a_row_of_a_hundred_thousand_cells_is_not_held() {
    let _alone = alone();
    let mut body = String::from("<w:tbl><w:tr>");
    let mut expected = 1;
    for index in 0..100_000 {
        write!(
            body,
            "<w:tc><w:p><w:r><w:t>cell {index}</w:t></w:r></w:p></w:tc>"
        )
        .expect("a string accepts writes");
        expected += format!(" cell {index} |").len();
    }
    body.push_str("</w:tr></w:tbl><w:p/>");
    assert!(expected > 2 * PASS_BUDGET);
    expected += "\n|".len() + "---|".len() * 100_000 + "\n\n".len();
    let (written, _) = extract_counted(&deflated_docx(&body)).expect("extracts");
    assert_eq!(written, expected);
}

/// A DOCX whose main part declares the WordprocessingML namespace as the default one, so
/// that its markup is as short as markup can be, with `body` in its body.
fn terse_docx(body: &str) -> Vec<u8> {
    let xml = format!(r#"<document xmlns="{W}" xmlns:w="{W}"><body>{body}</body></document>"#);
    zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )))
}

/// Every byte written is paid for by the markup behind it: a row writes at most 63 empty
/// cells, only before a cell or in a table's first row, and the first row is as wide as
/// its grid or itself, so no markup writes more than seven times its length. The cases are
/// the shortest markup for each way of writing empty cells, in the default namespace, and
/// text made only of line feeds. The writer refuses more than that, so that a missing cap
/// fails at once instead of writing billions of cells.
#[test]
fn no_markup_writes_more_than_seven_times_its_length() {
    let _alone = alone();
    let before = r#"<trPr><gridBefore w:val="63"/></trPr>"#;
    let cases: [(&str, String); 9] = [
        (
            "rows that only skip columns",
            r#"<tbl><tr><trPr><gridBefore w:val="63"/><gridAfter w:val="63"/></trPr></tr></tbl>"#
                .repeat(20_000),
        ),
        (
            "first rows that skip columns before a cell",
            format!("<tbl><tr>{before}<tc/></tr></tbl>").repeat(20_000),
        ),
        (
            "first rows that skip columns after their end",
            r#"<tbl><tr><trPr><gridAfter w:val="63"/></trPr></tr></tbl>"#.repeat(20_000),
        ),
        (
            "first rows of one wide cell",
            r#"<tbl><tr><tc><tcPr><gridSpan w:val="63"/></tcPr></tc></tr></tbl>"#.repeat(20_000),
        ),
        (
            "rows that skip columns before a cell",
            format!(
                "<tbl>{}</tbl>",
                format!("<tr>{before}<tc/></tr>").repeat(20_000)
            ),
        ),
        (
            "rows of wide cells",
            format!(
                "<tbl><tr>{}<tc/></tr></tbl>",
                r#"<tc><tcPr><gridSpan w:val="4294967295"/></tcPr></tc>"#.repeat(20_000)
            ),
        ),
        (
            "nested rows that skip columns",
            format!(
                "<tbl><tr><tc><tbl>{}</tbl><p/></tc></tr></tbl>",
                format!("<tr>{before}<tc/></tr>").repeat(20_000)
            ),
        ),
        (
            "grids of the widest tables",
            format!(
                "<tbl><tblGrid>{}</tblGrid><tr/></tbl>",
                "<gridCol/>".repeat(63)
            )
            .repeat(2_000),
        ),
        (
            "line feeds in a cell",
            format!(
                "<tbl><tr><tc><p><r><t>{}</t></r></p></tc></tr></tbl>",
                "\n".repeat(100_000)
            ),
        ),
    ];
    for (case, body) in cases {
        let mut count = Count::with_room(7 * body.len());
        let bytes = terse_docx(&body);
        bounded(PASS_BUDGET, || {
            extract_text(&bytes, &Limits::default(), &mut count)
        })
        .unwrap_or_else(|error| panic!("{case}: {error}"));
    }
}

/// Tables nested sixty-four deep are written into the cell of the outermost one, one line
/// of the cell per row, within the budget.
#[test]
fn tables_nested_sixty_four_deep_are_written_into_one_cell() {
    let _alone = alone();
    let depth = 64;
    let mut body = String::new();
    for level in 0..depth {
        write!(
            body,
            "<w:tbl><w:tr><w:tc><w:p><w:r><w:t>d{level}</w:t></w:r></w:p>"
        )
        .expect("a string accepts writes");
    }
    for level in (0..depth).rev() {
        if level < depth - 1 {
            body.push_str("<w:p/>");
        }
        body.push_str("</w:tc></w:tr></w:tbl>");
    }
    body.push_str("<w:p/>");
    let bytes = deflated_docx(&body);
    let (written, _) = extract_counted(&bytes).expect("extracts");
    let mut text = Vec::new();
    extract_text(&bytes, &Limits::default(), &mut text).expect("extracts");
    let lines: Vec<String> = (0..depth).map(|level| format!("d{level}")).collect();
    let expected = format!(
        "| {}{} |\n|---|\n\n",
        lines.join("<br>"),
        "<br>".repeat(depth - 1)
    );
    assert_eq!(String::from_utf8(text).expect("UTF-8"), expected);
    assert_eq!(written, expected.len());
}
