//! The package of a new document: the main part the writer fills, and the parts around it
//! that Word, LibreOffice and Pages need to open it.
//!
//! The package holds five parts: content types, the package relationship, the main part,
//! its relationships (the styles part and one per link address) and the styles part, which
//! sets the default font and defines `Normal` and the heading styles the text uses.

use std::io::{Cursor, Write as _};

use pulldown_cmark::Event;
use zip::ZipWriter;

use super::writer::{FIRST_LINK, Layout, Settings, Writer, Written};
use crate::xml::{Space, escape_attribute};
use crate::{ArchiveError, Limits, OpenError, ParagraphStyle, package};

const MAIN_PART: &str = "word/document.xml";
const MAIN_RELATIONSHIPS: &str = "word/_rels/document.xml.rels";

/// The width of an A4 page, in twentieths of a point.
const PAGE_WIDTH: u32 = 11906;
/// The left and right margins of the page: an inch.
const MARGIN: u32 = 1440;
/// The width the text takes between the margins.
pub(super) const TEXT_WIDTH: u32 = PAGE_WIDTH - 2 * MARGIN;

const DECLARATION: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n";

const DOCUMENT_START: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" "#,
    r#"xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships">"#,
    "<w:body>"
);

/// The section's page: A4, with margins of an inch.
const DOCUMENT_END: &str = concat!(
    r#"<w:sectPr><w:pgSz w:w="11906" w:h="16838"/>"#,
    r#"<w:pgMar w:top="1440" w:right="1440" w:bottom="1440" w:left="1440" "#,
    r#"w:header="708" w:footer="708" w:gutter="0"/></w:sectPr>"#,
    "</w:body></w:document>"
);

const CONTENT_TYPES: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
    r#"<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#,
    r#"<Default Extension="xml" ContentType="application/xml"/>"#,
    r#"<Override PartName="/word/document.xml" "#,
    r#"ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/>"#,
    r#"<Override PartName="/word/styles.xml" "#,
    r#"ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml"/>"#,
    "</Types>"
);

const PACKAGE_RELATIONSHIPS: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    r#"<Relationship Id="rId1" "#,
    r#"Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" "#,
    r#"Target="word/document.xml"/></Relationships>"#
);

/// The defaults of every run and paragraph, and `Normal`. The font is named: without one,
/// Word, LibreOffice and Quick Look take Times New Roman. Arial is on Windows and macOS,
/// covers Latin, Greek and Cyrillic, and LibreOffice replaces it with Liberation Sans, whose
/// metrics are the same.
const STYLES_START: &str = concat!(
    "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n",
    r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
    "<w:docDefaults><w:rPrDefault><w:rPr>",
    r#"<w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:eastAsia="Arial" w:cs="Arial"/>"#,
    r#"<w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:rPrDefault>"#,
    r#"<w:pPrDefault><w:pPr><w:spacing w:after="160" w:line="259" w:lineRule="auto"/>"#,
    "</w:pPr></w:pPrDefault></w:docDefaults>",
    r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal">"#,
    r#"<w:name w:val="Normal"/><w:qFormat/></w:style>"#
);

const HYPERLINK: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";

/// Writes the package of a new document from Markdown events, refusing, as opening would,
/// a main part or relationships part larger than `limits` allow. The writer stops at the
/// first event past the limit, so it never holds much more than the limit.
pub(super) fn write<'a>(
    events: impl Iterator<Item = Event<'a>>,
    limits: &Limits,
) -> Result<Vec<u8>, OpenError> {
    let mut heading = |level| {
        ParagraphStyle::heading(level)
            .expect("levels run from 1 to 6")
            .usual_id()
            .to_owned()
    };
    let settings = Settings {
        layout: Layout {
            strict: false,
            relative_tables: false,
        },
        first_link: FIRST_LINK,
        heading: &mut heading,
    };
    let mut writer = Writer::new(DOCUMENT_START, settings);
    for event in events {
        writer.event(event);
        check_size(MAIN_PART, writer.len(), limits)?;
        check_size(MAIN_RELATIONSHIPS, writer.links_len(), limits)?;
    }
    let Written {
        xml: mut document,
        links,
        headings,
    } = writer.finish();
    // Word expects a paragraph in an empty body and after a table that ends it.
    if document.len() == DOCUMENT_START.len() || document.ends_with("</w:tbl>") {
        document.push_str("<w:p/>");
    }
    document.push_str(DOCUMENT_END);
    check_size(MAIN_PART, document.len(), limits)?;
    let relationships = relationships(&links);
    let styles = styles(headings);
    zip(&[
        ("[Content_Types].xml", CONTENT_TYPES),
        ("_rels/.rels", PACKAGE_RELATIONSHIPS),
        (MAIN_PART, &document),
        (MAIN_RELATIONSHIPS, &relationships),
        ("word/styles.xml", &styles),
    ])
    .map_err(OpenError::Archive)
}

