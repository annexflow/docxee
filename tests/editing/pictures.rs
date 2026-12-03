//! Pictures: one inserted after a fragment of text, one replaced by its index in a block,
//! the parts that carry their files, and the refusals that leave a document as it was.

use std::io::{Cursor, Write};

use docxee::{Address, BatchError, Boundary, Document, Edit, EditError, Picture, Revision};
use zip::write::SimpleFileOptions;

use crate::compare::{self, Status};
use crate::fixture;

pub(crate) const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const IMAGE: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image";
pub(crate) const HEADER: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/header";
/// Namespaces a document with pictures declares on its root.
pub(crate) const DRAWING_NAMESPACES: &str = concat!(
    r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
    r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
    r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" "#,
    r#"xmlns:v="urn:schemas-microsoft-com:vml" "#,
    r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#
);

pub(crate) fn address(text: &str) -> Address {
    text.parse().expect("an address")
}

pub(crate) fn text(bytes: &[u8]) -> String {
    String::from_utf8(bytes.to_vec()).expect("UTF-8")
}

/// A PNG of `width` by `height` grey pixels that decoders read: its image data deflated in
/// stored blocks, with real checksums. `pixels_per_metre` adds a `pHYs` chunk.
pub(crate) fn png(width: u32, height: u32, pixels_per_metre: Option<u32>) -> Vec<u8> {
    let row = width as usize + 1;
    let mut raw = Vec::with_capacity(row * height as usize);
    for _ in 0..height {
        raw.push(0);
        raw.extend(std::iter::repeat_n(0x80, width as usize));
    }
    let mut deflated = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(0xffff).collect();
    for (index, block) in blocks.iter().enumerate() {
        deflated.push(u8::from(index + 1 == blocks.len()));
        let length = block.len() as u16;
        deflated.extend(length.to_le_bytes());
        deflated.extend((!length).to_le_bytes());
        deflated.extend_from_slice(block);
    }
    deflated.extend(adler32(&raw).to_be_bytes());

    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8; 4], data: &[u8]| {
        bytes.extend((data.len() as u32).to_be_bytes());
        let start = bytes.len();
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(data);
        let crc = crc32(&bytes[start..]);
        bytes.extend(crc.to_be_bytes());
    };
    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]);
    chunk(b"IHDR", &header);
    if let Some(density) = pixels_per_metre {
        let mut data = Vec::new();
        data.extend(density.to_be_bytes());
        data.extend(density.to_be_bytes());
        data.push(1);
        chunk(b"pHYs", &data);
    }
    chunk(b"IDAT", &deflated);
    chunk(b"IEND", &[]);
    bytes
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in bytes {
        a = (a + u32::from(byte)) % 65_521;
        b = (b + a) % 65_521;
    }
    (b << 16) | a
}

/// The start of a JPEG file at 72 DPI, up to its frame header: all docxee reads of one.
pub(crate) fn jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8, 0xff, 0xe0, 0, 16];
    bytes.extend_from_slice(b"JFIF\0\x01\x02\x01\0\x48\0\x48\0\0");
    bytes.extend_from_slice(&[0xff, 0xc0, 0, 11, 8]);
    bytes.extend(height.to_be_bytes());
    bytes.extend(width.to_be_bytes());
    bytes.extend_from_slice(&[1, 1, 0x11, 0, 0xff, 0xd9]);
    bytes
}

/// A DOCX whose main part holds `body`, with the namespaces of drawings declared on its
/// root, `relationships` (the `Relationship` elements of the main part) and `parts`
/// besides. The content types give PNG files their type and nothing else.
pub(crate) fn docx(body: &str, relationships: &str, parts: &[(&str, &[u8])]) -> Vec<u8> {
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="{W}" {DRAWING_NAMESPACES}><w:body>{body}</w:body></w:document>"#
    );
    let main_relationships = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{relationships}</Relationships>"#
    );
    let mut all: Vec<(&str, &[u8])> = vec![
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        ("word/document.xml", document.as_bytes()),
        (
            "word/_rels/document.xml.rels",
            main_relationships.as_bytes(),
        ),
    ];
    all.extend_from_slice(parts);
    zip(&all)
}

pub(crate) fn zip(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in parts {
        writer.start_file(*name, options).expect("an entry starts");
        writer.write_all(bytes).expect("an entry is written");
    }
    writer
        .finish()
        .expect("the archive is finished")
        .into_inner()
}

/// An inline picture whose `a:blip` names relationship `id`, `cx` by `cy` EMU, with drawing
/// id `drawing`.
pub(crate) fn inline(id: &str, drawing: u32, (cx, cy): (u64, u64)) -> String {
    format!(
        concat!(
            r#"<w:drawing><wp:inline><wp:extent cx="{cx}" cy="{cy}"/><wp:docPr id="{drawing}" name="Picture {drawing}"/>"#,
            r#"<a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
            r#"<pic:pic><pic:nvPicPr><pic:cNvPr id="0" name="p"/><pic:cNvPicPr/></pic:nvPicPr>"#,
            r#"<pic:blipFill><a:blip r:embed="{id}"/><a:stretch><a:fillRect/></a:stretch></pic:blipFill>"#,
            r#"<pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm>"#,
            r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic>"#,
            r#"</a:graphicData></a:graphic></wp:inline></w:drawing>"#
        ),
        id = id,
        drawing = drawing,
        cx = cx,
        cy = cy
    )
}

