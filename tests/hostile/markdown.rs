//! Markdown costs what its text costs: a long text is refused before it is parsed, the
//! writer stops at the part limit, and no construct makes the output grow faster than the
//! text, deepen the XML or repeat work per use.

use docxee::{Document, Limits, OpenError};

use crate::{BUDGET, alone, bounded};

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

/// A table of `columns` over `rows` rows of one cell each, then a blank line.
fn sparse_table(columns: usize, rows: usize) -> String {
    format!(
        "|{}\n|{}\n{}\n",
        "a|".repeat(columns),
        "-|".repeat(columns),
        "|x|\n".repeat(rows)
    )
}

/// The parser pads every short row with empty cells, up to 262,144 for each table, and
/// holds them all before the first event: sixty small tables, 240 KiB of text, held
/// 2.1 GiB. One table of 20,000 columns over 20,000 rows asked a writer that padded rows
/// itself for 400 million cells.
#[test]
fn tables_the_parser_would_pad_past_their_text_are_refused_before_parsing() {
    let _alone = alone();
    for markdown in [
        sparse_table(512, 512).repeat(60),
        sparse_table(20_000, 20_000),
    ] {
        let error = bounded(1 << 20, || Document::from_markdown(&markdown)).expect_err("refused");
        assert_eq!(error.code(), "markdown_tables_too_sparse", "{error}");
    }
}

/// Any text may pad up to 65,536 cells: written and opened, they fit the allocation cap of
/// an open and its deadline, though the text is two kilobytes.
#[test]
fn a_table_padded_up_to_the_floor_of_the_limit_is_written() {
    let _alone = alone();
    let markdown = sparse_table(256, 256);
    let document = bounded(BUDGET, || Document::from_markdown(&markdown)).expect("written");
    assert!(document.text().starts_with("a\na\n"));
    let saved = document.save().expect("saved");
    assert!(saved.len() < 256 << 10, "{} bytes", saved.len());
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
