//! Hostile packages are refused quickly and within a fixed memory budget, packages that
//! two readers could read differently are refused, and large documents open within a small
//! multiple of their size.
//!
//! Every open runs under an allocation cap a little above what the test binary already
//! holds. Code that decompressed a bomb, built a tree for a deeply nested part or held a
//! tree of a whole large document would hit the cap, and the failed allocation aborts the
//! binary: the suite fails loudly instead of measuring after the fact.

mod archive;
mod container;
mod extract;
#[cfg(feature = "markdown")]
mod markdown;
mod markup;
mod pictures;
mod relationships;
mod rows;

use std::alloc::System;
use std::fmt::Write as _;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use cap::Cap;
use docxee::{BlockKind, Document, Edit, Limits, OpenError, Package, XmlError, extract_text};

use archive::{Entry, docx_parts, mebibytes_to_bytes, zip};

#[global_allocator]
static ALLOCATOR: Cap<System> = Cap::new(System, usize::MAX);

/// Memory an open may allocate on top of what is held when it starts.
const BUDGET: usize = 32 << 20;
/// Time an open may take. The slowest case takes under a second in an unoptimized build on
/// a fast laptop, so this leaves room for CI machines several times slower; the slow paths
/// it guards against took a minute.
const DEADLINE: Duration = Duration::from_secs(5);

/// Tests share the allocator, so each runs alone, building its input included.
fn alone() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Opens a document under the allocation cap and the deadline.
fn open_bounded(bytes: &[u8]) -> Result<Document, OpenError> {
    bounded(BUDGET, || Document::open(bytes))
}

/// Runs `work` allowed to allocate `budget` bytes above what is held when it starts, within
/// the deadline.
fn bounded<T>(budget: usize, work: impl FnOnce() -> T) -> T {
    let started = Instant::now();
    let result = capped(budget, work);
    let elapsed = started.elapsed();
    assert!(elapsed < DEADLINE, "took {elapsed:?}");
    result
}

/// Runs `work` under the allocation cap of [`bounded`] without its deadline, for an input
/// whose time follows its size and is no test of speed: scanning a part of tens of megabytes
/// takes seconds in an unoptimized build.
fn capped<T>(budget: usize, work: impl FnOnce() -> T) -> T {
    ALLOCATOR
        .set_limit(ALLOCATOR.allocated() + budget)
        .expect("the cap is above current usage");
    let result = work();
    ALLOCATOR.set_limit(usize::MAX).expect("the cap is lifted");
    result
}

fn document(body: &[u8]) -> Entry {
    Entry::stored("word/document.xml", body)
}

#[test]
fn generated_deflate_bombs_really_inflate() {
    let _alone = alone();
    let bytes = zip(&[Entry::honest_zeros("zeros.bin", 3)]);
    let limits = Limits::default().with_max_part_bytes(4 << 20);
    let package =
        Package::open_with_limits(bytes.as_slice(), &limits).expect("an honest entry opens");
    let zeros = package.read_part("zeros.bin").expect("the entry reads");
    assert_eq!(zeros.len(), 3 << 20);
    assert!(zeros.iter().all(|&byte| byte == 0));
}

#[test]
fn part_declaring_more_than_the_limit_is_refused_before_it_is_decompressed() {
    let _alone = alone();
    let bomb = Entry::zeros("word/document.xml", 512, mebibytes_to_bytes(512));
    let error = open_bounded(&zip(&docx_parts(bomb))).expect_err("refused");
    assert!(
        matches!(
            error,
            OpenError::PartTooLarge { ref name, size, limit, .. }
                if name == "word/document.xml" && size == 512 << 20 && limit == Limits::DEFAULT_MAX_PART_BYTES
        ),
        "{error:?}"
    );
}

#[test]
fn part_that_inflates_past_its_declared_size_is_cut_off_one_byte_later() {
    let _alone = alone();
    let liar = Entry::zeros("word/document.xml", 512, 1024);
    let error = open_bounded(&zip(&docx_parts(liar))).expect_err("refused");
    assert!(
        matches!(error, OpenError::CorruptPart { ref name, .. } if name == "word/document.xml"),
        "{error:?}"
    );
}