pub(crate) fn image_relationship(id: &str, target: &str) -> String {
    format!(r#"<Relationship Id="{id}" Type="{IMAGE}" Target="{target}"/>"#)
}

/// The document is as it was opened: nothing recorded, the revision where it was, and
/// saving copies the package.
pub(crate) fn assert_unchanged(document: &Document, revision: Revision) {
    assert!(!document.is_edited());
    assert_eq!(document.revision(), revision);
    assert_eq!(
        document.save().expect("saves"),
        document.package().save().expect("saves")
    );
}

/// The parts of the saved document that differ from the original, with how.
fn changes(before: &[u8], after: &[u8]) -> Vec<(String, &'static str)> {
    compare::compare(before, after)
        .into_iter()
        .filter_map(|(name, status)| {
            let kind = match status {
                Status::Same => return None,
                Status::XmlEqual => "xml-equal",
                Status::Changed(diff) if diff.lost() == 0 => "grown",
                Status::Changed(_) => "changed",
                Status::BinaryChanged => "binary",
                Status::Missing => "removed",
                Status::Added => "added",
            };
            Some((name, kind))
        })
        .collect()
}

/// `xml` with every `w:drawing` element replaced by `[drawing]`.
fn without_drawings(xml: &str) -> String {
    let mut rest = xml;
    let mut out = String::new();
    while let Some(start) = rest.find("<w:drawing") {
        out.push_str(&rest[..start]);
        let end = rest[start..]
            .find("</w:drawing>")
            .expect("a closed drawing")
            + start;
        out.push_str("[drawing]");
        rest = &rest[end + "</w:drawing>".len()..];
    }
    out + rest
}

fn body(main: &str) -> &str {
    let start = main.find("<w:body>").expect("a body") + "<w:body>".len();
    let end = main.find("</w:body>").expect("a body");
    &main[start..end]
}

/// The example the feature was asked for: a small PNG after "Quarterly report" in the
/// first paragraph of a TextEdit document. Saved and opened again, the document has the
/// file as a new media part, a relationship of the image type to it, a content type for
/// its extension, and a drawing in a run of its own right after the fragment's run that
/// names the relationship; it reads as before, and every other part is copied.
#[test]
fn a_picture_inserted_after_a_fragment_is_carried_by_its_parts() {
    let bytes = fixture::textutil("report-en.docx");
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let file = png(4, 2, None);
    let picture = Picture::new(file.clone())
        .with_description("Team \"logo\"\nin blue")
        .with_width(72.0);
    document
        .insert_picture(&address("p1"), "Quarterly report", &picture)
        .expect("inserts");
    assert_eq!(document.revision().number(), 1);
    assert_eq!(
        document.block_text(&address("p1")).as_deref(),
        Some("Quarterly report")
    );
    let saved = document.save().expect("saves");
    let reopened = Document::open(saved.as_slice()).expect("reopens");
    let original = Document::open(bytes.as_slice()).expect("opens");
    assert_eq!(reopened.text(), original.text());

    assert_eq!(
        changes(&bytes, &saved),
        [
            ("[Content_Types].xml".to_owned(), "grown"),
            ("word/_rels/document.xml.rels".to_owned(), "grown"),
            ("word/document.xml".to_owned(), "grown"),
            ("word/media/image1.png".to_owned(), "added"),
        ]
    );
    let parts = compare::parts(&saved);
    assert_eq!(parts["word/media/image1.png"], file);
    assert!(
        text(&parts["word/_rels/document.xml.rels"]).ends_with(&format!(
            r#"{}</Relationships>"#,
            image_relationship("rId3", "media/image1.png")
        ))
    );
    assert!(
        text(&parts["[Content_Types].xml"])
            .ends_with(r#"<Default Extension="png" ContentType="image/png"/></Types>"#)
    );
    let main = text(&parts["word/document.xml"]);
    let properties = r#"<w:rPr><w:rFonts w:ascii="Times" w:hAnsi="Times" w:cs="Times"/><w:sz w:val="48"/><w:sz-cs w:val="48"/><w:b/><w:spacing w:val="0"/></w:rPr>"#;
    let expected = [
        &format!(r#"<w:t xml:space="preserve">Quarterly report</w:t></w:r><w:r>{properties}"#),
        // The root declares `wp` and `r`, not `a` and `pic`.
        r#"<w:drawing xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture"><wp:inline distT="0" distB="0" distL="0" distR="0">"#,
        // 72 points is an inch; the height follows the aspect ratio of 4 by 2 pixels.
        r#"<wp:extent cx="914400" cy="457200"/>"#,
        r#"<wp:docPr id="1" name="Picture 1" descr="Team &quot;logo&quot;&#10;in blue"/>"#,
        r#"<pic:cNvPr id="1" name="image1.png"/>"#,
        r#"<a:blip r:embed="rId3"/>"#,
        r#"<a:ext cx="914400" cy="457200"/>"#,
        "</w:drawing></w:r></w:p>",
    ];
    let mut from = 0;
    for piece in expected {
        let at = main[from..]
            .find(piece)
            .unwrap_or_else(|| panic!("{piece} after byte {from} of {main}"));
        from += at + piece.len();
    }
}

/// A fragment that ends inside a run splits the run there: both halves keep its
/// attributes and properties, the picture's run takes the properties so that it shows
/// where the text before it shows, and a half that starts with a space preserves it.
#[test]
fn a_run_is_split_where_the_fragment_ends() {
    let bytes = docx(
        r#"<w:p><w:r w:rsidR="00A1"><w:rPr><w:b/></w:rPr><w:t>Seal here</w:t><w:tab/><w:t>end</w:t></w:r></w:p>"#,
        "",
        &[],
    );
    let mut document = Document::open(bytes).expect("opens");
    document
        .insert_picture(&address("p1"), "Seal", &Picture::new(png(1, 1, None)))
        .expect("inserts");
    assert_eq!(
        document.block_text(&address("p1")).as_deref(),
        Some("Seal here\tend")
    );
    let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
    assert_eq!(
        without_drawings(body(&main)),
        concat!(
            r#"<w:p><w:r w:rsidR="00A1"><w:rPr><w:b/></w:rPr><w:t>Seal</w:t></w:r>"#,
            r#"<w:r><w:rPr><w:b/></w:rPr>[drawing]</w:r>"#,
            r#"<w:r w:rsidR="00A1"><w:rPr><w:b/></w:rPr><w:t xml:space="preserve"> here</w:t><w:tab/><w:t>end</w:t></w:r></w:p>"#
        )
    );
}

/// A fragment that ends where its run's content ends, or on a tab, splits nothing; the
/// picture goes right after the item, before what follows in the run.
#[test]
fn a_fragment_ending_on_an_item_splits_after_it() {
    let bytes = docx(
        r#"<w:p><w:r><w:t>Name:</w:t><w:tab/><w:t>Smith</w:t></w:r><w:r><w:t>!</w:t></w:r></w:p>"#,
        "",
        &[],
    );
    let mut document = Document::open(bytes).expect("opens");
    let picture = Picture::new(png(1, 1, None));
    document
        .insert_picture(&address("p1"), "Name:\t", &picture)
        .expect("inserts after the tab");
    document
        .insert_picture(&address("p1"), "Smith", &picture)
        .expect("inserts after the run");
    let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
    assert_eq!(
        without_drawings(body(&main)),
        concat!(
            r#"<w:p><w:r><w:t>Name:</w:t><w:tab/></w:r><w:r>[drawing]</w:r><w:r><w:t>Smith</w:t></w:r>"#,
            r#"<w:r>[drawing]</w:r><w:r><w:t>!</w:t></w:r></w:p>"#
        )
    );
}

/// A new picture takes a drawing id larger than any in the main part, in the edits before
/// it and in the headers, so that Word does not find two drawings with one id; a media
/// name no part, `Override` or relationship uses; and an unused relationship id.
#[test]
fn ids_and_names_of_a_new_picture_are_unused() {
    let header = format!(
        r#"<w:hdr xmlns:w="{W}" {DRAWING_NAMESPACES}><w:p><w:r>{}</w:r></w:p></w:hdr>"#,
        inline("rId1", 40, (9525, 9525))
    );
    let mut relationships = image_relationship("rId1", "media/image1.png");
    relationships.push_str(&format!(
        r#"<Relationship Id="rId2" Type="{HEADER}" Target="header1.xml"/>"#
    ));
    relationships.push_str(&image_relationship("rId3", "MEDIA/Image3.gif"));
    let original = docx(
        &format!(
            r#"<w:p><w:r><w:t>One</w:t></w:r><w:r>{}</w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p>"#,
            inline("rId1", 7, (9525, 9525))
        ),
        &relationships,
        &[
            ("word/media/image1.png", &png(1, 1, None)),
            ("word/header1.xml", header.as_bytes()),
        ],
    );
    // A stale `Override` names image2, which the package lacks.
    let parts = compare::parts(&original);
    let types = text(&parts["[Content_Types].xml"]).replace(
        "</Types>",
        r#"<Override PartName="/word/media/image2.png" ContentType="image/png"/></Types>"#,
    );
    let bytes = zip(&parts
        .iter()
        .map(|(name, bytes)| {
            let bytes = if name == "[Content_Types].xml" {
                types.as_bytes()
            } else {
                bytes.as_slice()
            };
            (name.as_str(), bytes)
        })
        .collect::<Vec<_>>());

    let mut document = Document::open(bytes).expect("opens");
    let picture = Picture::new(png(1, 1, None));
    document
        .apply(
            document.revision(),
            &[
                Edit::insert_picture(address("p1"), "One", picture.clone()),
                Edit::insert_picture(address("p2"), "Two", picture),
            ],
        )
        .expect("applies");
    let saved = compare::parts(&document.save().expect("saves"));
    let main = text(&saved["word/document.xml"]);
    for expected in [
        r#"<wp:docPr id="41" name="Picture 41"/>"#,
        r#"<a:blip r:embed="rId4"/>"#,
        r#"<wp:docPr id="42" name="Picture 42"/>"#,
        r#"<a:blip r:embed="rId5"/>"#,
    ] {
        assert!(main.contains(expected), "{expected} in {main}");
    }
    let relationships = text(&saved["word/_rels/document.xml.rels"]);
    assert!(relationships.ends_with(&format!(
        "{}{}</Relationships>",
        image_relationship("rId4", "media/image4.png"),
        image_relationship("rId5", "media/image5.png")
    )));
    assert!(saved.contains_key("word/media/image4.png"));
    assert!(saved.contains_key("word/media/image5.png"));
}

/// A strict document gets a picture in the strict vocabulary: its namespaces, its
/// relationship type and the URI of its graphic data.
#[test]
fn a_strict_document_gets_a_strict_picture() {
    const STRICT_W: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
    let bytes = zip(&[
        (
            "[Content_Types].xml",
            br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{STRICT_W}"><w:body><w:p><w:r><w:t>Seal</w:t></w:r></w:p></w:body></w:document>"#).as_bytes(),
        ),
    ]);
    let mut document = Document::open(bytes).expect("opens");
    document
        .insert_picture(&address("p1"), "Seal", &Picture::new(png(1, 1, None)))
        .expect("inserts");
    let saved = compare::parts(&document.save().expect("saves"));
    let main = text(&saved["word/document.xml"]);
    for expected in [
        r#"<w:drawing xmlns:wp="http://purl.oclc.org/ooxml/drawingml/wordprocessingDrawing" xmlns:a="http://purl.oclc.org/ooxml/drawingml/main" xmlns:pic="http://purl.oclc.org/ooxml/drawingml/picture" xmlns:r="http://purl.oclc.org/ooxml/officeDocument/relationships">"#,
        r#"<a:graphicData uri="http://purl.oclc.org/ooxml/drawingml/picture">"#,
        r#"<a:blip r:embed="rId1"/>"#,
    ] {
        assert!(main.contains(expected), "{expected} in {main}");
    }
    // The main part had no relationships; the part is created and typed.
    assert_eq!(
        text(&saved["word/_rels/document.xml.rels"]),
        concat!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rId1" Type="http://purl.oclc.org/ooxml/officeDocument/relationships/image" Target="media/image1.png"/></Relationships>"#
        )
    );
    assert!(text(&saved["[Content_Types].xml"]).ends_with(concat!(
        r#"<Default Extension="png" ContentType="image/png"/>"#,
        r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/></Types>"#
    )));
}

/// Paragraphs for the refusals of an insertion: a run inside each wrapper a new run must
/// not join, a field's result, and a fragment that occurs twice.
const INSERT_REFUSALS: &str = concat!(
    r#"<w:p><w:hyperlink r:id="rId9"><w:r><w:t>link</w:t></w:r></w:hyperlink><w:r><w:t> after</w:t></w:r></w:p>"#,
    r#"<w:p><w:ins w:id="1" w:author="A"><w:r><w:t>inserted</w:t></w:r></w:ins></w:p>"#,
    r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText>PAGE</w:instrText></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>5</w:t></w:r>"#,
    r#"<w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t> pages</w:t></w:r></w:p>"#,
    r#"<w:p><w:fldSimple w:instr="PAGE"><w:r><w:t>7</w:t></w:r></w:fldSimple></w:p>"#,
    r#"<w:p><w:sdt><w:sdtContent><w:r><w:t>control</w:t></w:r></w:sdtContent></w:sdt></w:p>"#,
    r#"<w:p><w:r><w:t>twice twice</w:t></w:r></w:p>"#
);

/// Every refusal of an insertion leaves the document as it was opened. The insertion
/// point may not lie inside a wrapper even at its edge: the new run would join the link,
/// the tracked change, the field or the control.
#[test]
fn every_refused_insertion_leaves_the_document_unchanged() {
    let bytes = docx(INSERT_REFUSALS, "", &[]);
    let png = png(2, 1, None);
    let mut truncated = png.clone();
    truncated.truncate(20);
    let picture = |bytes: &[u8]| Picture::new(bytes.to_vec());
    let cases: Vec<(&str, &str, Picture, &str)> = vec![
        ("p1", "link", picture(&png), "inside_boundary"),
        ("p2", "inserted", picture(&png), "inside_boundary"),
        ("p3", "5", picture(&png), "inside_boundary"),
        ("p4", "7", picture(&png), "inside_boundary"),
        ("p5", "control", picture(&png), "inside_boundary"),
        ("p6", "twice", picture(&png), "fragment_ambiguous"),
        ("p6", "thrice", picture(&png), "fragment_not_found"),
        ("p6", "", picture(&png), "empty_fragment"),
        ("p6", "\u{1}", picture(&png), "invalid_character"),
        ("p99", "twice", picture(&png), "no_such_block"),
        (
            "p3",
            " pages",
            picture(b"BM not a picture"),
            "unsupported_picture",
        ),
        ("p3", " pages", picture(&truncated), "malformed_picture"),
        ("p3", " pages", picture(&jpeg(0, 10)), "malformed_picture"),
        (
            "p3",
            " pages",
            picture(&png).with_width(f64::NAN),
            "invalid_picture_size",
        ),
        (
            "p3",
            " pages",
            picture(&png).with_width(-1.0),
            "invalid_picture_size",
        ),
        (
            "p3",
            " pages",
            picture(&png).with_width(1e20),
            "invalid_picture_size",
        ),
        (
            "p3",
            " pages",
            picture(&png).with_description("bell\u{7}"),
            "invalid_character",
        ),
    ];
    let boundaries = [
        Boundary::Hyperlink,
        Boundary::TrackedChange,
        Boundary::Field,
        Boundary::Field,
        Boundary::ContentControl,
    ];
    for (index, (block, after, picture, code)) in cases.into_iter().enumerate() {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .insert_picture(&address(block), after, &picture)
            .expect_err("refused");
        assert_eq!(error.code(), code, "{block} {after:?}: {error}");
        if let Some(&expected) = boundaries.get(index) {
            assert!(
                matches!(error, EditError::InsideBoundary { boundary, .. } if boundary == expected),
                "{error:?}"
            );
        }
        assert_unchanged(&document, Revision::from(0));
    }

    // After the field's end the picture is outside it, and a description may hold a line
    // feed, a tab and a carriage return.
    let mut document = Document::open(bytes).expect("opens");
    let described = Picture::new(png).with_description("a\r\nb\tc");
    document
        .insert_picture(&address("p3"), "5 pages", &described)
        .expect("inserts");
    let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
    assert!(main.contains(r#"descr="a&#13;&#10;b&#9;c""#), "{main}");
}

/// The Word-like fixture's `p9` shows one picture, 1 by 1 pixel at 9525 EMU, beside a
/// text box whose fallback branch is VML: the fallback does not count.
const SEAL: &str = "p9";

/// A file of the same type replaces the bytes of the media part, and nothing else changes
/// but the height: the picture keeps its width and follows the new file's aspect ratio,
/// here 2 by 1.
#[test]
fn a_file_of_the_same_type_overwrites_the_media_part() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let text_before = document.block_text(&address(SEAL));
    let file = png(2, 1, None);
    document
        .replace_picture(&address(SEAL), 0, file.clone())
        .expect("replaces");
    assert_eq!(document.block_text(&address(SEAL)), text_before);
    let saved = document.save().expect("saves");
    assert_eq!(
        changes(&bytes, &saved),
        [
            ("word/document.xml".to_owned(), "changed"),
            ("word/media/image1.png".to_owned(), "binary"),
        ]
    );
    let parts = compare::parts(&saved);
    assert_eq!(parts["word/media/image1.png"], file);
    let main = text(&parts["word/document.xml"]);
    assert!(
        main.contains(r#"<wp:extent cx="9525" cy="4763"/>"#),
        "{main}"
    );
    assert!(main.contains(r#"<a:ext cx="9525" cy="4763"/>"#), "{main}");
    Document::open(saved).expect("reopens");
}

/// A file of another type becomes a new media part with its content type, the
/// relationship points at it, and the old part, which nothing names anymore, is left out
/// of the package.
#[test]
fn a_file_of_another_type_gets_a_new_part_and_the_old_one_goes() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let file = jpeg(30, 10);
    document
        .replace_picture(&address(SEAL), 0, file.clone())
        .expect("replaces");
    let saved = document.save().expect("saves");
    assert_eq!(
        changes(&bytes, &saved),
        [
            ("[Content_Types].xml".to_owned(), "grown"),
            ("word/_rels/document.xml.rels".to_owned(), "changed"),
            ("word/document.xml".to_owned(), "changed"),
            ("word/media/image1.png".to_owned(), "removed"),
            ("word/media/image2.jpeg".to_owned(), "added"),
        ]
    );
    let parts = compare::parts(&saved);
    assert_eq!(parts["word/media/image2.jpeg"], file);
    assert!(
        text(&parts["word/_rels/document.xml.rels"])
            .contains(&image_relationship("rId4", "media/image2.jpeg"))
    );
    assert!(
        text(&parts["[Content_Types].xml"])
            .ends_with("<Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/></Types>\n")
    );
    // 30 by 10 pixels: a third of the width high.
    assert!(text(&parts["word/document.xml"]).contains(r#"<wp:extent cx="9525" cy="3175"/>"#));
}

/// Word gives copies of one picture one relationship. Replacing one copy gives it a
/// relationship and a media part of its own, and the other copy keeps showing the old
/// file, even when the new file has the same type.
#[test]
fn a_picture_sharing_its_relationship_gets_one_of_its_own() {
    let old = png(1, 1, None);
    let bytes = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525)),
            inline("rId1", 2, (9525, 9525))
        ),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &old)],
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let file = png(1, 1, None).into_iter().chain([0]).collect::<Vec<_>>();
    document
        .replace_picture(&address("p2"), 0, file.clone())
        .expect("replaces");
    let saved = compare::parts(&document.save().expect("saves"));
    assert_eq!(saved["word/media/image1.png"], old);
    assert_eq!(saved["word/media/image2.png"], file);
    let main = text(&saved["word/document.xml"]);
    let first = main.find(r#"r:embed="rId1""#).expect("the first copy");
    let second = main.find(r#"r:embed="rId2""#).expect("the second copy");
    assert!(first < second);
    assert_eq!(main.matches("r:embed=").count(), 2);
    assert!(
        text(&saved["word/_rels/document.xml.rels"])
            .contains(&image_relationship("rId2", "media/image2.png"))
    );
}

/// The copies of a picture are counted in the main part as saving writes it, in document
/// order, whatever order the edits before came in: blocks inserted before a paragraph an
/// earlier edit changed come before it. The copy after both still counts, so the replaced
/// copy gets a relationship of its own.
#[cfg(feature = "markdown")]
#[test]
fn copies_of_a_picture_are_counted_in_document_order_after_insertions() {
    use docxee::Position;

    let old = png(1, 1, None);
    let bytes = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:p><w:r><w:t>Middle</w:t></w:r></w:p><w:p><w:r>{}</w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525)),
            inline("rId1", 2, (9525, 9525))
        ),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &old)],
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .replace_text(&address("p2"), "Middle", "Centre")
        .expect("replaces");
    document
        .insert_markdown(&address("p1"), Position::Before, "Intro")
        .expect("inserts");
    let file = png(2, 2, None);
    document
        .replace_picture(&address("p2"), 0, file.clone())
        .expect("replaces the picture");
    let saved = compare::parts(&document.save().expect("saves"));
    assert_eq!(saved["word/media/image1.png"], old);
    assert_eq!(saved["word/media/image2.png"], file);
    let main = text(&saved["word/document.xml"]);
    let order = ["Intro", r#"r:embed="rId2""#, "Centre", r#"r:embed="rId1""#].map(|marker| {
        main.find(marker)
            .unwrap_or_else(|| panic!("{marker} in {main}"))
    });
    assert!(order.is_sorted(), "{main}");
}