fn check_size(name: &str, size: usize, limits: &Limits) -> Result<(), OpenError> {
    let size = u64::try_from(size).unwrap_or(u64::MAX);
    if size > limits.max_part_bytes() {
        return Err(OpenError::PartTooLarge {
            name: name.to_owned(),
            size,
            limit: limits.max_part_bytes(),
        });
    }
    Ok(())
}

/// The main part's relationships: `rId1` to the styles part, then one per link address.
fn relationships(links: &[String]) -> String {
    let mut out = String::with_capacity(512 + links.iter().map(String::len).sum::<usize>());
    out.push_str(DECLARATION);
    out.push_str(
        r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
    );
    out.push_str(concat!(
        r#"<Relationship Id="rId1" "#,
        r#"Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" "#,
        r#"Target="styles.xml"/>"#
    ));
    for (index, url) in links.iter().enumerate() {
        out.push_str(r#"<Relationship Id="rId"#);
        out.push_str(&(index as u64 + FIRST_LINK).to_string());
        out.push_str(r#"" Type=""#);
        out.push_str(HYPERLINK);
        out.push_str(r#"" Target=""#);
        escape_attribute(&encode_target(url), &mut out);
        out.push_str(r#"" TargetMode="External"/>"#);
    }
    out.push_str("</Relationships>");
    out
}

/// An address as a relationship target: spaces, control characters and the ASCII
/// characters a URI may not hold are percent-encoded, and every other character, such as
/// a Cyrillic domain, is kept.
pub(crate) fn encode_target(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    for c in url.chars() {
        let encode = c <= ' '
            || matches!(
                c,
                '\u{7F}' | '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}'
            )
            || matches!(c, '\u{FFFE}' | '\u{FFFF}');
        if !encode {
            out.push(c);
            continue;
        }
        let mut bytes = [0; 4];
        for byte in c.encode_utf8(&mut bytes).bytes() {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

/// The styles part: the defaults, `Normal`, and the heading styles the text uses.
fn styles(headings: [bool; 6]) -> String {
    let mut out = String::from(STYLES_START);
    for (level, _) in (1..).zip(headings).filter(|(_, used)| *used) {
        let heading = ParagraphStyle::heading(level).expect("levels run from 1 to 6");
        out.push_str(&heading.definition(
            heading.usual_id(),
            Some("Normal"),
            Space::WordTransitional,
            false,
        ));
    }
    out.push_str("</w:styles>");
    out
}

fn zip(parts: &[(&str, &str)]) -> Result<Vec<u8>, ArchiveError> {
    let capacity = parts.iter().map(|(_, xml)| xml.len() / 4).sum::<usize>() + 4096;
    let mut zip = ZipWriter::new(Cursor::new(Vec::with_capacity(capacity)));
    for (name, xml) in parts {
        zip.start_file(*name, package::deflated())
            .map_err(ArchiveError::zip)?;
        zip.write_all(xml.as_bytes()).map_err(ArchiveError::io)?;
    }
    Ok(zip.finish().map_err(ArchiveError::zip)?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A raw space or quote in a target breaks the relationship for Word; a Cyrillic
    /// address written percent-encoded would show as codes in its tooltip.
    #[test]
    fn targets_encode_what_a_uri_cannot_hold_and_keep_the_rest() {
        assert_eq!(
            encode_target("https://пример.рф/a b?q=\"1\"&x=<y>\u{1}"),
            "https://пример.рф/a%20b?q=%221%22&x=%3Cy%3E%01"
        );
    }
}
