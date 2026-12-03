//! Rows cost what their bytes cost: a copy of a wide row follows the row's bytes and its
//! cells, not the namespaces in scope or how often its cells use them, a batch of thousands
//! of new rows holds their copies and little else, and an edit of a row of a very large
//! table streams the part up to the row once, however long the vertical merge it runs
//! through.

use docxee::{Address, Document, Edit, Limits, Package, Position};

use crate::archive::{Entry, docx_parts, zip};
use crate::{ALLOCATOR, alone, bounded};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

fn address(text: &str) -> Address {
    text.parse().expect("an address")
}

/// A package whose main part is `body` in a body under a root that declares only `w`.
fn package(body: &str) -> Vec<u8> {
    let xml = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )))
}

/// Bytes of the main part of a saved package.
fn main_part(saved: Vec<u8>) -> usize {
    Package::open(saved)
        .expect("opens")
        .read_part("word/document.xml")
        .expect("reads")
        .len()
}

/// The most a copy of a row may allocate at once, and hold once it is made, its template
/// kept for the next copy included: a multiple of the row's bytes, which bounds what a
/// copy reads, writes and declares, and bytes per cell, for the index entries of the cell
/// and its paragraph and the markup kept around the paragraph.
fn copy_budget(row: usize, cells: usize) -> (usize, usize) {
    (row * 8 + cells * 400, row * 9 / 2 + cells * 300)
}

