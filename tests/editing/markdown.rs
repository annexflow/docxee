//! New documents written from Markdown: what each construct becomes, read back through the
//! public API and in the saved parts, the limits that bound the writer, and the edits the
//! result takes like any opened document.

use docxee::{Document, Format, Limits, OpenError, ParagraphStyle, Picture};

use crate::compare;
use crate::pictures::{address, png, text};

/// Every block of a document, cells and their paragraphs included, as address and text.
fn blocks(document: &Document) -> Vec<(String, String)> {
    document
        .blocks()
        .map(|block| (block.address().to_string(), block.text().into_owned()))
        .collect()
}

fn part(bytes: &[u8], name: &str) -> String {
    let parts = compare::parts(bytes);
    text(parts.get(name).unwrap_or_else(|| panic!("no part {name}")))
}

fn written(markdown: &str) -> (Document, Vec<u8>) {
    let document = Document::from_markdown(markdown).expect("the document is written");
    let saved = document.save().expect("the document saves");
    (document, saved)
}

fn pairs(expected: &[(&str, &str)]) -> Vec<(String, String)> {
    expected
        .iter()
        .map(|(address, text)| (address.to_string(), text.to_string()))
        .collect()
}

/// A construct that is lost, merged into its neighbour, or read back as other text shows
/// up here; the saved file reopens to the same blocks.
#[test]
fn every_construct_reads_back_as_its_text() {
    let (document, saved) = written(concat!(
        "# Lease agreement\n\n",
        "The landlord lets the **flat** for *eleven* months, ~~not~~ `twelve`.\n",
        "A soft break.  \nA hard break.\n\n",
        "3. Term\n4. Payment\n   - monthly\n\n",
        "> Quoted\n>\n> > nested\n\n",
        "```\nlet x = 1;\n```\n\n",
        "---\n\n",
        "| Payment | Sum |\n|---|---|\n| Rent | 50 000 |\n\n",
        "<div>raw</div>\n\n",
        "Договор аренды ![a picture](x.png)\n",
    ));
    let expected = pairs(&[
        ("p1", "Lease agreement"),
        (
            "p2",
            "The landlord lets the flat for eleven months, not twelve. A soft break.\nA hard break.",
        ),
        ("p3", "3. Term"),
        ("p4", "4. Payment"),
        ("p5", "\u{2022} monthly"),
        ("p6", "Quoted"),
        ("p7", "nested"),
        ("p8", "let x = 1;"),
        ("p9", ""),
        ("t1", "Payment\nSum\nRent\n50 000"),
        ("t1.r1", "Payment\nSum"),
        ("t1.r1.c1", "Payment"),
        ("t1.r1.c1.p1", "Payment"),
        ("t1.r1.c2", "Sum"),
        ("t1.r1.c2.p1", "Sum"),
        ("t1.r2", "Rent\n50 000"),
        ("t1.r2.c1", "Rent"),
        ("t1.r2.c1.p1", "Rent"),
        ("t1.r2.c2", "50 000"),
        ("t1.r2.c2.p1", "50 000"),
        ("p10", "<div>raw</div>"),
        ("p11", "Договор аренды a picture"),
    ]);
    assert_eq!(blocks(&document), expected);
    let reopened = Document::open(saved).expect("the saved file opens");
    assert_eq!(blocks(&reopened), expected);
}

