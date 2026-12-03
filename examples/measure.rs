//! Measures time and heap of each phase on Word-like documents of growing size.
//!
//! ```sh
//! cargo run --release --example measure                 # synthetic documents
//! cargo run --release --example measure -- big.docx     # one real document
//! cargo run --release --example measure --features markdown   # and new ones from Markdown
//! ```
//!
//! For every phase it prints the wall time, the peak heap above what was held when the
//! phase started, and the heap the phase leaves held. Before opening the document, it
//! extracts its text without opening it, into a string (`extract`) and into a writer that
//! discards it (`to sink`), which is the pass alone. After saving, it edits the rows of the
//! last table, where a row edit reads the most of the part: one row inserted, one deleted,
//! and a batch of a thousand copies of a row of the original part, and saves again.
//! Then it copies a row of 100,000 empty cells, under a root that declares as many
//! namespaces as Word's, twice, and saves.
//! Synthetic documents carry a 16 MiB incompressible image part next to the main part, as
//! scanned contracts do, and blanks to fill: an empty paragraph near the end and two empty
//! cells in every table. With the `markdown` feature it also writes new documents from
//! Markdown as long as the default limit allows, inserts the same texts into a document,
//! and applies batches of insertions that each add a link. Last, it applies batches of
//! pictures, one in each paragraph of a document of short paragraphs.

use std::io::{self, Cursor, Write};
use std::time::Instant;

use docxee::{Address, BlockKind, Document, Edit, Limits, Picture, Position};
use peak_alloc::PeakAlloc;
use zip::write::SimpleFileOptions;

#[global_allocator]
static HEAP: PeakAlloc = PeakAlloc;

const MIB: f64 = 1024.0 * 1024.0;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    match std::env::args().nth(1) {
        Some(path) => measure(&path, std::fs::read(&path)?)?,
        None => {
            for paragraphs in [1_000, 10_000, 50_000] {
                let bytes = synthetic(paragraphs, 16 << 20);
                measure(&format!("synthetic, {paragraphs} paragraphs"), bytes)?;
            }
            wide_row()?;
            #[cfg(feature = "markdown")]
            markdown()?;
            pictures()?;
        }
    }
    Ok(())
}