#[test]
fn parts_that_declare_too_much_together_are_refused() {
    let _alone = alone();
    let mut entries = docx_parts(document(b"<w:document/>"));
    for index in 0..5 {
        entries.push(Entry::zeros(
            &format!("word/media/image{index}.png"),
            60,
            mebibytes_to_bytes(60),
        ));
    }
    let error = open_bounded(&zip(&entries)).expect_err("refused");
    assert!(
        matches!(error, OpenError::PackageTooLarge { size, limit, .. }
            if size > 300 << 20 && limit == Limits::DEFAULT_MAX_TOTAL_BYTES),
        "{error:?}"
    );
}

#[test]
fn too_many_entries_are_refused_from_the_end_record() {
    let _alone = alone();
    let mut entries = docx_parts(document(b"<w:document/>"));
    for index in 0..5000 {
        entries.push(Entry::stored(&format!("customXml/item{index}.xml"), b""));
    }
    let error = open_bounded(&zip(&entries)).expect_err("refused");
    assert!(
        matches!(error, OpenError::TooManyParts { count: 5003, limit, .. } if limit == Limits::DEFAULT_MAX_PARTS),
        "{error:?}"
    );
}

#[test]
fn repeated_names_are_refused_exact_or_differing_in_case() {
    let _alone = alone();
    let shown = document(b"<w:document/>");
    let hidden = Entry::stored("word/document.xml", b"<w:document>hidden</w:document>");
    let mut entries = docx_parts(shown);
    entries.push(hidden);
    let error = open_bounded(&zip(&entries)).expect_err("refused");
    assert!(
        matches!(
            error,
            OpenError::DuplicateEntries {
                listed: 4,
                distinct: 3,
                ..
            }
        ),
        "{error:?}"
    );

    let mut entries = docx_parts(document(b"<w:document/>"));
    entries.push(Entry::stored("Word/Document.XML", b"<w:document/>"));
    let error = open_bounded(&zip(&entries)).expect_err("refused");
    assert!(
        matches!(error, OpenError::DuplicatePart { ref name, .. } if name == "Word/Document.XML"),
        "{error:?}"
    );
}

#[test]
fn deep_nesting_is_refused_before_a_tree_is_built() {
    let _alone = alone();
    let depth = 200_000;
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p>"#,
    );
    xml.push_str(&"<w:sdt><w:sdtContent>".repeat(depth));
    xml.push_str("<w:r><w:t>x</w:t></w:r>");
    xml.push_str(&"</w:sdtContent></w:sdt>".repeat(depth));
    xml.push_str("</w:p></w:body></w:document>");
    let error = open_bounded(&zip(&docx_parts(document(xml.as_bytes())))).expect_err("refused");
    assert!(
        matches!(error, OpenError::Xml { error: XmlError::TooDeep { limit, .. }, .. }
            if limit == Limits::DEFAULT_MAX_XML_DEPTH),
        "{error:?}"
    );
}