/// A media part that another relationship also names is not overwritten: the picture's
/// relationship moves to a new part, and the old one stays for the other.
#[test]
fn a_media_part_named_by_another_relationship_stays() {
    let old = png(1, 1, None);
    let header = format!(
        r#"<w:hdr xmlns:w="{W}" {DRAWING_NAMESPACES}><w:p><w:r>{}</w:r></w:p></w:hdr>"#,
        inline("rId1", 1, (9525, 9525))
    );
    let header_relationships = format!(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}</Relationships>"#,
        image_relationship("rId1", "media/image1.png")
    );
    let bytes = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p>"#,
            inline("rId1", 2, (9525, 9525))
        ),
        &format!(
            r#"{}<Relationship Id="rId2" Type="{HEADER}" Target="header1.xml"/>"#,
            image_relationship("rId1", "media/image1.png")
        ),
        &[
            ("word/media/image1.png", &old),
            ("word/header1.xml", header.as_bytes()),
            (
                "word/_rels/header1.xml.rels",
                header_relationships.as_bytes(),
            ),
        ],
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let file = png(3, 3, None);
    document
        .replace_picture(&address("p1"), 0, file.clone())
        .expect("replaces");
    let saved = compare::parts(&document.save().expect("saves"));
    assert_eq!(saved["word/media/image1.png"], old);
    assert_eq!(saved["word/media/image2.png"], file);
    assert!(
        text(&saved["word/_rels/document.xml.rels"])
            .contains(&image_relationship("rId1", "media/image2.png"))
    );
}