fn measure(name: &str, bytes: Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
    let main_size = main_part_size(&bytes);
    println!(
        "\n{name}: file {:.1} MiB, main part {:.1} MiB",
        bytes.len() as f64 / MIB,
        main_size as f64 / MIB
    );
    header();
    let limits = Limits::default()
        .with_max_part_bytes(1 << 30)
        .with_max_total_bytes(1 << 30);

    let mut text = String::new();
    phase("extract", || {
        docxee::extract_text_to_string(&bytes, &limits, &mut text)
    })?;
    phase("to sink", || {
        docxee::extract_text(&bytes, &limits, io::sink())
    })?;
    drop(text);
    // The caller hands its buffer over, as a service that has just downloaded it would.
    let input = bytes.clone();
    let mut document = phase("open", || Document::open_with_limits(input, &limits))?;
    // The whole outline with every block's text, as a caller listing the document would.
    let outline = phase("outline", || {
        document
            .blocks()
            .map(|block| (block.kind(), block.text().len()))
            .collect::<Vec<_>>()
    });
    let page = phase("page", || {
        document
            .blocks()
            .skip(outline.len() / 2)
            .take(50)
            .map(|block| block.text().into_owned())
            .collect::<Vec<_>>()
    });
    let found = phase("find", || document.find("thirty days").count());
    let text = phase("text", || document.text());
    let paragraphs = outline
        .iter()
        .filter(|(kind, _)| *kind == BlockKind::Paragraph)
        .count();
    let target = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Paragraph)
        .nth(paragraphs / 3)
        .expect("a paragraph");
    let address = target.address().clone();
    let fragment: String = target.text().chars().take(12).collect();
    // The table in the middle: deleting it reads the part up to its end.
    let tables = outline
        .iter()
        .filter(|(kind, _)| *kind == BlockKind::Table)
        .count();
    let table = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Table)
        .nth(tables / 2)
        .map(|block| block.address().clone());
    // The blanks: the last empty paragraph of the body, and the empty cells that Word shows,
    // two in every table of a synthetic document. A real document's blanks may hold what a
    // fill refuses, which is reported.
    let blank = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Paragraph && block.text().is_empty())
        .map(|block| block.address().clone())
        .filter(|address| !address.to_string().contains('.'))
        .last();
    let cells = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Cell && block.text().is_empty())
        .filter(|block| block.grid().is_some_and(|place| !place.continues_above()))
        .map(|block| block.address().clone())
        .collect::<Vec<_>>();
    drop((outline, page, found, text));
    phase("replace", || {
        document.replace_text(&address, &fragment, "replaced text")
    })?;
    if let Some(blank) = blank {
        report(phase("fill", || document.fill_text(&blank, "filled text")));
    }
    // The first empty cell of the table in the middle alone, then the second empty cell of
    // every table in one batch.
    if cells.len() >= 2 {
        let middle = (cells.len() / 2) & !1;
        report(phase("fill cell", || {
            document.fill_text(&cells[middle], "filled")
        }));
        let edits = cells
            .iter()
            .skip(1)
            .step_by(2)
            .map(|cell| Edit::fill_text(cell.clone(), "filled"))
            .collect::<Vec<_>>();
        println!("  a batch of {} cell fills:", edits.len());
        let base = document.revision();
        report(phase("fill batch", || document.apply(base, &edits)));
    }
    if let Some(table) = table {
        phase("delete", || document.delete_block(&table))?;
    }
    let saved = phase("save", || document.save())?;
    drop(saved);

    let last_table = document
        .blocks()
        .filter(|block| block.kind() == BlockKind::Table)
        .last()
        .map(|block| block.address().clone());
    if let Some(table) = last_table {
        let row = |number: usize| -> Result<Address, docxee::ParseAddressError> {
            format!("{table}.r{number}").parse()
        };
        let (second, first) = (row(2)?, row(1)?);
        phase("row+", || document.insert_row(&second, Position::After))?;
        phase("row-", || document.delete_block(&first))?;
        // Each copies the row that was second, from the part.
        let edits: Vec<Edit> = (0..1_000)
            .map(|_| Edit::insert_row(first.clone(), Position::After))
            .collect();
        let base = document.revision();
        phase("rows x1000", || document.apply(base, &edits))?;
        let saved = phase("save rows", || document.save())?;
        drop(saved);
    }
    Ok(())
}

/// Copies a row of 100,000 empty cells twice, the second time from the properties the
/// first kept, under a root that declares as many namespaces as Word's, and saves: cells
/// with empty properties, and cells with nothing but an empty paragraph, which cost the
/// most for their bytes.
fn wide_row() -> Result<(), Box<dyn std::error::Error>> {
    let mut root = String::from(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#,
    );
    for index in 0..32 {
        root.push_str(&format!(
            r#" xmlns:ns{index}="http://schemas.microsoft.com/office/word/2026/wordml/{index}""#
        ));
    }
    for cell in [
        "<w:tc><w:tcPr/><w:p><w:pPr/></w:p></w:tc>",
        "<w:tc><w:p/></w:tc>",
    ] {
        let row = format!("<w:tr>{}</w:tr>", cell.repeat(100_000));
        let main = format!("{root}><w:body><w:tbl>{row}</w:tbl><w:p/></w:body></w:document>");
        println!(
            "\nwide row, 100,000 cells {cell}: row {:.1} MiB, main part {:.1} MiB",
            row.len() as f64 / MIB,
            main.len() as f64 / MIB
        );
        let bytes = package(&main, &[]);
        drop((main, row));
        header();
        let mut document = phase("open", || Document::open(bytes.as_slice()))?;
        let first: Address = "t1.r1".parse()?;
        phase("row+", || document.insert_row(&first, Position::After))?;
        phase("row+ again", || {
            document.insert_row(&first, Position::After)
        })?;
        let saved = phase("save", || document.save())?;
        drop(saved);
    }
    Ok(())
}