/// A row of a hundred thousand cells under a root that declares thirty-three namespaces, as
/// Word's does, is copied from the part and again from the template kept, then saved,
/// within [`copy_budget`]: cells with nothing but an empty paragraph cost the most for
/// their bytes. Keeping every binding in scope with each copied property, and parsing each
/// in a wrapper that declared them all, peaked at 1.9 GiB and took seconds here.
#[test]
fn a_wide_row_is_copied_in_proportion_to_its_bytes_and_cells() {
    let _alone = alone();
    let mut root = format!(r#"<w:document xmlns:w="{W}""#);
    for index in 1..33 {
        root.push_str(&format!(
            r#" xmlns:ns{index}="http://schemas.microsoft.com/office/word/2026/wordml/{index}""#
        ));
    }
    let cells = 100_000;
    for cell in [
        "<w:tc><w:p/></w:tc>",
        "<w:tc><w:tcPr/><w:p><w:pPr/></w:p></w:tc>",
    ] {
        let row = format!("<w:tr>{}</w:tr>", cell.repeat(cells));
        let xml = format!("{root}><w:body><w:tbl>{row}</w:tbl><w:p/></w:body></w:document>");
        let bytes = zip(&docx_parts(Entry::deflated(
            "word/document.xml",
            xml.as_bytes(),
        )));
        let row = row.len();
        drop(xml);
        let (peak, kept) = copy_budget(row, cells);

        let mut document = Document::open(bytes).expect("opens");
        for copy in 1..=2 {
            let held = ALLOCATOR.allocated();
            let new = bounded(peak, || {
                document
                    .insert_row(&address("t1.r1"), Position::After)
                    .expect("copies the row")
            });
            assert_eq!(new.to_string(), "t1.r2", "{cell}, copy {copy}");
            let grown = ALLOCATOR.allocated() - held;
            assert!(grown < kept, "{cell}, copy {copy} holds {grown} bytes");
        }
        let saved = bounded(row, move || document.save().expect("saves"));
        let reopened = Document::open(saved).expect("reopens");
        let rows = reopened
            .blocks()
            .filter(|block| block.kind() == docxee::BlockKind::Row)
            .count();
        assert_eq!(rows, 3);
    }
}

/// A namespace that the template's row binds once and every cell uses is declared once on
/// the new row, whose bytes are then the row's: a 64 KiB name used by 900 cells, and a
/// 1 MiB name used by a thousand, are copied within [`copy_budget`]. Declaring it on each
/// cell's copied properties wrote 56 MiB for the first, and peaked at 3 GiB for the second.
/// A copy refused for the limits of the part keeps nothing, where the template it had
/// read stayed behind.
#[test]
fn a_namespace_the_cells_share_is_declared_once() {
    let _alone = alone();
    for (length, cells) in [(64 << 10, 900), (1 << 20, 1_000)] {
        let row = format!(
            r#"<w:tr xmlns:a="urn:{}">{}</w:tr>"#,
            "u".repeat(length),
            "<w:tc><w:tcPr><a:x/></w:tcPr><w:p/></w:tc>".repeat(cells)
        );
        let bytes = package(&format!("<w:tbl>{row}</w:tbl><w:p/>"));
        let main = main_part(bytes.clone());
        let row = row.len();
        let (peak, kept) = copy_budget(row, cells);

        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let held = ALLOCATOR.allocated();
        bounded(peak, || {
            document
                .insert_row(&address("t1.r1"), Position::After)
                .expect("copies the row")
        });
        let grown = ALLOCATOR.allocated() - held;
        assert!(grown < kept, "{length}: holds {grown} bytes");
        assert_eq!(main_part(document.save().expect("saves")), main + row);

        let limits = Limits::default().with_max_part_bytes((main + row / 2) as u64);
        let mut document = Document::open_with_limits(bytes, &limits).expect("opens");
        let held = ALLOCATOR.allocated();
        let error = bounded(peak, || {
            document
                .insert_row(&address("t1.r1"), Position::After)
                .expect_err("too large")
        });
        assert_eq!(error.code(), "unusable_part");
        drop(error);
        let grown = ALLOCATOR.allocated().saturating_sub(held);
        assert!(grown < 1024, "{length}: a refused copy holds {grown} bytes");
    }
}

/// What a copy declares on its properties from around their cells is held to the row's
/// bytes: a prefix bound one way on the row and another, with a 64 KiB name, around 900
/// cells would be declared on every one of them, and the copy is refused within
/// [`copy_budget`] before it is written, keeping nothing. A hundred thousand prefixes bound
/// on custom XML around a cell, five hundred to an element, would be pinned on a row
/// element that cannot hold them; bound around a paragraph inside the cell, they would be
/// declared on its properties, which cannot hold them either. Both copies are refused
/// within the deadline, where finding each prefix among those found before took a time
/// that grew with their square. Bound around a nested table, where its new row is written,
/// the same prefixes take no declaration, and the copy is the row's bytes again.
#[test]
fn a_copy_that_would_multiply_declarations_is_refused() {
    let _alone = alone();
    let row = format!(
        concat!(
            r#"<w:tr xmlns:a="urn:a"><w:tc><w:tcPr><a:x/></w:tcPr><w:p/></w:tc>"#,
            r#"<w:customXml w:element="e" xmlns:a="urn:{}">{}</w:customXml></w:tr>"#
        ),
        "u".repeat(64 << 10),
        "<w:tc><w:tcPr><a:x/></w:tcPr><w:p/></w:tc>".repeat(900)
    );
    let mut document =
        Document::open(package(&format!("<w:tbl>{row}</w:tbl><w:p/>"))).expect("opens");
    let held = ALLOCATOR.allocated();
    let (peak, _) = copy_budget(row.len(), 901);
    let error = bounded(peak, || {
        document
            .insert_row(&address("t1.r1"), Position::After)
            .expect_err("refused")
    });
    assert_eq!(error.code(), "malformed_block", "{error}");
    drop(error);
    let grown = ALLOCATOR.allocated().saturating_sub(held);
    assert!(grown < 1024, "a refused copy holds {grown} bytes");

    // Around the cell, the prefixes are pinned on the row; inside it, around its
    // paragraph, declared on the paragraph's properties.
    let (prefixes, each) = (100_000, 500);
    let wrappers = |open: &str, close: &str| {
        let mut xml = String::new();
        for wrapper in 0..prefixes / each {
            xml.push_str(r#"<w:customXml w:element="e""#);
            for prefix in wrapper * each..(wrapper + 1) * each {
                xml.push_str(&format!(r#" xmlns:p{prefix}="urn:{prefix}""#));
            }
            xml.push('>');
        }
        let uses: String = (0..prefixes)
            .map(|prefix| format!("<p{prefix}:x/>"))
            .collect();
        format!(
            "{xml}{open}{uses}{close}{}",
            "</w:customXml>".repeat(prefixes / each)
        )
    };
    for (row, code) in [
        (
            format!(
                "<w:tr>{}</w:tr>",
                wrappers("<w:tc><w:tcPr>", "</w:tcPr><w:p/></w:tc>")
            ),
            "unusable_part",
        ),
        (
            format!(
                "<w:tr><w:tc>{}</w:tc></w:tr>",
                wrappers("<w:p><w:pPr>", "</w:pPr></w:p>")
            ),
            "malformed_block",
        ),
    ] {
        let mut document =
            Document::open(package(&format!("<w:tbl>{row}</w:tbl><w:p/>"))).expect("opens");
        let error = bounded(row.len() * 12, || {
            document
                .insert_row(&address("t1.r1"), Position::After)
                .expect_err("refused")
        });
        assert_eq!(error.code(), code, "{error}");
    }

    // Bound around a nested table, where its row is written, the same prefixes take no
    // declaration: the copy is the row's bytes again.
    let cell = wrappers(
        "<w:tbl><w:tr><w:tc><w:tcPr>",
        "</w:tcPr><w:p/></w:tc></w:tr></w:tbl><w:p/>",
    );
    let xml = format!("<w:tbl><w:tr><w:tc>{cell}</w:tc></w:tr></w:tbl><w:p/>");
    let bytes = package(&xml);
    let main = main_part(bytes.clone());
    let mut document = Document::open(bytes).expect("opens");
    bounded(xml.len() * 12, || {
        document
            .insert_row(&address("t1.r1.c1.t1.r1"), Position::After)
            .expect("copies the row")
    });
    let row = xml.find("<w:tr><w:tc><w:tcPr>").map(|start| {
        let end = xml[start..].find("</w:tr>").expect("its end") + start;
        end + "</w:tr>".len() - start
    });
    assert_eq!(
        main_part(document.save().expect("saves")),
        main + row.expect("the nested row")
    );
}

/// Every declaration a copy writes counts against the row's bytes, so that a new row is at
/// most twice its template. Cells that each declare a 2,000-byte name both their
/// properties use, or a name of quotes pinned on the row and written six times longer
/// escaped, would make more, and are refused, keeping nothing. A row that rebinds a prefix
/// its place binds, to a name that takes all the room its cells' properties leave, and
/// cells that declare a name of quotes their properties use, are copied within
/// [`copy_budget`] at about twice their bytes: the first holds about four times them, its
/// template included.
#[test]
fn a_copys_declarations_are_held_to_the_rows_bytes() {
    let _alone = alone();
    let doubled = format!(
        r#"<w:tc xmlns:b="urn:{}"><w:tcPr><b:y/></w:tcPr><w:p><w:pPr><b:y/></w:pPr></w:p></w:tc>"#,
        "u".repeat(2000)
    );
    let quotes = "\"".repeat(100_000);
    for (row, cells) in [
        (format!("<w:tr>{}</w:tr>", doubled.repeat(300)), 300),
        (
            format!("<w:tr xmlns:b='{quotes}'><w:tc><w:tcPr><b:y/></w:tcPr><w:p/></w:tc></w:tr>"),
            1,
        ),
    ] {
        let mut document =
            Document::open(package(&format!("<w:tbl>{row}</w:tbl><w:p/>"))).expect("opens");
        let held = ALLOCATOR.allocated();
        let (peak, _) = copy_budget(row.len(), cells);
        let error = bounded(peak, || {
            document
                .insert_row(&address("t1.r1"), Position::After)
                .expect_err("refused")
        });
        assert_eq!(error.code(), "malformed_block", "{error}");
        drop(error);
        let grown = ALLOCATOR.allocated().saturating_sub(held);
        assert!(grown < 1024, "a refused copy holds {grown} bytes");
    }

    let cells = 100;
    let padding = "<w:shd/>".repeat(1000);
    let cell =
        format!(r#"<w:tc><w:tcPr>{padding}<a:x/></w:tcPr><w:p><w:pPr><a:x/></w:pPr></w:p></w:tc>"#);
    // Each property declares ` xmlns:a="urn:` and the name and `"`.
    let name = "v".repeat(cell.len() / 2 - r#" xmlns:a="urn:""#.len());
    let rebinding = format!(
        r#"<w:tbl xmlns:a="urn:place"><w:tr xmlns:a="urn:{name}">{}</w:tr></w:tbl><w:p/>"#,
        cell.repeat(cells)
    );
    let quoted = format!(
        r#"<w:tbl><w:tr>{}</w:tr></w:tbl><w:p/>"#,
        format!(
            r#"<w:tc xmlns:b='{}'><w:tcPr>{}<b:y/></w:tcPr><w:p><w:pPr><b:y/></w:pPr></w:p></w:tc>"#,
            "\"".repeat(500),
            "<w:shd/>".repeat(800)
        )
        .repeat(cells)
    );
    for body in [rebinding, quoted] {
        let row = body.find("<w:tr").expect("a row")..body.find("</w:tbl>").expect("its end");
        let row = row.len();
        let bytes = package(&body);
        let main = main_part(bytes.clone());
        let (peak, kept) = copy_budget(row, cells);
        let mut document = Document::open(bytes).expect("opens");
        let held = ALLOCATOR.allocated();
        bounded(peak, || {
            document
                .insert_row(&address("t1.r1"), Position::After)
                .expect("copies the row")
        });
        let grown = ALLOCATOR.allocated() - held;
        assert!(grown < kept, "holds {grown} bytes for a row of {row}");
        let saved = main_part(document.save().expect("saves")) - main;
        assert!(
            saved <= 2 * row,
            "a new row of {saved} bytes for a row of {row}"
        );
    }
}

/// Two thousand rows inserted in one batch, before and after a formatted row of two cells,
/// are found, copied and written one at a time: each holds its XML, about 300 bytes here,
/// and its index entries, about 900 bytes in all today, and saving takes under a mebibyte
/// more.
#[test]
fn a_batch_of_thousands_of_rows_holds_their_copies_and_little_else() {
    let _alone = alone();
    let row = concat!(
        r#"<w:tr w:rsidR="00A1"><w:trPr><w:cantSplit/><w:trHeight w:val="400"/></w:trPr>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/><w:shd w:val="clear" w:fill="EEEEEE"/></w:tcPr>"#,
        r#"<w:p w:rsidR="00A1"><w:pPr><w:jc w:val="center"/><w:rPr><w:b/></w:rPr></w:pPr><w:r><w:t>left</w:t></w:r></w:p></w:tc>"#,
        r#"<w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr>"#,
        r#"<w:p><w:r><w:t>right</w:t></w:r></w:p></w:tc></w:tr>"#,
    );
    let mut xml = format!(r#"<w:document xmlns:w="{W}"><w:body><w:tbl>{row}{row}</w:tbl>"#);
    for index in 0..10_000 {
        xml.push_str(&format!(
            r#"<w:p><w:r><w:t>Clause {index} of a long document.</w:t></w:r></w:p>"#
        ));
    }
    xml.push_str("</w:body></w:document>");
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let rows = 2_000;
    let edits: Vec<Edit> = (0..rows)
        .map(|index| {
            let position = if index % 2 == 0 {
                Position::Before
            } else {
                Position::After
            };
            Edit::insert_row(address("t1.r2"), position)
        })
        .collect();

    let mut document = Document::open(bytes).expect("opens");
    let saved = bounded(rows * 1024 + (3 << 19), move || {
        let base = document.revision();
        document.apply(base, &edits).expect("inserts every row");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    let text = reopened.text();
    assert!(text.starts_with("left\nright\n\n\n"), "{}", &text[..40]);
    let found = reopened
        .blocks()
        .filter(|block| block.kind() == docxee::BlockKind::Row)
        .count();
    assert_eq!(found, rows + 2);
}

/// Rows deep in a table of a hundred thousand, inside a vertical merge that runs down all
/// of them, are deleted and inserted one edit at a time within a quarter of the size of
/// the main part, saving included. Each edit streams the part up to its row and walks up
/// the merge once to its top, holding neither. The new row's paragraphs grow the index's
/// list of paragraphs by an eighth, 1.1 MiB here, where doubling it asked for 18.3 MiB at
/// once.
#[test]
fn rows_deep_in_a_very_large_merged_table_are_edited_one_stream_each() {
    let _alone = alone();
    let rows = 100_000;
    let mut xml = format!(r#"<w:document xmlns:w="{W}"><w:body><w:tbl>"#);
    for index in 1..=rows {
        let merge = if index == 1 {
            r#"<w:vMerge w:val="restart"/>"#
        } else {
            "<w:vMerge/>"
        };
        xml.push_str(&format!(
            r#"<w:tr><w:tc><w:tcPr>{merge}</w:tcPr><w:p/></w:tc><w:tc><w:p><w:r><w:t>{index}</w:t></w:r></w:p></w:tc></w:tr>"#
        ));
    }
    xml.push_str("</w:tbl><w:p/></w:body></w:document>");
    let budget = xml.len() / 4;
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);

    let mut document = Document::open(bytes).expect("opens");
    let saved = bounded(budget, move || {
        document
            .delete_block(&address("t1.r99999"))
            .expect("deletes a row the merge runs through");
        document
            .delete_block(&address("t1.r99999"))
            .expect("deletes the last row, where the merge ends");
        let error = document
            .delete_block(&address("t1.r1"))
            .expect_err("refused");
        assert_eq!(error.code(), "vertical_merge");
        let row = document
            .insert_row(&address("t1.r50000"), Position::Before)
            .expect("inserts a row the merge runs through");
        assert_eq!(row.to_string(), "t1.r50000");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    let top = reopened
        .blocks()
        .find_map(|block| block.grid())
        .expect("the first cell");
    assert_eq!(top.row_span(), rows - 1);
    let text = reopened.text();
    assert!(text.trim_end().ends_with("\n99997\n\n99998"));
    assert!(text.contains("\n49999\n\n\n\n50000\n"));
}