/// A heading written with a style the styles part lacks shows as body text in Word, and
/// one whose name is not the built-in name makes `set_paragraph_style` add a second
/// definition. A style the text does not use has no definition.
#[test]
fn headings_take_built_in_styles_that_the_styles_part_defines() {
    let (mut document, saved) = written("# One\n\n### Three\n\nBody\n");
    let main = part(&saved, "word/document.xml");
    assert!(main.contains(r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr>"#));
    assert!(main.contains(r#"<w:p><w:pPr><w:pStyle w:val="Heading3"/></w:pPr>"#));
    let styles = part(&saved, "word/styles.xml");
    assert!(styles.contains(r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal">"#));
    for (id, name) in [("Heading1", "heading 1"), ("Heading3", "heading 3")] {
        assert!(
            styles.contains(&format!(
                r#"w:styleId="{id}"><w:name w:val="{name}"/><w:basedOn w:val="Normal"/>"#
            )),
            "{styles}"
        );
    }
    assert!(!styles.contains("Heading2"), "{styles}");

    let heading = ParagraphStyle::heading(1).expect("a level");
    document
        .set_paragraph_style(&address("p3"), heading)
        .expect("the body paragraph takes the style");
    let edited = document.save().expect("the document saves");
    assert_eq!(
        part(&edited, "word/styles.xml"),
        styles,
        "the style was found"
    );
    assert!(part(&edited, "word/document.xml").contains(concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Heading1"/></w:pPr><w:r>"#,
        r#"<w:t xml:space="preserve">Body</w:t>"#
    )));
}

/// A `javascript:` or `file:` link made clickable runs code or opens a local file; a
/// relationship per use bloats the part; a raw space in a target breaks the link. A picture
/// before a link leaves only its description, and the link is still one.
#[test]
fn links_to_the_web_and_mail_become_hyperlinks_and_others_keep_their_text() {
    let long = format!("https://example.com/{}", "a".repeat(2048));
    let (document, saved) = written(&format!(
        concat!(
            "![logo](logo.png) [web](https://example.com) [again](https://example.com) ",
            "[mail](mailto:someone@example.com) [secure](HTTPS://example.com/a?b=1&c=2) ",
            "[script](javascript:alert(1)) [file](file:///etc/passwd) [page](page.html) ",
            "[space](<https://example.com/a b>) [](https://example.com/bare) ",
            "[long]({long}) <https://example.com/auto>"
        ),
        long = long
    ));
    assert_eq!(
        document.text(),
        concat!(
            "logo web again mail secure script file page space https://example.com/bare long ",
            "https://example.com/auto"
        )
    );
    let relationships = part(&saved, "word/_rels/document.xml.rels");
    let targets: Vec<&str> = relationships
        .split(r#"Target=""#)
        .skip(1)
        .map(|rest| rest.split('"').next().expect("a closing quote"))
        .collect();
    assert_eq!(
        targets,
        [
            "styles.xml",
            "https://example.com",
            "mailto:someone@example.com",
            "HTTPS://example.com/a?b=1&amp;c=2",
            "https://example.com/a%20b",
            "https://example.com/bare",
            "https://example.com/auto",
        ]
    );
    assert_eq!(relationships.matches(r#"TargetMode="External""#).count(), 6);
    let main = part(&saved, "word/document.xml");
    let ids: Vec<&str> = main
        .split(r#"<w:hyperlink r:id=""#)
        .skip(1)
        .map(|rest| rest.split('"').next().expect("a closing quote"))
        .collect();
    assert_eq!(
        ids,
        ["rId2", "rId2", "rId3", "rId4", "rId5", "rId6", "rId7"]
    );
}

/// Text that reaches the part unescaped ends the paragraph or the part where it stands; a
/// control character makes every XML parser refuse the file.
#[test]
fn text_that_looks_like_markup_stays_text() {
    let (document, saved) = written("<w:p>not a tag</w:p> & \u{0}\u{1}\u{FFFF}zero");
    assert_eq!(document.text(), "<w:p>not a tag</w:p> & zero");
    let reopened = Document::open(saved).expect("the saved file opens");
    assert_eq!(reopened.text(), document.text());
}

/// Models break lines in table cells with `<br>`, the only way Markdown has there; written
/// as text, the tag showed in the document. A tag that only starts like it, and any other
/// HTML, stays text.
#[test]
fn a_line_break_tag_breaks_the_line_and_other_html_stays_text() {
    let (document, saved) = written(concat!(
        "| Terms |\n|---|\n| one<br>two<BR/>three<br />four |\n\n",
        "a<br>b <bra> <b>bold</b>\n",
    ));
    assert_eq!(
        blocks(&document),
        pairs(&[
            ("t1", "Terms\none\ntwo\nthree\nfour"),
            ("t1.r1", "Terms"),
            ("t1.r1.c1", "Terms"),
            ("t1.r1.c1.p1", "Terms"),
            ("t1.r2", "one\ntwo\nthree\nfour"),
            ("t1.r2.c1", "one\ntwo\nthree\nfour"),
            ("t1.r2.c1.p1", "one\ntwo\nthree\nfour"),
            ("p1", "a\nb <bra> <b>bold</b>"),
        ])
    );
    let main = part(&saved, "word/document.xml");
    assert_eq!(
        main.matches("&lt;br").count(),
        1,
        "only <bra> is text: {main}"
    );
    assert_eq!(main.matches("<w:br/>").count(), 4, "{main}");
}

/// Indentation alone made a quote look like the rest of a list item. A border out of the
/// schema's order, in `w:pPr` or in `w:pBdr`, makes Word refuse the file.
#[test]
fn a_quote_is_barred_and_what_follows_it_is_not() {
    let (_, saved) = written(concat!(
        "> ## Said\n>\n> text\n>\n> ---\n>\n",
        "> | a |\n> |---|\n> | b |\n\n",
        "after\n"
    ));
    let main = part(&saved, "word/document.xml");
    let bar = r#"<w:pBdr><w:left w:val="single" w:sz="18" w:space="8" w:color="A6A6A6"/>"#;
    let indent = r#"<w:ind w:left="360"/></w:pPr>"#;
    for expected in [
        format!(r#"<w:p><w:pPr><w:pStyle w:val="Heading2"/>{bar}</w:pBdr>{indent}"#),
        format!(r#"<w:p><w:pPr>{bar}</w:pBdr>{indent}<w:r><w:t xml:space="preserve">text"#),
        format!(
            r#"<w:p><w:pPr>{bar}<w:bottom w:val="single" w:sz="6" w:space="1" w:color="auto"/></w:pBdr>{indent}</w:p>"#
        ),
    ] {
        assert!(main.contains(&expected), "{expected}\n{main}");
    }
    assert_eq!(
        main.matches("<w:pBdr>").count(),
        3,
        "the cells of a quoted table and the paragraph after the quote take no bar: {main}"
    );
    assert!(main.contains(r#"<w:p><w:r><w:t xml:space="preserve">after"#));
}

/// Word reads a body without a paragraph, or one that ends with a table, as damaged.
#[test]
fn a_body_never_ends_without_a_paragraph() {
    for markdown in ["", " \n\n", "[unused]: https://example.com\n"] {
        let (document, saved) = written(markdown);
        assert_eq!(blocks(&document), pairs(&[("p1", "")]), "{markdown:?}");
        assert!(part(&saved, "word/document.xml").contains("<w:body><w:p/><w:sectPr>"));
    }
    let (_, saved) = written("| a |\n|---|\n| b |\n");
    assert!(part(&saved, "word/document.xml").contains("</w:tbl><w:p/><w:sectPr>"));
}

/// A tab inside `w:t` reads as a space in Word; the empty lines a code block ends with are
/// its content, while the line feed before the closing fence is not.
#[test]
fn code_keeps_its_lines_tabs_and_empty_lines() {
    let (document, saved) = written("```\nfn main() {\n\tx\n\n}\n\n```\n\n    indented\n");
    assert_eq!(
        blocks(&document),
        pairs(&[("p1", "fn main() {\n\tx\n\n}\n"), ("p2", "indented")])
    );
    let main = part(&saved, "word/document.xml");
    assert!(!main.contains('\t'), "{main}");
    assert!(main.contains("<w:tab/>"));
    assert!(main.contains(r#"<w:rFonts w:ascii="Courier New""#));
}

/// The marker of an item goes to its first paragraph only, an item without text still
/// shows it, and an ordered list counts from its own start.
#[test]
fn list_markers_count_from_the_start_and_lead_the_first_paragraph() {
    let (document, _) = written(concat!(
        "7. first\n\n   second paragraph\n8. ```\n   code\n   ```\n9.\n\n",
        "- # heading\n- > quote\n"
    ));
    assert_eq!(
        blocks(&document),
        pairs(&[
            ("p1", "7. first"),
            ("p2", "second paragraph"),
            ("p3", "8. "),
            ("p4", "code"),
            ("p5", "9. "),
            ("p6", "\u{2022} heading"),
            ("p7", "\u{2022} "),
            ("p8", "quote"),
        ])
    );
}

/// Nesting that deepened the XML would let a short text pass the depth limit of the
/// reader, and an indent that kept growing would push the text off the page.
#[test]
fn nesting_indents_up_to_a_bound_and_never_deepens_the_xml() {
    let markdown = format!("{}deep\n\n{}item\n", "> ".repeat(40), "- ".repeat(40));
    let limits = Limits::default().with_max_xml_depth(12);
    let document =
        Document::from_markdown_with_limits(&markdown, &limits).expect("the document opens");
    let saved = document.save().expect("the document saves");
    let main = part(&saved, "word/document.xml");
    assert!(main.contains(r#"<w:ind w:left="2880"/></w:pPr><w:r><w:t xml:space="preserve">deep"#));
    let indents: Vec<u32> = main
        .split(r#"<w:ind w:left=""#)
        .skip(1)
        .map(|rest| {
            rest.split('"')
                .next()
                .and_then(|n| n.parse().ok())
                .expect("a number")
        })
        .collect();
    assert_eq!(indents.iter().max(), Some(&2880), "{indents:?}");
}

/// Word joins two tables that touch into one, and shows a header that does not repeat
/// on the pages a long table runs over.
#[test]
fn tables_repeat_their_header_and_keep_their_alignment() {
    let (_, saved) = written(concat!(
        "| Left | Centre | Right |\n|:---|:---:|---:|\n| a | b | c |\n\n",
        "| Second |\n|---|\n| e |\n"
    ));
    let main = part(&saved, "word/document.xml");
    let header = main.find("<w:tr>").expect("a row");
    assert!(main[header..].starts_with("<w:tr><w:trPr><w:tblHeader/></w:trPr>"));
    assert_eq!(main.matches("<w:tblHeader/>").count(), 2, "one per table");
    for align in ["left", "center", "right"] {
        assert_eq!(
            main.matches(&format!(r#"<w:jc w:val="{align}"/>"#)).count(),
            2,
            "the header and the row of {align}"
        );
    }
    assert!(main.contains("</w:tbl><w:p/><w:tbl>"), "{main}");
}

/// The new document is a document like any other: its edits find the text, and a picture
/// takes a relationship id that no link of the text has.
#[test]
fn a_new_document_takes_the_edits_an_opened_one_does() {
    let mut document =
        Document::from_markdown("Sign [here](https://example.com) in **30 days**.\n")
            .expect("the document is written");
    document
        .replace_text(&address("p1"), "30 days", "15 days")
        .expect("the text is replaced");
    document
        .format_text(&address("p1"), "Sign", Format::new().bold(true))
        .expect("the text is formatted");
    document
        .insert_picture(&address("p1"), "15 days", &Picture::new(png(4, 2, None)))
        .expect("the picture is inserted");
    let saved = document.save().expect("the document saves");
    let reopened = Document::open(saved.as_slice()).expect("the saved file opens");
    assert_eq!(reopened.text(), "Sign here in 15 days.");
    let relationships = part(&saved, "word/_rels/document.xml.rels");
    assert_eq!(
        relationships.matches(r#"Id="rId2""#).count(),
        1,
        "{relationships}"
    );
    assert!(relationships.contains(r#"Id="rId3""#), "{relationships}");
}

/// A writer that ignored the limits would build a part the reader then refuses, holding
/// all of it first, and a document opened under other limits than the caller's would
/// pass checks the caller asked for.
#[test]
fn the_limits_bound_what_is_written() {
    let limits = Limits::default().with_max_part_bytes(4096);
    let error = Document::from_markdown_with_limits(&"word ".repeat(2000), &limits)
        .expect_err("the main part is too large");
    assert!(
        matches!(&error, OpenError::PartTooLarge { name, limit: 4096, .. } if name == "word/document.xml"),
        "{error}"
    );
    let links: String = (0..200)
        .map(|n| format!("[l](https://example.com/{n}) "))
        .collect();
    let error = Document::from_markdown_with_limits(&links, &limits.with_max_part_bytes(16384))
        .expect_err("the relationships are too large");
    assert!(
        matches!(&error, OpenError::PartTooLarge { name, .. } if name == "word/_rels/document.xml.rels"),
        "{error}"
    );
    Document::from_markdown_with_limits("word", &limits).expect("a short text fits");
    let error = Document::from_markdown_with_limits("word", &Limits::default().with_max_parts(4))
        .expect_err("the package has five parts");
    assert!(
        matches!(
            error,
            OpenError::TooManyParts {
                count: 5,
                limit: 4,
                ..
            }
        ),
        "{error}"
    );
}