/// Writes new documents from Markdown up to the default limit on its length, and inserts
/// the same texts after the first paragraph of a short document: prose, as a model writes
/// a contract, text that is markup in nearly every character, the parser's worst case, and
/// the most paragraphs a text can make. Then applies batches of insertions of one link
/// each, which add to the relationships part.
#[cfg(feature = "markdown")]
fn markdown() -> Result<(), Box<dyn std::error::Error>> {
    let limit = usize::try_from(Limits::DEFAULT_MAX_MARKDOWN_BYTES)?;
    let mut prose = String::new();
    for section in 1.. {
        let next = format!(
            concat!(
                "## {section}. Delivery\n\n",
                "The supplier shall deliver the goods **within thirty days** of the order, ",
                "at its own cost and risk, as the [terms](https://example.com/terms) set out.\n\n",
                "- the goods are packed;\n- the invoice is attached.\n\n",
                "| Item | Sum |\n|---|--:|\n| Rent | 50 000 |\n\n"
            ),
            section = section
        );
        if prose.len() + next.len() > limit {
            break;
        }
        prose.push_str(&next);
    }
    let markup = "*a* ".repeat(limit / 4);
    let paragraphs = "a\n\n".repeat(limit / 3);
    let short = Document::from_markdown("# Lease\n\nThe term is thirty days.")?.save()?;
    let first = "p1".parse()?;
    for (name, text) in [
        ("Markdown prose", prose),
        ("Markdown, markup in every character", markup),
        ("Markdown, a paragraph in every three bytes", paragraphs),
    ] {
        println!("\n{name}: {:.1} MiB", text.len() as f64 / MIB);
        header();
        let document = phase("write", || Document::from_markdown(&text))?;
        let saved = phase("save", || document.save())?;
        println!("  main part {:.1} MiB", main_part_size(&saved) as f64 / MIB);
        drop((document, saved));
        let mut document = Document::open(short.as_slice())?;
        phase("insert", || {
            document.insert_markdown(&first, Position::After, &text)
        })?;
        let saved = phase("save", || document.save())?;
        println!("  main part {:.1} MiB", main_part_size(&saved) as f64 / MIB);
    }
    for count in [1_000, 10_000] {
        let edits: Vec<Edit> = (1..=count)
            .map(|index| {
                let link = format!("[{index}](https://example.com/{index})");
                Edit::insert_markdown(first.clone(), Position::After, link)
            })
            .collect();
        println!("\nA batch of {count} insertions of a link each");
        header();
        let mut document = Document::open(short.as_slice())?;
        let base = document.revision();
        phase("apply", || document.apply(base, &edits))?;
        phase("save", || document.save())?;
    }
    Ok(())
}

/// Prints why a phase was refused, which a real document's content can make it.
fn report<T>(result: Result<T, impl std::fmt::Display>) {
    if let Err(error) = result {
        println!("  refused: {error}");
    }
}

/// Applies batches of insertions of a 1 × 1 PNG, one after the text of each paragraph of a
/// document of as many short paragraphs, with the limit on parts raised for the largest,
/// since each picture adds one.
fn pictures() -> Result<(), Box<dyn std::error::Error>> {
    let file = include_bytes!("../tests/fixtures/word-like/word/media/image1.png");
    let picture = Picture::new(file.to_vec());
    for count in [1_000, 4_000, 10_000] {
        let body: String = (1..=count)
            .map(|index| format!("<w:p><w:r><w:t>Figure {index}.</w:t></w:r></w:p>"))
            .collect();
        let document = format!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
        );
        let bytes = package(&document, file);
        let edits = (1..=count)
            .map(|index| {
                Ok(Edit::insert_picture(
                    format!("p{index}").parse()?,
                    format!("Figure {index}."),
                    picture.clone(),
                ))
            })
            .collect::<Result<Vec<_>, docxee::ParseAddressError>>()?;
        println!("\nA batch of {count} pictures, one in each paragraph");
        header();
        let limits = Limits::default().with_max_parts(2 * count);
        let mut document = Document::open_with_limits(bytes, &limits)?;
        let base = document.revision();
        phase("apply", || document.apply(base, &edits))?;
        phase("save", || document.save())?;
    }
    Ok(())
}

fn header() {
    println!(
        "  {:<10} {:>9} {:>12} {:>12}",
        "phase", "time ms", "peak MiB", "held MiB"
    );
}

/// Runs one phase and prints its time, peak heap and the heap it leaves held.
fn phase<T>(name: &str, run: impl FnOnce() -> T) -> T {
    let before = HEAP.current_usage();
    HEAP.reset_peak_usage();
    let started = Instant::now();
    let result = run();
    let elapsed = started.elapsed();
    let peak = HEAP.peak_usage().saturating_sub(before);
    let held = HEAP.current_usage().saturating_sub(before);
    println!(
        "  {name:<10} {:>9.1} {:>12.1} {:>12.1}",
        elapsed.as_secs_f64() * 1000.0,
        peak as f64 / MIB,
        held as f64 / MIB
    );
    result
}