/// Pictures count as a reader sees them: not in a hidden run, field code, a tracked
/// deletion, the fallback of alternate content, in a paragraph or inside a drawing, or a
/// text box. Only the visible ones have an index, in document order, and one inside
/// alternate content is not replaced, since the other branch would keep the old file.
#[test]
fn only_pictures_a_reader_sees_have_an_index() {
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:rPr><w:vanish/></w:rPr>{hidden}</w:r>"#,
            r#"<w:del w:id="1" w:author="A"><w:r>{deleted}</w:r></w:del>"#,
            r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r>{code}</w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r>{result}</w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#,
            r#"<w:r><mc:AlternateContent><mc:Choice Requires="wps"><w:drawing><wp:anchor>"#,
            r#"<a:graphic><a:graphicData><w:txbxContent><w:p><w:r>{boxed}</w:r></w:p></w:txbxContent>"#,
            r#"<mc:AlternateContent><mc:Choice Requires="x"><a:blip r:embed="rId1"/></mc:Choice>"#,
            r#"<mc:Fallback><a:blip r:embed="rId1"/></mc:Fallback></mc:AlternateContent>"#,
            r#"</a:graphicData></a:graphic></wp:anchor></w:drawing></mc:Choice>"#,
            r#"<mc:Fallback><w:pict><v:shape><v:imagedata r:id="rId1"/></v:shape></w:pict></mc:Fallback>"#,
            r#"</mc:AlternateContent></w:r><w:r>{last}</w:r></w:p>"#
        ),
        hidden = inline("rId1", 1, (9525, 9525)),
        deleted = inline("rId1", 2, (9525, 9525)),
        code = inline("rId1", 3, (9525, 9525)),
        result = inline("rId2", 4, (9525, 9525)),
        boxed = inline("rId1", 5, (9525, 9525)),
        last = inline("rId3", 6, (9525, 9525)),
    );
    let relationships = [
        image_relationship("rId1", "media/image1.png"),
        image_relationship("rId2", "media/image2.png"),
        image_relationship("rId3", "media/image3.png"),
    ]
    .concat();
    let old = png(1, 1, None);
    let bytes = docx(
        &body,
        &relationships,
        &[
            ("word/media/image1.png", &old),
            ("word/media/image2.png", &old),
            ("word/media/image3.png", &old),
        ],
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let error = document
        .replace_picture(&address("p1"), 3, png(1, 1, None))
        .expect_err("refused");
    assert!(
        matches!(error, EditError::NoSuchPicture { index: 3, count: 3, ref address, .. } if *address == self::address("p1")),
        "{error:?}"
    );
    assert_eq!(
        error.to_string(),
        "block p1 has 3 pictures, so there is no picture 3"
    );
    let error = document
        .replace_picture(&address("p1"), 1, png(1, 1, None))
        .expect_err("refused");
    assert!(error.to_string().contains("alternate content"), "{error}");
    let file = png(5, 5, None);
    document
        .apply(
            document.revision(),
            &[
                Edit::replace_picture(address("p1"), 0, file.clone()),
                Edit::replace_picture(address("p1"), 2, file.clone()),
            ],
        )
        .expect("applies");
    let saved = compare::parts(&document.save().expect("saves"));
    assert_eq!(saved["word/media/image1.png"], old);
    assert_eq!(saved["word/media/image2.png"], file);
    assert_eq!(saved["word/media/image3.png"], file);
}