#[test]
fn entity_expansion_is_refused_with_the_document_type_declaration() {
    let _alone = alone();
    let mut xml =
        String::from(r#"<?xml version="1.0"?><!DOCTYPE w:document [<!ENTITY e0 "laugh">"#);
    for level in 1..10 {
        let previous = format!("&e{};", level - 1).repeat(10);
        xml.push_str(&format!(r#"<!ENTITY e{level} "{previous}">"#));
    }
    xml.push_str(
        r#"]><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:r><w:t>&e9;</w:t></w:r></w:p></w:body></w:document>"#,
    );
    let error = open_bounded(&zip(&docx_parts(document(xml.as_bytes())))).expect_err("refused");
    assert!(
        matches!(error, OpenError::Xml { ref name, error: XmlError::Dtd, .. } if name == "word/document.xml"),
        "{error:?}"
    );
}

#[test]
fn truncated_archive_is_refused() {
    let _alone = alone();
    let whole = zip(&docx_parts(document(
        br#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body/></w:document>"#,
    )));
    Document::open(whole.as_slice()).expect("the whole archive opens");
    let error = open_bounded(&whole[..whole.len() / 2]).expect_err("refused");
    assert!(matches!(error, OpenError::Archive(_)), "{error:?}");
}

/// A document is indexed by streaming, neither held whole nor as a tree: opening, editing
/// and saving stay within the size of its main part (about two thirds of it today). Holding the
/// part takes once its size, a tree of it about fifteen times.
#[test]
fn a_large_document_opens_edits_and_saves_within_the_size_of_its_xml() {
    let _alone = alone();
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml"><w:body>"#,
    );
    for index in 0..10_000 {
        xml.push_str(&format!(
            concat!(
                r#"<w:p w14:paraId="{index:08X}" w:rsidR="00A10001"><w:pPr><w:jc w:val="both"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/></w:rPr>"#,
                r#"<w:t xml:space="preserve">Clause {index}. The supplier shall deliver </w:t></w:r>"#,
                r#"<w:r><w:rPr><w:b/><w:sz w:val="22"/></w:rPr><w:t>within thirty days.</w:t></w:r></w:p>"#
            ),
            index = index
        ));
    }
    xml.push_str("</w:body></w:document>");
    let budget = xml.len();
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);

    let saved = bounded(budget, move || {
        let mut document = Document::open(bytes).expect("opens");
        document
            .replace_text(
                &"p5000".parse().expect("an address"),
                "Clause 4999.",
                "Clause 4999 (amended).",
            )
            .expect("replaces");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(
        reopened
            .block_text(&"p5000".parse().expect("an address"))
            .as_deref(),
        Some("Clause 4999 (amended). The supplier shall deliver within thirty days.")
    );
}

/// Deleting a block reads its bytes as they stream past and keeps a count per kind of
/// range, never the ids it meets: a table of bookmarked rows is deleted, and a paragraph
/// of fifty thousand bookmarks that end in the next one is refused, within half the size
/// of the main part, saving included (about 40% today). Keeping the ids took more.
#[test]
fn deleting_a_large_block_keeps_none_of_it() {
    let _alone = alone();
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>"#,
    );
    for index in 0..5_000 {
        xml.push_str(&format!(
            r#"<w:tr><w:tc><w:p><w:bookmarkStart w:id="{index}" w:name="row{index}"/><w:r><w:t>row {index}</w:t></w:r><w:bookmarkEnd w:id="{index}"/></w:p></w:tc></w:tr>"#
        ));
    }
    xml.push_str("</w:tbl><w:p>");
    for index in 5_000..55_000 {
        xml.push_str(&format!(
            r#"<w:bookmarkStart w:id="{index}" w:name="b{index}"/>"#
        ));
    }
    xml.push_str("<w:r><w:t>starts</w:t></w:r></w:p><w:p>");
    for index in 5_000..55_000 {
        xml.push_str(&format!(r#"<w:bookmarkEnd w:id="{index}"/>"#));
    }
    xml.push_str("</w:p><w:p/></w:body></w:document>");
    let budget = xml.len() / 2;
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);

    let saved = bounded(budget, move || {
        let mut document = Document::open(bytes).expect("opens");
        document
            .delete_block(&"t1".parse().expect("an address"))
            .expect("deletes the table");
        let error = document
            .delete_block(&"p1".parse().expect("an address"))
            .expect_err("refused");
        assert_eq!(error.code(), "cuts_bookmark");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    assert_eq!(reopened.text(), "starts\n\n");
}

/// Deleting or inserting a block looks up what the index flagged of the mark of the
/// paragraph before it, and reads nothing of that paragraph: next to paragraphs of twenty
/// thousand bookmarks, one whose mark is deleted and one whose mark is not, the edits are
/// refused and made within half the size of the main part, saving included. A tree of
/// either paragraph takes several times the whole main part.
#[test]
fn the_mark_before_a_block_is_read_without_its_paragraph() {
    let _alone = alone();
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for (mark, ids) in [
        (r#"<w:del w:id="100000" w:author="A"/>"#, 0..20_000),
        ("<w:b/>", 20_000..40_000),
    ] {
        write!(xml, "<w:p><w:pPr><w:rPr>{mark}</w:rPr></w:pPr>").expect("writes");
        for index in ids {
            write!(
                xml,
                r#"<w:bookmarkStart w:id="{index}" w:name="b{index}"/><w:bookmarkEnd w:id="{index}"/>"#
            )
            .expect("writes");
        }
        xml.push_str("<w:r><w:t>large</w:t></w:r></w:p><w:p><w:r><w:t>next</w:t></w:r></w:p>");
    }
    xml.push_str("<w:p/></w:body></w:document>");
    let budget = xml.len() / 2;
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);

    let saved = bounded(budget, move || {
        let mut document = Document::open(bytes).expect("opens");
        let at = |text: &str| text.parse().expect("an address");
        let error = document.delete_block(&at("p2")).expect_err("refused");
        assert_eq!(error.code(), "cuts_tracked_change");
        #[cfg(feature = "markdown")]
        {
            let error = document
                .insert_markdown(&at("p1"), docxee::Position::After, "Text")
                .expect_err("refused");
            assert_eq!(error.code(), "cuts_tracked_change");
        }
        document.delete_block(&at("p4")).expect("deletes");
        #[cfg(feature = "markdown")]
        document
            .insert_markdown(&at("p3"), docxee::Position::After, "Text")
            .expect("inserts");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    let inserted = if cfg!(feature = "markdown") {
        "Text\n"
    } else {
        ""
    };
    assert_eq!(reopened.text(), format!("large\nnext\nlarge\n{inserted}"));
}

/// A batch of fills reads the paragraphs it fills ahead, a window of about a mebibyte at a
/// time, and what a cell holds besides its blocks comes from the index: five thousand
/// fills of the empty cells of a 5 MiB table, whose blanks carry paragraph properties and
/// take two windows, apply within the deadline and the memory cap, in document order and
/// in the reverse. Reading the part up to each cell took 25 seconds in an unoptimized
/// build, and reading it for each fill past the first window 33 seconds.
#[test]
fn a_batch_of_fills_reads_ahead_a_window_at_a_time() {
    let _alone = alone();
    let rows = 5_000;
    let clause = "The supplier shall deliver the goods within thirty days. ".repeat(10);
    let blank = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="FormField"/>"#,
        r#"<w:spacing w:before="120" w:after="120" w:line="276" w:lineRule="auto"/>"#,
        r#"<w:ind w:left="113" w:right="113"/><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="Arial"/>"#,
        r#"<w:sz w:val="22"/><w:szCs w:val="22"/></w:rPr></w:pPr></w:p>"#,
    );
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>"#,
    );
    for row in 1..=rows {
        xml.push_str(&format!(
            r#"<w:tr><w:tc><w:p><w:r><w:t>{row}. {clause}</w:t></w:r></w:p></w:tc><w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr>{blank}</w:tc></w:tr>"#
        ));
    }
    xml.push_str("</w:tbl><w:p/></w:body></w:document>");
    assert!(rows * blank.len() > 1 << 20, "the blanks take two windows");
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let mut edits: Vec<Edit> = (1..=rows)
        .map(|row| {
            let cell = format!("t1.r{row}.c2").parse().expect("an address");
            Edit::fill_text(cell, format!("value {row}"))
        })
        .collect();

    for _ in ["in document order", "in the reverse"] {
        let saved = bounded(BUDGET, || {
            let mut document = Document::open(bytes.as_slice()).expect("opens");
            let base = document.revision();
            document.apply(base, &edits).expect("fills every cell");
            document.save().expect("saves")
        });
        let reopened = Document::open(saved).expect("reopens");
        let filled = reopened
            .blocks()
            .filter(|block| block.kind() == BlockKind::Cell && block.text().starts_with("value "))
            .count();
        assert_eq!(filled, rows);
        edits.reverse();
    }
}

/// A batch reads the part once for each window of the fills that come next in it, whatever
/// their order in the document: seven thousand blanks at the start of a 6 MiB part, filled
/// in a shuffled order and then one blank at the very end of the part, take less than
/// twice the time of the same fills in document order and less than the time of the
/// fills alone. Reading ahead in document order around each fill that missed, up to the
/// farthest planned paragraph that fit, took ten times as long as the batch in document
/// order in an unoptimized build, and longer than the fills alone.
#[test]
fn a_batch_of_fills_in_any_order_reads_the_part_once_for_each_window() {
    let _alone = alone();
    let blanks = 7_000;
    let texts = 20_000;
    let blank = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="FormField"/><w:spacing w:before="120" w:after="120"/>"#,
        r#"<w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial"/><w:sz w:val="22"/></w:rPr></w:pPr></w:p>"#,
    );
    let clause = "The supplier shall deliver the goods within thirty days. ".repeat(4);
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    xml.push_str(&blank.repeat(blanks));
    assert!(
        blanks * blank.len() > 1 << 20,
        "the blanks take two windows"
    );
    for index in 0..texts {
        xml.push_str(&format!(
            r#"<w:p><w:r><w:t>{index}. {clause}</w:t></w:r></w:p>"#
        ));
    }
    xml.push_str(blank);
    xml.push_str("</w:body></w:document>");
    assert!(xml.len() > 6 << 20);
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    // A fixed shuffle of the blanks, then the far one.
    let mut order: Vec<usize> = (1..=blanks).collect();
    let mut state = 0x9e37_79b9_7f4a_7c15_u64;
    for index in (1..order.len()).rev() {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let other = usize::try_from(state % (index as u64 + 1)).expect("an index");
        order.swap(index, other);
    }
    order.push(blanks + texts + 1);
    let fills = |order: &[usize]| -> Vec<Edit> {
        let address = |paragraph| format!("p{paragraph}").parse().expect("an address");
        order
            .iter()
            .map(|&paragraph| Edit::fill_text(address(paragraph), "x"))
            .collect()
    };
    let batch = |edits: &[Edit]| {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        let base = document.revision();
        let started = Instant::now();
        bounded(BUDGET, || document.apply(base, edits)).expect("fills every blank");
        started.elapsed()
    };

    let shuffled = batch(&fills(&order));
    let mut sorted = order.clone();
    sorted.sort_unstable();
    let in_order = batch(&fills(&sorted));
    assert!(
        shuffled < in_order * 2,
        "shuffled {shuffled:?}, in document order {in_order:?}"
    );
    // The fills alone, timed on the first hundred of the shuffled order.
    let sample = 100;
    let mut document = Document::open(bytes.as_slice()).expect("opens");
    let started = Instant::now();
    for &paragraph in &order[..sample] {
        let address = format!("p{paragraph}").parse().expect("an address");
        document.fill_text(&address, "x").expect("fills");
    }
    let alone = started.elapsed() / sample as u32 * order.len() as u32;
    assert!(shuffled < alone, "shuffled {shuffled:?}, alone {alone:?}");
}

/// What a batch reads ahead is bounded by what it may hold at once, not by the part: a
/// batch that names a hundred and sixty paragraphs that read as empty but hold 64 KiB of
/// alternate content each, 10 MiB in all, holds no more than a few mebibytes, where reading
/// every one of them ahead held the 10 MiB before the first fill was refused.
#[test]
fn a_batch_of_fills_holds_one_window_of_what_it_reads_ahead() {
    let _alone = alone();
    let count = 160;
    let filler = "lorem ipsum ".repeat((64 << 10) / 12);
    let mut xml = String::from(concat!(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#,
        r#" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006"><w:body>"#,
    ));
    for index in 0..count {
        xml.push_str(&format!(
            r#"<w:p><w:r><mc:AlternateContent><mc:Choice Requires="x"><w:t>{index} {filler}</w:t></mc:Choice></mc:AlternateContent></w:r></w:p>"#
        ));
    }
    xml.push_str("<w:p/></w:body></w:document>");
    assert!(xml.len() > 10 << 20);
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let mut document = Document::open(bytes).expect("opens");
    // The fill of the blank at the end comes first and is applied; the next is refused.
    let mut edits = vec![Edit::fill_text(
        format!("p{}", count + 1).parse().expect("an address"),
        "filled",
    )];
    edits.extend((1..=count).map(|index| {
        let paragraph = format!("p{index}").parse().expect("an address");
        Edit::fill_text(paragraph, "x")
    }));

    let base = document.revision();
    let error = bounded(4 << 20, || document.apply(base, &edits)).expect_err("refused");
    assert_eq!(error.code(), "cuts_alternate_content");
    assert!(!document.is_edited());
}

/// One fill of a cell checks the cell's paragraphs in one pass over the main part: a cell
/// of twenty thousand empty paragraphs after 3 MiB of text fills within the deadline,
/// where reading the part up to each paragraph took twenty thousand passes.
#[test]
fn one_fill_of_a_large_cell_reads_the_part_once() {
    let _alone = alone();
    let clause = "The supplier shall deliver the goods within thirty days. ".repeat(10);
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#,
    );
    for index in 0..5_000 {
        xml.push_str(&format!(
            r#"<w:p><w:r><w:t>{index}. {clause}</w:t></w:r></w:p>"#
        ));
    }
    xml.push_str("<w:tbl><w:tr><w:tc>");
    xml.push_str(&"<w:p/>".repeat(20_000));
    xml.push_str("</w:tc></w:tr></w:tbl><w:p/></w:body></w:document>");
    assert!(xml.len() > 3 << 20);
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);
    let cell = "t1.r1.c1".parse().expect("an address");

    let saved = bounded(BUDGET, || {
        let mut document = Document::open(bytes.as_slice()).expect("opens");
        document.fill_text(&cell, "Filled").expect("fills");
        document.save().expect("saves")
    });
    let reopened = Document::open(saved).expect("reopens");
    let text = reopened.block_text(&cell).expect("a cell");
    assert!(text.starts_with("Filled\n\n"), "{:?}", &text[..20]);
}

/// The parts of a minimal DOCX whose main part has a styles part.
fn styled_docx(body: &str, styles: &str) -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let document = format!(r#"<w:document xmlns:w="{W}"><w:body>{body}</w:body></w:document>"#);
    let styles = format!(r#"<w:styles xmlns:w="{W}">{styles}</w:styles>"#);
    let mut entries = docx_parts(Entry::stored("word/document.xml", document.as_bytes()));
    entries.push(Entry::stored(
        "word/_rels/document.xml.rels",
        br#"<?xml version="1.0"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
    ));
    entries.push(Entry::stored("word/styles.xml", styles.as_bytes()));
    zip(&entries)
}

/// Each style is resolved once: a chain of styles costs its length, not its length squared,
/// which for twenty thousand styles took seconds. A chain that comes to what an id naming
/// no style gets is not kept once resolved: the opened document holds under 64 KiB besides
/// its archive, where keeping every paragraph style held 0.9 MiB.
#[test]
fn a_long_chain_of_styles_resolves_in_linear_time() {
    let _alone = alone();
    let mut styles = String::new();
    for index in 0..20_000 {
        styles.push_str(&format!(
            r#"<w:style w:type="paragraph" w:styleId="s{index}"><w:basedOn w:val="s{}"/></w:style>"#,
            index + 1
        ));
    }
    let bytes = styled_docx(
        r#"<w:p><w:pPr><w:pStyle w:val="s0"/></w:pPr><w:r><w:t>text</w:t></w:r></w:p>"#,
        &styles,
    );
    let before = ALLOCATOR.allocated();
    let document = bounded(BUDGET, move || Document::open(bytes)).expect("opens");
    let held = ALLOCATOR.allocated() - before;
    assert!(
        held < 64 << 10,
        "the document holds {held} bytes besides its archive"
    );
    assert_eq!(document.text(), "text");
}

/// What styles cost follows what they say about hiding, not how many there are. A million
/// styles that set nothing and name no base, a styles part of 30 MB, are not kept: the
/// document's text is extracted, and the document opens, each within a quarter of a
/// mebibyte, the style that hides still read. Keeping every style took 203 MiB.
#[test]
fn a_million_styles_that_set_nothing_are_not_kept() {
    let _alone = alone();
    let mut styles = String::new();
    for index in 0..1_000_000 {
        write!(styles, r#"<w:style w:styleId="s{index}"/>"#).expect("a string accepts writes");
    }
    styles.push_str(
        r#"<w:style w:type="character" w:styleId="Secret"><w:rPr><w:vanish/></w:rPr></w:style>"#,
    );
    let bytes = styled_docx(
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="s999999"/></w:pPr><w:r><w:t>shown</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:rPr><w:rStyle w:val="Secret"/></w:rPr><w:t>hidden</w:t></w:r>"#,
            r#"<w:r><w:t>plain</w:t></w:r></w:p>"#
        ),
        &styles,
    );
    drop(styles);
    let budget = 256 << 10;

    let mut text = Vec::with_capacity(64);
    let extracted = capped(budget, || {
        extract_text(&bytes, &Limits::default(), &mut text)
    })
    .expect("extracts");
    assert_eq!(text, b"shown\nplain");
    assert!(extracted.has_hidden_text());
    let document = capped(budget, move || Document::open(bytes)).expect("opens");
    assert_eq!(document.text(), "shown\nplain");
    assert!(document.has_hidden_text());
}

/// Styles take time that follows their part, read once, and a second time up to the last
/// style that sets nothing of a kind whose default style sets something. Fifty thousand
/// styles that set nothing are extracted and opened within the deadline, each in under a
/// second in an unoptimized build: read once; read again to their end for one paragraph
/// style after them that sets nothing, under a default paragraph style that hides; and read
/// again for all of them, under that default. A reading that took time squared in the
/// styles would take minutes.
#[test]
fn styles_are_read_once_or_twice_within_the_deadline() {
    let _alone = alone();
    const HIDING_DEFAULT: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish/></w:rPr></w:style>"#;
    let body = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="Blank"/></w:pPr><w:r><w:t>blank</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="Missing"/></w:pPr><w:r><w:t>missing</w:t></w:r></w:p>"#,
    );
    for (kind, default, expected) in [
        ("paragraph", "", "blank\nmissing"),
        ("character", HIDING_DEFAULT, "blank\n"),
        ("paragraph", HIDING_DEFAULT, "blank\n"),
    ] {
        let mut styles = String::from(default);
        for index in 0..50_000 {
            write!(styles, r#"<w:style w:type="{kind}" w:styleId="s{index}"/>"#)
                .expect("a string accepts writes");
        }
        styles.push_str(r#"<w:style w:styleId="Blank"/>"#);
        let bytes = styled_docx(body, &styles);
        drop(styles);

        let mut text = Vec::with_capacity(64);
        bounded(BUDGET, || {
            extract_text(&bytes, &Limits::default(), &mut text)
        })
        .expect("extracts");
        assert_eq!(text, expected.as_bytes(), "{kind} styles under {default:?}");
        let document = bounded(BUDGET, move || Document::open(bytes)).expect("opens");
        assert_eq!(document.text(), expected, "{kind} styles under {default:?}");
    }
}

/// The outline keeps the names of the paragraph styles that paragraphs name and of the
/// default paragraph style, not of every style. Twenty thousand named paragraph styles, a
/// styles part of 2 MB, are opened within a quarter of a mebibyte, and the document holds
/// under 64 KiB besides its archive, with the names of three styles; extraction reads no
/// names. Keeping every name held 1.3 MiB.
///
/// A name kept costs its length, however long: two hundred paragraphs that each name a
/// style of a name of 10,000 bytes are opened within those 2 MB and a quarter of a
/// mebibyte, and hold them and under 64 KiB more, while extraction still takes a quarter of
/// a mebibyte.
#[test]
fn only_the_names_of_the_styles_in_use_are_kept() {
    let _alone = alone();
    let mut styles = String::from(
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
    );
    for index in 0..20_000 {
        write!(
            styles,
            r#"<w:style w:type="paragraph" w:styleId="s{index}"><w:name w:val="Style {index}"/></w:style>"#
        )
        .expect("a string accepts writes");
    }
    let bytes = styled_docx(
        concat!(
            r#"<w:p><w:pPr><w:pStyle w:val="s7"/></w:pPr><w:r><w:t>a</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="s19999"/></w:pPr><w:r><w:t>b</w:t></w:r></w:p>"#,
            r#"<w:p><w:pPr><w:pStyle w:val="Missing"/></w:pPr><w:r><w:t>c</w:t></w:r></w:p>"#,
            r#"<w:p><w:r><w:t>d</w:t></w:r></w:p>"#,
        ),
        &styles,
    );
    drop(styles);
    let budget = 256 << 10;

    let mut text = Vec::with_capacity(64);
    capped(budget, || {
        extract_text(&bytes, &Limits::default(), &mut text)
    })
    .expect("extracts");
    assert_eq!(text, b"a\nb\nc\nd");
    let before = ALLOCATOR.allocated();
    let document = capped(budget, move || Document::open(bytes)).expect("opens");
    let held = ALLOCATOR.allocated() - before;
    assert!(
        held < 64 << 10,
        "the document holds {held} bytes besides its archive"
    );
    let names: Vec<_> = document
        .blocks()
        .map(|block| block.style().and_then(|style| style.name()))
        .collect();
    assert_eq!(
        names,
        [
            Some("Style 7"),
            Some("Style 19999"),
            Some("Normal"),
            Some("Normal")
        ]
    );
    drop(document);

    let (count, length) = (200, 10_000);
    let (mut styles, mut body) = (String::new(), String::new());
    for index in 0..count {
        let name = format!("{index:0length$}");
        write!(
            styles,
            r#"<w:style w:type="paragraph" w:styleId="L{index}"><w:name w:val="{name}"/></w:style>"#
        )
        .expect("a string accepts writes");
        write!(
            body,
            r#"<w:p><w:pPr><w:pStyle w:val="L{index}"/></w:pPr><w:r><w:t>p</w:t></w:r></w:p>"#
        )
        .expect("a string accepts writes");
    }
    let bytes = styled_docx(&body, &styles);
    drop((styles, body));
    let names = count * length;

    let mut text = Vec::with_capacity(2 * count);
    capped(budget, || {
        extract_text(&bytes, &Limits::default(), &mut text)
    })
    .expect("extracts");
    assert_eq!(text.len(), 2 * count - 1);
    let before = ALLOCATOR.allocated();
    let document = capped(names + budget, move || Document::open(bytes)).expect("opens");
    let held = ALLOCATOR.allocated() - before;
    assert!(
        (names..names + (64 << 10)).contains(&held),
        "the document holds {held} bytes besides its archive"
    );
    let last = document
        .blocks()
        .last()
        .and_then(|block| block.style())
        .and_then(|style| style.name().map(str::len));
    assert_eq!(last, Some(length));
}

/// Namespace scopes store their own declarations and share equal ones: rows that each
/// declare a namespace do not each copy the bindings in scope, which for a hundred thousand
/// rows under forty declarations took most of a gigabyte.
#[test]
fn namespace_declarations_on_many_rows_are_shared_not_copied() {
    let _alone = alone();
    let mut declarations = String::new();
    for index in 0..40 {
        declarations.push_str(&format!(r#" xmlns:n{index}="urn:namespace:{index}""#));
    }
    let mut body = format!("<w:tbl{declarations}>");
    for _ in 0..100_000 {
        body.push_str(r#"<w:tr xmlns:a="urn:a"/>"#);
    }
    body.push_str(r#"<w:tr><w:tc><w:p><w:r><w:t>last</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#);
    let bytes = styled_docx(&body, "");
    let document = open_bounded(&bytes).expect("opens");
    assert_eq!(document.text(), "last");
}

/// A cell that continues a vertical merge adds one row to the cell at the top of it, found
/// from the row above, never by walking up the merge: a hundred thousand rows merged down
/// one column open within the deadline and the memory cap, where walking up took the square
/// of the rows.
#[test]
fn a_long_vertical_merge_is_counted_in_linear_time() {
    let _alone = alone();
    let rows = 100_000;
    let mut xml = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:tbl>"#,
    );
    xml.push_str(r#"<w:tr><w:tc><w:tcPr><w:vMerge w:val="restart"/></w:tcPr><w:p/></w:tc></w:tr>"#);
    for _ in 1..rows {
        xml.push_str(r#"<w:tr><w:tc><w:tcPr><w:vMerge/></w:tcPr><w:p/></w:tc></w:tr>"#);
    }
    xml.push_str("</w:tbl><w:p/></w:body></w:document>");
    let bytes = zip(&docx_parts(Entry::deflated(
        "word/document.xml",
        xml.as_bytes(),
    )));
    drop(xml);

    let document = open_bounded(&bytes).expect("opens");
    let cells: Vec<(String, usize, bool)> = document
        .blocks()
        .filter_map(|block| {
            let place = block.grid()?;
            Some((
                block.address().to_string(),
                place.row_span(),
                place.continues_above(),
            ))
        })
        .take(3)
        .collect();
    assert_eq!(
        cells,
        [
            ("t1.r1.c1".to_owned(), rows, false),
            ("t1.r2.c1".to_owned(), 0, true),
            ("t1.r3.c1".to_owned(), 0, true),
        ]
    );
}
