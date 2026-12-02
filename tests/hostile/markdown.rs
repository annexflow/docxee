//! Markdown costs what its text costs: a long text is refused before it is parsed, the
//! writer stops at the part limit, and no construct makes the output grow faster than the
//! text, deepen the XML or repeat work per use.

use docxee::{Document, Limits, OpenError};

use crate::{alone, bounded};

/// Parsing holds up to about 150 times the text, so a text twice the limit would cost this
/// test far more than its budget if it were parsed.
#[test]
fn a_text_longer_than_the_limit_is_refused_before_it_is_parsed() {
    let _alone = alone();
    let markdown = "*a* ".repeat(128 * 1024);
    let error = bounded(1 << 20, || Document::from_markdown(&markdown)).expect_err("refused");
    assert!(
        matches!(error, OpenError::MarkdownTooLarge { size, limit, .. }
            if size == 2 * limit && limit == Limits::DEFAULT_MAX_MARKDOWN_BYTES),
        "{error:?}"
    );
    assert_eq!(error.code(), "markdown_too_large");
}

/// A writer that checked the size only at the end would hold the whole part first, and
/// report its whole size.
#[test]
fn the_writer_stops_at_the_part_limit() {
    let _alone = alone();
    let markdown = "*a*\n\n".repeat(20_000);
    let limit = 64 << 10;
    let limits = Limits::default().with_max_part_bytes(limit);
    let error = bounded(32 << 20, || {
        Document::from_markdown_with_limits(&markdown, &limits)
    })
    .expect_err("refused");
    assert!(
        matches!(&error, OpenError::PartTooLarge { name, size, .. }
            if name == "word/document.xml" && *size > limit && *size < limit + 1024),
        "{error:?}"
    );
}

/// The parser pads a short row up to a bound of its own; a writer that padded every row to
/// the header's width again made this text of 160 kilobytes a part of tens of gigabytes.
#[test]
fn a_wide_header_over_many_short_rows_costs_its_text() {
    let _alone = alone();
    let columns = 20_000;
    let mut markdown = format!("|{}\n|{}\n", "a|".repeat(columns), "-|".repeat(columns));
    markdown.push_str(&"|x|\n".repeat(columns));
    let document = bounded(96 << 20, || Document::from_markdown(&markdown)).expect("written");
    let saved = document.save().expect("saved");
    assert!(saved.len() < 4 << 20, "{} bytes", saved.len());
}

/// Every use of a link looks its address up. The parser stops expanding references once
/// they reach the length of the text, and an address past two kilobytes is no link at
/// all, so neither the lookups nor the relationships grow with the uses of a long one.
#[test]
fn a_long_address_used_many_times_is_no_link() {
    let _alone = alone();
    let markdown = format!(
        "[a]: https://example.com/{}\n\n{}",
        "a".repeat(256 * 1024),
        "[a] ".repeat(20_000)
    );
    // Longer than the default limit on the text, which this test is not about.
    let limits = Limits::default().with_max_markdown_bytes(1 << 20);
    let document = bounded(64 << 20, || {
        Document::from_markdown_with_limits(&markdown, &limits)
    })
    .expect("written");
    assert!(document.text().starts_with("a a "));
    let relationships = document
        .package()
        .read_part("word/_rels/document.xml.rels")
        .expect("the relationships part");
    assert!(!String::from_utf8_lossy(&relationships).contains("hyperlink"));
}

/// Nesting that deepened the XML would pass the reader's depth limit with a short text.
#[test]
fn deep_nesting_writes_shallow_xml() {
    let _alone = alone();
    for markdown in [
        format!("{}deep", "> ".repeat(50_000)),
        format!("{}deep", "- ".repeat(50_000)),
        format!("{}deep{}", "*".repeat(50_000), "*".repeat(50_000)),
    ] {
        let document = bounded(64 << 20, || Document::from_markdown(&markdown)).expect("written");
        assert!(document.text().ends_with("deep"));
    }
}
