//! Pictures cost what their bytes cost: a header that declares a vast image is read, never
//! decoded, finding a picture in a large block reads one paragraph at a time, and a batch of
//! pictures reads what names them once.

use docxee::{Document, Edit, EditError, Package, Picture};

use crate::archive::{Entry, zip};
use crate::{BUDGET, alone, bounded};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// A PNG header naming `width` by `height` pixels at `pixels_per_metre`, followed by ten
/// bytes of image data: far too little for the size it names. Checksums are left zero.
fn lying_png(width: u32, height: u32, pixels_per_metre: Option<u32>) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut chunk = |kind: &[u8], data: &[u8]| {
        bytes.extend((data.len() as u32).to_be_bytes());
        bytes.extend_from_slice(kind);
        bytes.extend_from_slice(data);
        bytes.extend([0; 4]);
    };
    let mut header = width.to_be_bytes().to_vec();
    header.extend(height.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    chunk(b"IHDR", &header);
    if let Some(density) = pixels_per_metre {
        let mut data = density.to_be_bytes().to_vec();
        data.extend(density.to_be_bytes());
        data.push(1);
        chunk(b"pHYs", &data);
    }
    chunk(b"IDAT", &[0; 10]);
    chunk(b"IEND", &[]);
    bytes
}

/// A DOCX whose main part holds `body` and names `media/image1.png` as relationship
/// `rId1`.
fn docx(body: &str) -> Vec<u8> {
    typed_docx(body, "image/png")
}

/// The DOCX of [`docx`], whose content types give PNG files type `png`.
fn typed_docx(body: &str, png: &str) -> Vec<u8> {
    let document = format!(
        concat!(
            r#"<w:document xmlns:w="{w}" "#,
            r#"xmlns:wp="http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing" "#,
            r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#,
            r#"xmlns:pic="http://schemas.openxmlformats.org/drawingml/2006/picture" "#,
            r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
            r#"<w:body>{body}</w:body></w:document>"#
        ),
        w = W,
        body = body
    );
    let types = format!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="{png}"/><Default Extension="xml" ContentType="application/xml"/></Types>"#
    );
    zip(&[
        Entry::stored("[Content_Types].xml", types.as_bytes()),
        Entry::stored(
            "_rels/.rels",
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        Entry::deflated("word/document.xml", document.as_bytes()),
        Entry::stored(
            "word/_rels/document.xml.rels",
            br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#,
        ),
        Entry::stored("word/media/image1.png", &lying_png(1, 1, None)),
    ])
}

