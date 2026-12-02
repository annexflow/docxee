//! Pictures at the edges of what an edit may change: ids that other content already names,
//! files a picture names besides its own, extents that disagree, an anchor across hidden
//! text, the stories whose drawing ids a new one must pass, and the parts a replacement
//! leaves behind.

use docxee::{Boundary, Document, EditError, Picture, Revision};

use crate::compare;
use crate::pictures::{
    DRAWING_NAMESPACES, HEADER, W, address, assert_unchanged, docx, image_relationship, inline,
    jpeg, png, text, zip,
};

/// `bytes` with part `name` changed by `change`.
fn with_changed(bytes: &[u8], name: &str, change: impl Fn(String) -> String) -> Vec<u8> {
    let parts = compare::parts(bytes);
    let changed = change(text(&parts[name]));
    zip(&parts
        .iter()
        .map(|(part, bytes)| {
            let bytes = if part == name {
                changed.as_bytes()
            } else {
                bytes.as_slice()
            };
            (part.as_str(), bytes)
        })
        .collect::<Vec<_>>())
}

/// A reference that names no relationship, such as a broken picture or link, keeps naming
/// none: a new relationship takes a number above every `rId<n>` the main part refers to,
/// under whatever prefix and in either conformance, ignoring ASCII case. An attribute of
/// another namespace that only looks like an id does not count.
#[test]
fn a_new_relationship_never_takes_an_id_a_broken_reference_names() {
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
            r#"<w:p><w:r>{}</w:r></w:p>"#,
            r#"<w:p><w:hyperlink r:id="rId2"><w:r><w:t>link</w:t></w:r></w:hyperlink></w:p>"#,
            r#"<w:p xmlns:q="http://purl.oclc.org/ooxml/officeDocument/relationships">"#,
            r#"<w:hyperlink q:id="RID4"><w:r><w:t>strict</w:t></w:r></w:hyperlink></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="rId50"/></w:pPr></w:p>"#
        ),
        inline("rId1", 1, (9525, 9525))
    );
    let bytes = docx(&body, "", &[]);
    let mut document = Document::open(bytes).expect("opens");
    document
        .insert_picture(&address("p1"), "One", &Picture::new(png(1, 1, None)))
        .expect("inserts");
    let saved = compare::parts(&document.save().expect("saves"));
    let main = text(&saved["word/document.xml"]);
    assert!(main.contains(r#"<a:blip r:embed="rId5"/>"#), "{main}");
    assert!(main.contains(r#"<a:blip r:embed="rId1"/>"#), "{main}");
    let relationships = text(&saved["word/_rels/document.xml.rels"]);
    assert!(
        relationships.contains(&image_relationship("rId5", "media/image1.png")),
        "{relationships}"
    );

    // A picture that shares its relationship gets one of its own on replacement, and the
    // same rule picks its id.
    let shared = docx(
        &format!(
            r#"<w:p><w:r>{}</w:r><w:r>{}</w:r></w:p><w:p><w:hyperlink r:id="rId7"/></w:p>"#,
            inline("rId1", 1, (9525, 9525)),
            inline("rId1", 2, (9525, 9525))
        ),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let mut document = Document::open(shared).expect("opens");
    document
        .replace_picture(&address("p1"), 1, png(1, 1, Some(3780)))
        .expect("replaces");
    let saved = compare::parts(&document.save().expect("saves"));
    assert!(text(&saved["word/document.xml"]).contains(r#"<a:blip r:embed="rId8"/>"#));
}

/// Word writes an SVG picture as a PNG blip that names the SVG file in an extension, and
/// shows the SVG: replacing the PNG alone would change nothing a reader sees, so it is
/// refused. An extension that names no file, as Word writes on most pictures, is no
/// obstacle.
#[test]
fn a_blip_that_names_another_file_is_not_replaced() {
    let svg = concat!(
        r#"<a:blip r:embed="rId1"><a:extLst><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}">"#,
        r#"<asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="rId2"/>"#,
        r#"</a:ext></a:extLst></a:blip>"#
    );
    let local_dpi = concat!(
        r#"<a:blip r:embed="rId1"><a:extLst><a:ext uri="{28A0092B-C50C-407E-A947-70E740481C1C}">"#,
        r#"<a14:useLocalDpi xmlns:a14="http://schemas.microsoft.com/office/drawing/2010/main" val="0"/>"#,
        r#"</a:ext></a:extLst></a:blip>"#
    );
    let blip = r#"<a:blip r:embed="rId1"/>"#;
    let picture = inline("rId1", 1, (9525, 9525));
    let bytes = docx(
        &format!(
            "<w:p><w:r>{}</w:r></w:p><w:p><w:r>{}</w:r></w:p>",
            picture.replace(blip, svg),
            picture.replace(blip, local_dpi)
        ),
        &[
            image_relationship("rId1", "media/image1.png"),
            r#"<Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image2.svg"/>"#.to_owned(),
        ]
        .concat(),
        &[
            ("word/media/image1.png", &png(1, 1, None)),
            ("word/media/image2.svg", b"<svg/>"),
        ],
    );
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let error = document
        .replace_picture(&address("p1"), 0, png(2, 2, None))
        .expect_err("refused");
    assert!(
        matches!(error, EditError::UnreplaceablePicture { ref message, .. } if message.contains("another file")),
        "{error}"
    );
    assert_unchanged(&document, Revision::from(0));
    document
        .replace_picture(&address("p2"), 0, png(2, 2, None))
        .expect("replaces");
}

/// The extent of a picture's frame and of its shape are the same as Word writes them. When
/// they differ, no one height keeps a new file unstretched in both, so the replacement is
/// refused.
#[test]
fn extents_that_disagree_refuse_a_replacement() {
    let picture = inline("rId1", 1, (9525, 19050)).replace(
        r#"<a:ext cx="9525" cy="19050"/>"#,
        r#"<a:ext cx="19050" cy="9525"/>"#,
    );
    let bytes = docx(
        &format!("<w:p><w:r>{picture}</w:r></w:p>"),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 2, None))],
    );
    let mut document = Document::open(bytes).expect("opens");
    let error = document
        .replace_picture(&address("p1"), 0, png(2, 4, None))
        .expect_err("refused");
    assert!(
        matches!(error, EditError::UnreplaceablePicture { ref message, .. } if message.contains("different extents")),
        "{error}"
    );
    assert_unchanged(&document, Revision::from(0));
}

/// A picture goes after the text it names, and that text may not span hidden text or the
/// code of a field, as no edit may: the caller names text it cannot see whole. Across the
/// end of a field it may, since the field's result is text like any other.
#[test]
fn an_anchor_may_not_span_hidden_text_or_a_field_code() {
    let body = concat!(
        r#"<w:p><w:r><w:t>ab</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>SECRET</w:t></w:r>"#,
        r#"<w:r><w:t>cd</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">Page </w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> PAGE </w:instrText></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>5</w:t></w:r>"#,
        r#"<w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> of</w:t></w:r></w:p>"#
    );
    let bytes = docx(body, "", &[]);
    let picture = Picture::new(png(1, 1, None));
    for (block, after, boundary) in [
        ("p1", "abcd", Boundary::HiddenText),
        ("p2", "Page 5", Boundary::Field),
    ] {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let error = document
            .insert_picture(&address(block), after, &picture)
            .expect_err("refused");
        assert!(
            matches!(error, EditError::CutsBoundary { boundary: cut, .. } if cut == boundary),
            "{after}: {error:?}"
        );
        assert_unchanged(&document, Revision::from(0));
    }
    let mut document = Document::open(bytes).expect("opens");
    for (block, after) in [("p1", "cd"), ("p2", "5 of")] {
        document
            .insert_picture(&address(block), after, &picture)
            .unwrap_or_else(|error| panic!("{after}: {error}"));
    }
}

/// When a replacement leaves the old media part unnamed and removes it, an `Override` that
/// gave it a content type goes too, and every other byte of the content types part stays.
#[test]
fn a_removed_media_part_takes_its_override_along() {
    let override_element =
        r#"<Override PartName="/word/media/image1.png" ContentType="image/png"/>"#;
    let original = docx(
        &format!("<w:p><w:r>{}</w:r></w:p>", inline("rId1", 1, (9525, 9525))),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let bytes = with_changed(&original, "[Content_Types].xml", |types| {
        types.replace("</Types>", &format!("{override_element}</Types>"))
    });
    let before = text(&compare::parts(&original)["[Content_Types].xml"]);
    let mut document = Document::open(bytes).expect("opens");
    document
        .replace_picture(&address("p1"), 0, jpeg(1, 1))
        .expect("replaces");
    let saved = compare::parts(&document.save().expect("saves"));
    assert!(!saved.contains_key("word/media/image1.png"));
    assert_eq!(
        text(&saved["[Content_Types].xml"]),
        before.replace(
            "</Types>",
            r#"<Default Extension="jpeg" ContentType="image/jpeg"/></Types>"#
        )
    );
}

/// A new drawing id is larger than every one of the headers, footers, notes and comments.
/// A story whose relationship is external, or names the main part, is not read: the part
/// it seems to name is not a story of the document.
#[test]
fn a_new_drawing_id_passes_those_of_every_story() {
    let story_part = |root: &str, drawing: u32| {
        format!(
            r#"<w:{root} xmlns:w="{W}" {DRAWING_NAMESPACES}><w:p><w:r>{}</w:r></w:p></w:{root}>"#,
            inline("rId1", drawing, (9525, 9525))
        )
    };
    let unread = story_part("hdr", 99);
    for (kind, root) in [
        ("header", "hdr"),
        ("footer", "ftr"),
        ("footnotes", "footnotes"),
        ("endnotes", "endnotes"),
        ("comments", "comments"),
    ] {
        let story = story_part(root, 40);
        let base = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let relationships = format!(
            concat!(
                r#"<Relationship Id="rId1" Type="{base}/{kind}" Target="story.xml"/>"#,
                r#"<Relationship Id="rId2" Type="{HEADER}" Target="unread.xml" TargetMode="External"/>"#,
                r#"<Relationship Id="rId3" Type="{HEADER}" Target="document.xml"/>"#
            ),
            base = base,
            kind = kind,
            HEADER = HEADER
        );
        let bytes = docx(
            r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#,
            &relationships,
            &[
                ("word/story.xml", story.as_bytes()),
                ("word/unread.xml", unread.as_bytes()),
            ],
        );
        let mut document = Document::open(bytes).expect("opens");
        document
            .insert_picture(&address("p1"), "One", &Picture::new(png(1, 1, None)))
            .unwrap_or_else(|error| panic!("{kind}: {error}"));
        let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
        assert!(
            main.contains(r#"<wp:docPr id="41" name="Picture 41"/>"#),
            "{kind}: {main}"
        );
    }
}

/// Drawing ids are unsigned 32-bit numbers, but a new one stays below 2^31, in case a
/// reader takes them as signed; past that, the insertion is refused.
#[test]
fn drawing_ids_stop_below_the_signed_32_bit_limit() {
    let bytes = docx(
        &format!(
            r#"<w:p><w:r><w:t>One</w:t></w:r><w:r>{}</w:r></w:p>"#,
            inline("rId1", 2_147_483_646, (9525, 9525))
        ),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let mut document = Document::open(bytes).expect("opens");
    let picture = Picture::new(png(1, 1, None));
    document
        .insert_picture(&address("p1"), "One", &picture)
        .expect("takes the last id");
    let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
    assert!(main.contains(r#"<wp:docPr id="2147483647""#), "{main}");
    let error = document
        .insert_picture(&address("p1"), "One", &picture)
        .expect_err("refused");
    assert!(
        matches!(error, EditError::UnusablePart { ref message, .. } if message.contains("drawing ids")),
        "{error}"
    );
    assert_eq!(document.revision(), Revision::from(1));
}

/// A cropped picture shows part of its file. The new file is cropped the same way, so the
/// height follows the aspect of the part shown: half of a 2 by 1 file is square.
#[test]
fn a_cropped_picture_takes_the_aspect_of_what_it_shows() {
    let picture = inline("rId1", 1, (9525, 2000))
        .replace("<a:stretch>", r#"<a:srcRect l="50000"/><a:stretch>"#);
    let bytes = docx(
        &format!("<w:p><w:r>{picture}</w:r></w:p>"),
        &image_relationship("rId1", "media/image1.png"),
        &[("word/media/image1.png", &png(1, 1, None))],
    );
    let mut document = Document::open(bytes).expect("opens");
    document
        .replace_picture(&address("p1"), 0, png(2, 1, None))
        .expect("replaces");
    let main = text(&compare::parts(&document.save().expect("saves"))["word/document.xml"]);
    assert!(
        main.contains(r#"<wp:extent cx="9525" cy="9525"/>"#),
        "{main}"
    );
    assert!(main.contains(r#"<a:srcRect l="50000"/>"#), "{main}");
}

/// An attribute takes a namespace only through a prefix. A document that binds the
/// relationships namespace only as the default namespace gets a prefix declared for it on
/// the drawing, so that the picture names its file, and reads back as a picture.
#[test]
fn a_default_namespace_binding_is_no_prefix_for_an_attribute() {
    let original = docx(r#"<w:p><w:r><w:t>One</w:t></w:r></w:p>"#, "", &[]);
    let bytes = with_changed(&original, "word/document.xml", |main| {
        main.replace(
            r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#,
            r#"xmlns="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#,
        )
    });
    let mut document = Document::open(bytes).expect("opens");
    document
        .insert_picture(&address("p1"), "One", &Picture::new(png(1, 1, None)))
        .expect("inserts");
    let saved = document.save().expect("saves");
    let main = text(&compare::parts(&saved)["word/document.xml"]);
    assert!(
        main.contains(
            r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#
        ),
        "{main}"
    );
    assert!(main.contains(r#"<a:blip r:embed="rId1"/>"#), "{main}");
    let mut reopened = Document::open(saved).expect("reopens");
    reopened
        .replace_picture(&address("p1"), 0, png(2, 2, None))
        .expect("the inserted picture counts");
}