/// Pictures whose file cannot be replaced without changing something else, or that lead
/// nowhere a file could be put, are refused, and the document stays as it was: VML and
/// linked pictures, one in alternate content, and relationships that are missing,
/// external, of another type, or whose target is no part, the main part, a part outside
/// the package or a part not typed as an image.
#[test]
fn every_refused_replacement_leaves_the_document_unchanged() {
    let pictures = [
        (
            r#"<w:pict><v:shape><v:imagedata r:id="rId1"/></v:shape></w:pict>"#.to_owned(),
            "a VML picture",
        ),
        (
            inline("rId1", 1, (9525, 9525)).replace(r#"r:embed="rId1""#, r#"r:link="rId1""#),
            "linked",
        ),
        (
            format!(
                r#"<mc:AlternateContent><mc:Choice Requires="x">{}</mc:Choice><mc:Fallback/></mc:AlternateContent>"#,
                inline("rId1", 1, (9525, 9525))
            ),
            "alternate content",
        ),
        (
            inline("rId8", 1, (9525, 9525)),
            "0 relationships with id rId8",
        ),
        (inline("rId2", 1, (9525, 9525)), "outside the package"),
        (inline("rId3", 1, (9525, 9525)), "not an image"),
        (inline("rId4", 1, (9525, 9525)), "names no part"),
        (inline("rId5", 1, (9525, 9525)), "the main part"),
        (inline("rId6", 1, (9525, 9525)), "names no part"),
        (inline("rId7", 1, (9525, 9525)), "not an image"),
    ];
    let relationships = [
        image_relationship("rId1", "media/image1.png"),
        format!(
            r#"<Relationship Id="rId2" Type="{IMAGE}" Target="https://example.com/a.png" TargetMode="External"/>"#
        ),
        r#"<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/oleObject" Target="media/image1.png"/>"#.to_owned(),
        image_relationship("rId4", "media/missing.png"),
        image_relationship("rId5", "document.xml"),
        image_relationship("rId6", "../../outside.png"),
        image_relationship("rId7", "media/notes.xml"),
    ]
    .concat();
    let body: String = pictures
        .iter()
        .map(|(picture, _)| format!("<w:p><w:r>{picture}</w:r></w:p>"))
        .collect();
    let bytes = docx(
        &body,
        &relationships,
        &[
            ("word/media/image1.png", &png(1, 1, None)),
            ("word/media/notes.xml", b"<notes/>"),
        ],
    );
    for (index, (_, why)) in pictures.iter().enumerate() {
        let block = address(&format!("p{}", index + 1));
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .replace_picture(&block, 0, png(1, 1, None))
            .expect_err("refused");
        assert!(
            matches!(error, EditError::UnreplaceablePicture { ref message, .. } if message.contains(why)),
            "{block}: {error}"
        );
        assert_eq!(error.code(), "unreplaceable_picture");
        assert_unchanged(&document, Revision::from(0));
    }
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    for (refused, code) in [
        (b"GIF89a".to_vec(), "malformed_picture"),
        (b"%PDF-1.7".to_vec(), "unsupported_picture"),
    ] {
        let error = document
            .replace_picture(&address("p5"), 0, refused)
            .expect_err("refused");
        assert_eq!(error.code(), code);
    }
    assert_unchanged(&document, Revision::from(0));
}

/// A batch that inserted a picture, replaced one's file with another type (adding a part,
/// retargeting a relationship and removing a part) and replaced text is undone whole when
/// a later edit is refused: every part, the removed one included, is as it was.
#[test]
fn a_refused_batch_undoes_its_pictures_and_their_parts() {
    let bytes = fixture::word_like();
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::insert_picture(address("p2"), "15 days", Picture::new(png(2, 2, None))),
                Edit::replace_picture(address(SEAL), 0, jpeg(4, 4)),
                Edit::replace_text(address("p2"), "15 days", "30 days"),
                Edit::replace_picture(address(SEAL), 1, png(1, 1, None)),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 3,
                error: EditError::NoSuchPicture { count: 1, .. },
                ..
            }
        ),
        "{error:?}"
    );
    assert_unchanged(&document, base);
    assert!(
        document
            .block_text(&address("p2"))
            .expect("a block")
            .contains("15 days")
    );

    // The same batch without the refused edit applies, and the removed part is gone.
    document
        .apply(
            base,
            &[
                Edit::insert_picture(address("p2"), "15 days", Picture::new(png(2, 2, None))),
                Edit::replace_picture(address(SEAL), 0, jpeg(4, 4)),
                Edit::replace_text(address("p2"), "15 days", "30 days"),
            ],
        )
        .expect("applies");
    let saved = compare::parts(&document.save().expect("saves"));
    assert!(!saved.contains_key("word/media/image1.png"));
    assert!(saved.contains_key("word/media/image2.png"));
    assert!(saved.contains_key("word/media/image3.jpeg"));
    // The fixture's drawings have ids 1 and 2.
    assert!(text(&saved["word/document.xml"]).contains(r#"<wp:docPr id="3" name="Picture 3"/>"#));
}

/// `bytes` saved after each of `batches` is applied in turn.
fn applied(bytes: &[u8], batches: &[&[Edit]]) -> Vec<u8> {
    let mut document = Document::open(bytes).expect("opens");
    for edits in batches {
        document.apply(document.revision(), edits).expect("applies");
    }
    document.save().expect("saves")
}

/// The parts of `bytes` saved after `edits` are applied as one batch, which saves what
/// the same edits save applied one at a time: a batch keeps the ids and names it gives
/// pictures, and a batch of one reads them from the document.
fn batched(bytes: &[u8], edits: &[Edit]) -> std::collections::BTreeMap<String, Vec<u8>> {
    let batch = applied(bytes, &[edits]);
    let alone: Vec<&[Edit]> = edits.iter().map(std::slice::from_ref).collect();
    assert!(
        batch == applied(bytes, &alone),
        "the batch saves what its edits save one at a time"
    );
    compare::parts(&batch)
}

/// Asserts that `xml` holds each of `markers` after the one before it.
fn assert_in_order(xml: &str, markers: &[&str]) {
    let mut from = 0;
    for marker in markers {
        from += xml[from..]
            .find(marker)
            .unwrap_or_else(|| panic!("{marker} after the markers before it in {xml}"))
            + marker.len();
    }
}

/// Links a batch inserts from Markdown take relationship ids after the largest, and their
/// blocks are paragraphs without drawings. A picture inserted after them in the same
/// batch takes the first ids, names and drawing id still unused, as it would on its own:
/// those the pictures before it and the links took are not.
#[cfg(feature = "markdown")]
#[test]
fn pictures_after_a_markdown_insertion_take_the_ids_still_unused() {
    use docxee::Position;

    let bytes = docx(
        &format!(
            r#"<w:p><w:r><w:t>One</w:t></w:r><w:r>{}</w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525))
        ),
        &format!(
            r#"{}<Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.org/" TargetMode="External"/>"#,
            image_relationship("rId1", "media/image1.png")
        ),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let picture = Picture::new(png(1, 1, None));
    let saved = batched(
        &bytes,
        &[
            Edit::insert_picture(address("p1"), "One", picture.clone()),
            Edit::insert_picture(address("p2"), "Two", picture.clone()),
            Edit::insert_markdown(
                address("p3"),
                Position::After,
                "[a](https://example.com/a) and [b](https://example.com/b)",
            ),
            Edit::insert_picture(address("p3"), "Three", picture),
        ],
    );
    assert_in_order(
        &text(&saved["word/document.xml"]),
        &[
            r#"<wp:docPr id="2" name="Picture 2"/>"#,
            r#"<a:blip r:embed="rId2"/>"#,
            r#"<wp:docPr id="3" name="Picture 3"/>"#,
            r#"<a:blip r:embed="rId4"/>"#,
            r#"<wp:docPr id="4" name="Picture 4"/>"#,
            r#"<a:blip r:embed="rId7"/>"#,
            r#"r:id="rId5""#,
            r#"r:id="rId6""#,
        ],
    );
    assert!(
        text(&saved["word/_rels/document.xml.rels"]).contains(&format!(
            "{}</Relationships>",
            image_relationship("rId7", "media/image4.png")
        ))
    );
}

/// Pictures a batch replaces change what is used: a file of another type frees the
/// number of the part it leaves and rewrites the relationships part, and a copy that
/// shares its relationship takes an id and a number of its own. Pictures inserted after
/// each take the first ones still unused, as they would on their own, and so does one
/// inserted after those.
#[test]
fn pictures_after_a_replacement_take_the_ids_still_unused() {
    let bytes = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p><w:p><w:r><w:t>Four</w:t></w:r></w:p><w:p><w:r><w:t>Five</w:t></w:r></w:p><w:p><w:r><w:t>Six</w:t></w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525)),
            inline("rId2", 2, (9525, 9525)),
            inline("rId2", 3, (9525, 9525))
        ),
        &format!(
            "{}{}",
            image_relationship("rId1", "media/image1.png"),
            image_relationship("rId2", "media/image2.png")
        ),
        &[
            ("word/media/image1.png", &png(1, 1, None)),
            ("word/media/image2.png", &png(1, 1, None)),
        ],
    );
    let picture = Picture::new(png(1, 1, None));
    let saved = batched(
        &bytes,
        &[
            Edit::replace_picture(address("p1"), 0, jpeg(4, 4)),
            Edit::insert_picture(address("p4"), "Four", picture.clone()),
            Edit::replace_picture(address("p3"), 0, png(2, 2, None)),
            Edit::insert_picture(address("p5"), "Five", picture.clone()),
            Edit::insert_picture(address("p6"), "Six", picture),
        ],
    );
    assert_eq!(
        saved
            .keys()
            .filter(|name| name.starts_with("word/media/"))
            .collect::<Vec<_>>(),
        [
            "word/media/image1.png",
            "word/media/image2.png",
            "word/media/image3.jpeg",
            "word/media/image4.png",
            "word/media/image5.png",
            "word/media/image6.png",
        ]
    );
    let main = text(&saved["word/document.xml"]);
    assert_in_order(
        &main,
        &[
            r#"<a:blip r:embed="rId1"/>"#,
            r#"<a:blip r:embed="rId2"/>"#,
            r#"<a:blip r:embed="rId4"/>"#,
            r#"<wp:docPr id="4" name="Picture 4"/>"#,
            r#"<a:blip r:embed="rId3"/>"#,
            r#"<wp:docPr id="5" name="Picture 5"/>"#,
            r#"<a:blip r:embed="rId5"/>"#,
            r#"<wp:docPr id="6" name="Picture 6"/>"#,
            r#"<a:blip r:embed="rId6"/>"#,
        ],
    );
    let relationships = text(&saved["word/_rels/document.xml.rels"]);
    for expected in [
        image_relationship("rId1", "media/image3.jpeg"),
        image_relationship("rId2", "media/image2.png"),
        image_relationship("rId3", "media/image1.png"),
        image_relationship("rId4", "media/image4.png"),
        image_relationship("rId5", "media/image5.png"),
        image_relationship("rId6", "media/image6.png"),
    ] {
        assert!(
            relationships.contains(&expected),
            "{expected} in {relationships}"
        );
    }
}