fn main_part_size(bytes: &[u8]) -> u64 {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).expect("a ZIP archive");
    archive
        .by_name("word/document.xml")
        .map(|entry| entry.size())
        .unwrap_or(0)
}

/// A Word-like document: paragraphs of three formatted runs with revision IDs, a table every
/// fifty paragraphs whose last row ends in two empty cells, an empty paragraph ten from the
/// end, and an incompressible image part of `image_bytes`.
fn synthetic(paragraphs: usize, image_bytes: usize) -> Vec<u8> {
    let mut body = String::new();
    for index in 0..paragraphs {
        if index % 50 == 49 {
            body.push_str(r#"<w:tbl><w:tblPr><w:tblStyle w:val="TableGrid"/><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/><w:gridCol w:w="3000"/></w:tblGrid>"#);
            for row in 0..5 {
                body.push_str("<w:tr>");
                for column in 0..3 {
                    if row == 4 && column > 0 {
                        body.push_str(r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:pPr><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr></w:p></w:tc>"#);
                        continue;
                    }
                    body.push_str(&format!(
                        r#"<w:tc><w:tcPr><w:tcW w:w="3000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>cell {index}.{row}.{column}</w:t></w:r></w:p></w:tc>"#
                    ));
                }
                body.push_str("</w:tr>");
            }
            body.push_str("</w:tbl>");
        }
        if index + 10 == paragraphs {
            body.push_str(&format!(
                concat!(
                    r#"<w:p w14:paraId="{id:08X}" w14:textId="77777777">"#,
                    r#"<w:pPr><w:spacing w:after="120"/><w:rPr><w:sz w:val="22"/></w:rPr></w:pPr></w:p>"#
                ),
                id = index
            ));
            continue;
        }
        body.push_str(&format!(
            concat!(
                r#"<w:p w14:paraId="{id:08X}" w14:textId="77777777" w:rsidR="00A1{r:04}" w:rsidRDefault="00A1{r:04}">"#,
                r#"<w:pPr><w:spacing w:after="120" w:line="276" w:lineRule="auto"/><w:jc w:val="both"/></w:pPr>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="Arial"/><w:sz w:val="22"/><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve">Clause {index}. The supplier shall deliver the goods </w:t></w:r>"#,
                r#"<w:r w:rsidR="00B2{r:04}"><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="Arial"/><w:b/><w:sz w:val="22"/><w:lang w:val="en-GB"/></w:rPr><w:t>within thirty days</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:rFonts w:ascii="Arial" w:hAnsi="Arial" w:cs="Arial"/><w:sz w:val="22"/><w:lang w:val="en-GB"/></w:rPr><w:t xml:space="preserve"> of the order, at its own cost and risk, number {index}.</w:t></w:r></w:p>"#
            ),
            id = index,
            index = index,
            r = index % 10_000,
        ));
    }
    let document = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            "\r\n",
            r#"<w:document xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:w14="http://schemas.microsoft.com/office/word/2010/wordml" mc:Ignorable="w14">"#,
            r#"<w:body>{body}<w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:body></w:document>"#
        ),
        body = body
    );
    let mut image = Vec::with_capacity(image_bytes);
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    while image.len() < image_bytes {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        image.extend_from_slice(&state.to_le_bytes());
    }
    package(&document, &image)
}

/// A package of a main part, `document`, whose relationships part names one image,
/// `media/image1.png`, holding `image`.
fn package(document: &str, image: &[u8]) -> Vec<u8> {
    let parts: [(&str, &[u8]); 5] = [
        (
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="png" ContentType="image/png"/><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        (
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        (
            "word/_rels/document.xml.rels",
            br#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" Target="media/image1.png"/></Relationships>"#,
        ),
        ("word/document.xml", document.as_bytes()),
        ("word/media/image1.png", image),
    ];
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in parts {
        writer.start_file(name, options).expect("an entry starts");
        writer.write_all(bytes).expect("an entry is written");
    }
    writer
        .finish()
        .expect("the archive is finished")
        .into_inner()
}