/// A header that names two billion pixels on each side is read for its size, never
/// decoded: inserting the picture allocates about its bytes. Its size follows the header,
/// at a given width or at 96 DPI, and one past what DrawingML holds is refused.
#[test]
fn a_picture_declaring_a_vast_size_is_never_decoded() {
    let _alone = alone();
    let side = i32::MAX as u32;
    let bytes = docx(r#"<w:p><w:r><w:t>Seal</w:t></w:r></w:p>"#);
    let mut document = Document::open(bytes).expect("opens");
    let vast = lying_png(side, side, None);
    bounded(1 << 20, || {
        let wide = Picture::new(vast.clone()).with_width(100.0);
        document
            .insert_picture(&"p1".parse().expect("an address"), "Seal", &wide)
            .expect("inserts at a width");
        document
            .insert_picture(
                &"p1".parse().expect("an address"),
                "Seal",
                &Picture::new(vast),
            )
            .expect("inserts at its declared size");
    });
    let saved = document.save().expect("saves");
    let main = Document::open(saved).expect("reopens");
    drop(main);

    // At one pixel per metre, two billion pixels are two million kilometres.
    let mut document =
        Document::open(docx(r#"<w:p><w:r><w:t>Seal</w:t></w:r></w:p>"#)).expect("opens");
    let error = document
        .insert_picture(
            &"p1".parse().expect("an address"),
            "Seal",
            &Picture::new(lying_png(side, 1, Some(1))),
        )
        .expect_err("refused");
    assert!(
        matches!(error, EditError::InvalidPictureSize { .. }),
        "{error:?}"
    );
}

/// The picture a replacement names is found by reading the block's paragraphs one at a
/// time and parsing only those that name a picture element: a table of ten thousand rows
/// with the picture in its last cell is searched within a fraction of its XML. Holding the
/// block's XML would take its size, a tree of it fifteen times that.
#[test]
fn a_picture_at_the_end_of_a_large_table_is_found_one_paragraph_at_a_time() {
    let _alone = alone();
    let mut body = String::from("<w:tbl>");
    for index in 0..10_000 {
        body.push_str(&format!(
            r#"<w:tr><w:tc><w:p><w:r><w:t xml:space="preserve">Row {index} of the price list, with some words</w:t></w:r></w:p></w:tc></w:tr>"#
        ));
    }
    body.push_str(concat!(
        r#"<w:tr><w:tc><w:p><w:r><w:drawing><wp:inline><wp:extent cx="9525" cy="9525"/>"#,
        r#"<wp:docPr id="1" name="Picture 1"/><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture">"#,
        r#"<pic:pic><pic:blipFill><a:blip r:embed="rId1"/></pic:blipFill><pic:spPr><a:xfrm><a:ext cx="9525" cy="9525"/></a:xfrm></pic:spPr></pic:pic>"#,
        r#"</a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl>"#
    ));
    let budget = body.len() / 4;
    let mut document = Document::open(docx(&body)).expect("opens");
    drop(body);
    let replacement = lying_png(2, 1, None);
    bounded(budget, || {
        document
            .replace_picture(&"t1".parse().expect("an address"), 0, replacement)
            .expect("replaces");
    });
    let saved = Package::open(document.save().expect("saves")).expect("reopens");
    let main = saved.read_part("word/document.xml").expect("reads");
    let main = String::from_utf8(main).expect("UTF-8");
    assert!(main.ends_with(r#"<a:ext cx="9525" cy="4763"/></a:xfrm></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:inline></w:drawing></w:r></w:p></w:tc></w:tr></w:tbl></w:body></w:document>"#));
}

/// A batch keeps the names it gives pictures in its journal and follows its own edits, so
/// that a picture costs about the same however many came before it: 1,500 pictures, one in
/// each paragraph, are inserted within the deadline and the budget of an open. Reading the
/// drawing ids of every paragraph the batch had edited and listing every part and
/// relationship for each picture took 31 s here in an unoptimized build.
#[test]
fn a_batch_of_many_pictures_is_applied_in_time() {
    many_pictures("image/png");
}

/// The batch of [`a_batch_of_many_pictures_is_applied_in_time`] into a document whose
/// content types give PNG files another type, so that every picture adds an `Override`:
/// the batch splices each into the content types part it keeps. Writing the part whole
/// for each picture, and keeping every version for undo, held 81 MiB in a release build.
#[test]
fn a_batch_of_pictures_overriding_their_type_is_applied_in_time() {
    many_pictures("image/x-png");
}

/// Inserts 1,500 pictures, one in each paragraph, into a document whose content types
/// give PNG files type `png`, within the deadline and the budget of an open.
fn many_pictures(png: &str) {
    let _alone = alone();
    let count = 1_500;
    let body: String = (1..=count)
        .map(|index| format!("<w:p><w:r><w:t>Figure {index}.</w:t></w:r></w:p>"))
        .collect();
    let bytes = typed_docx(&body, png);
    let picture = Picture::new(lying_png(1, 1, None)).with_width(10.0);
    let edits: Vec<Edit> = (1..=count)
        .map(|index| {
            let address = format!("p{index}").parse().expect("an address");
            Edit::insert_picture(address, format!("Figure {index}."), picture.clone())
        })
        .collect();
    let mut document = Document::open(bytes).expect("opens");
    let base = document.revision();
    bounded(BUDGET, || document.apply(base, &edits)).expect("applies");
    // The document had `media/image1.png` as `rId1` and no drawing: the pictures take the
    // numbers after them in the order of the batch.
    let package = Package::open(document.save().expect("saves")).expect("reopens");
    let last = count + 1;
    assert!(
        package
            .read_part(&format!("word/media/image{last}.png"))
            .is_ok()
    );
    let relationships = package
        .read_part("word/_rels/document.xml.rels")
        .expect("the relationships part");
    let relationships = String::from_utf8(relationships).expect("UTF-8");
    assert_eq!(relationships.matches("<Relationship ").count(), last);
    assert!(relationships.ends_with(&format!(
        r#"<Relationship Id="rId{last}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image{last}.png"/></Relationships>"#
    )));
    let types = package
        .read_part("[Content_Types].xml")
        .expect("the content types part");
    let types = String::from_utf8(types).expect("UTF-8");
    let overrides = if png == "image/png" { 0 } else { count };
    assert_eq!(types.matches("<Override ").count(), overrides);
    if overrides > 0 {
        assert!(types.ends_with(&format!(
            r#"<Override PartName="/word/media/image{last}.png" ContentType="image/png"/></Types>"#
        )));
    }
    let main = package.read_part("word/document.xml").expect("reads");
    let main = String::from_utf8(main).expect("UTF-8");
    assert_eq!(main.matches("<wp:docPr ").count(), count);
    assert!(main.contains(&format!(
        r#"<wp:docPr id="{count}" name="Picture {count}"/>"#
    )));
    assert!(main.contains(&format!(
        r#"<pic:cNvPr id="{count}" name="image{last}.png"/>"#
    )));
}