/// A refused batch between two others leaves no trace in the ids and names the next
/// one gives: what it added, removed and rewrote is undone, so the next batch gives the
/// pictures what it would have given without it.
#[test]
fn a_refused_batch_leaves_the_ids_of_the_next_one_as_they_were() {
    let bytes = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p><w:p><w:r><w:t>Four</w:t></w:r></w:p><w:p><w:r><w:t>Five</w:t></w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525)),
            inline("rId2", 2, (9525, 9525)),
            inline("rId2", 3, (9525, 9525))
        ),
        &format!(
            "{}{}",
            image_relationship("rId1", "media/image1.png"),
            image_relationship("rId2", "media/image2.png")
        ),
        &[
            ("word/media/image1.png", &png(1, 1, None)),
            ("word/media/image2.png", &png(1, 1, None)),
        ],
    );
    let picture = Picture::new(png(1, 1, None));
    let before: &[Edit] = &[Edit::insert_picture(address("p4"), "Four", picture.clone())];
    let after: &[Edit] = &[
        Edit::insert_picture(address("p5"), "Five", picture.clone()),
        Edit::replace_picture(address("p3"), 0, png(2, 2, None)),
    ];

    let mut document = Document::open(bytes.as_slice()).expect("opens");
    document
        .apply(document.revision(), before)
        .expect("applies");
    let base = document.revision();
    let error = document
        .apply(
            base,
            &[
                Edit::replace_picture(address("p1"), 0, jpeg(4, 4)),
                Edit::insert_picture(address("p5"), "Five", picture),
                Edit::replace_picture(address("p3"), 0, png(2, 2, None)),
                Edit::replace_picture(address("p2"), 1, png(1, 1, None)),
            ],
        )
        .expect_err("refused");
    assert!(
        matches!(
            error,
            BatchError::Refused {
                index: 3,
                error: EditError::NoSuchPicture { count: 1, .. },
                ..
            }
        ),
        "{error:?}"
    );
    document.apply(base, after).expect("applies");
    let saved = document.save().expect("saves");
    assert!(
        saved == applied(&bytes, &[before, after]),
        "the refused batch changes nothing the next one saves"
    );

    let saved = compare::parts(&saved);
    assert!(saved.contains_key("word/media/image1.png"));
    assert!(saved.contains_key("word/media/image5.png"));
    let relationships = text(&saved["word/_rels/document.xml.rels"]);
    for expected in [
        image_relationship("rId1", "media/image1.png"),
        image_relationship("rId3", "media/image3.png"),
        image_relationship("rId4", "media/image4.png"),
        image_relationship("rId5", "media/image5.png"),
    ] {
        assert!(
            relationships.contains(&expected),
            "{expected} in {relationships}"
        );
    }
    assert!(text(&saved["word/document.xml"]).contains(r#"<wp:docPr id="5" name="Picture 5"/>"#));
}

/// Types a batch gives its pictures are added after one another, and each picture asks
/// for its own: a PNG file whose extension the content types give another type gets an
/// `Override`, the first JPEG file a `Default` and the next nothing. A picture replaced by
/// a JPEG file takes its `Override` away with its old file, which frees the number. Each
/// picture takes the first number still unused, as it would on its own.
#[test]
fn pictures_a_batch_gives_types_take_the_names_still_unused() {
    let original = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p><w:p><w:r><w:t>Four</w:t></w:r></w:p><w:p><w:r><w:t>Five</w:t></w:r></w:p>"#,
            inline("rId1", 1, (9525, 9525))
        ),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let bytes = retyped(&original, "image/png", "image/x-png");
    let replacement = jpeg(4, 4);
    let (png, jpeg) = (Picture::new(png(1, 1, None)), Picture::new(jpeg(1, 1)));
    let saved = batched(
        &bytes,
        &[
            Edit::insert_picture(address("p2"), "Two", png.clone()),
            Edit::insert_picture(address("p3"), "Three", jpeg.clone()),
            Edit::replace_picture(address("p2"), 0, replacement),
            Edit::insert_picture(address("p4"), "Four", png),
            Edit::insert_picture(address("p5"), "Five", jpeg),
        ],
    );
    assert_eq!(
        saved
            .keys()
            .filter(|name| name.starts_with("word/media/"))
            .collect::<Vec<_>>(),
        [
            "word/media/image1.png",
            "word/media/image2.png",
            "word/media/image3.jpeg",
            "word/media/image4.jpeg",
            "word/media/image5.jpeg",
        ]
    );
    let types = text(&saved["[Content_Types].xml"]);
    assert!(
        types.ends_with(concat!(
            r#"<Default Extension="jpeg" ContentType="image/jpeg"/>"#,
            r#"<Override PartName="/word/media/image2.png" ContentType="image/png"/>"#,
            "</Types>"
        )),
        "{types}"
    );
    assert_eq!(types.matches("<Override ").count(), 2, "{types}");
}

/// `bytes` with `from` replaced by `to` in the content types part.
fn retyped(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
    let parts = compare::parts(bytes);
    let types = text(&parts["[Content_Types].xml"]).replace(from, to);
    zip(&parts
        .iter()
        .map(|(name, bytes)| {
            let bytes = if name == "[Content_Types].xml" {
                types.as_bytes()
            } else {
                bytes.as_slice()
            };
            (name.as_str(), bytes)
        })
        .collect::<Vec<_>>())
}

/// Three paragraphs, in a document whose content types have a `Default` for PNG files
/// that gives them no type.
fn untyped_png_default() -> Vec<u8> {
    let original = docx(
        "<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p><w:p><w:r><w:t>Three</w:t></w:r></w:p>",
        "",
        &[],
    );
    retyped(
        &original,
        r#"<Default Extension="png" ContentType="image/png"/>"#,
        r#"<Default Extension="png"/>"#,
    )
}

/// A `Default` without a type gives its extension none, since a reading of the content
/// types stops at it: each picture of a batch adds a `Default` for PNG files after it, as
/// it would on its own.
#[test]
fn each_picture_of_a_batch_adds_a_default_after_one_without_a_type() {
    let picture = Picture::new(png(1, 1, None));
    let saved = batched(
        &untyped_png_default(),
        &[
            Edit::insert_picture(address("p1"), "One", picture.clone()),
            Edit::insert_picture(address("p2"), "Two", picture.clone()),
            Edit::insert_picture(address("p3"), "Three", picture),
        ],
    );
    let types = text(&saved["[Content_Types].xml"]);
    assert_eq!(
        types
            .matches(r#"<Default Extension="png" ContentType="image/png"/>"#)
            .count(),
        3,
        "{types}"
    );
}

/// A picture a batch inserted after a `Default` without a type has no type either, so the
/// batch cannot replace its file, as a batch of that replacement alone could not.
#[test]
fn a_picture_a_default_gives_no_type_is_not_replaced_in_its_batch() {
    let bytes = untyped_png_default();
    let picture = Picture::new(png(1, 1, None));
    for replacement in [png(2, 2, None), jpeg(2, 2)] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .apply(
                document.revision(),
                &[
                    Edit::insert_picture(address("p1"), "One", picture.clone()),
                    Edit::replace_picture(address("p1"), 0, replacement),
                ],
            )
            .expect_err("refused");
        assert!(
            matches!(
                &error,
                BatchError::Refused {
                    index: 1,
                    error: EditError::UnreplaceablePicture { message, .. },
                    ..
                } if message.contains(r#"content type """#)
            ),
            "{error:?}"
        );
        assert_unchanged(&document, Revision::from(0));
    }
}
