//! What the fuzz targets share: the limits documents open with, the fixtures they start
//! from, and the checks every target makes of a document it opened or edited.

#![forbid(unsafe_code)]

use std::cell::OnceCell;
use std::io::{Cursor, Write};
use std::sync::OnceLock;

use docxee::{
    Address, BlockKind, Document, Edit, Format, Limits, ParagraphStyle, Position, Tracking,
};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// The limits every target opens and writes documents with: small, so that a run spends its
/// time on many inputs rather than a few large ones, and roomy enough for the fixtures.
pub fn limits() -> Limits {
    Limits::default()
        .with_max_part_bytes(1 << 20)
        .with_max_total_bytes(4 << 20)
        .with_max_parts(64)
        .with_max_xml_depth(64)
        .with_max_attributes(128)
        .with_max_markdown_bytes(16 << 10)
}

/// Name of the main part of the Word-style fixture.
pub const MAIN_PART: &str = "word/document.xml";

/// The parts of the Word-style fixture, `tests/fixtures/word-like`, as `tests/editing`
/// zips them: `[Content_Types].xml` first, then by name.
const WORD_LIKE: [(&str, &[u8]); 8] = [
    (
        "[Content_Types].xml",
        include_bytes!("../../tests/fixtures/word-like/[Content_Types].xml"),
    ),
    (
        "_rels/.rels",
        include_bytes!("../../tests/fixtures/word-like/_rels/.rels"),
    ),
    (
        "docProps/core.xml",
        include_bytes!("../../tests/fixtures/word-like/docProps/core.xml"),
    ),
    (
        "word/_rels/document.xml.rels",
        include_bytes!("../../tests/fixtures/word-like/word/_rels/document.xml.rels"),
    ),
    (
        "word/comments.xml",
        include_bytes!("../../tests/fixtures/word-like/word/comments.xml"),
    ),
    (
        MAIN_PART,
        include_bytes!("../../tests/fixtures/word-like/word/document.xml"),
    ),
    (
        "word/media/image1.png",
        include_bytes!("../../tests/fixtures/word-like/word/media/image1.png"),
    ),
    (
        "word/styles.xml",
        include_bytes!("../../tests/fixtures/word-like/word/styles.xml"),
    ),
];

/// The DOCX that macOS `textutil` writes from `tests/fixtures/textutil/contract-ru.html`.
pub const CONTRACT_RU: &[u8] = include_bytes!("../../tests/fixtures/textutil/contract-ru.docx");

/// The DOCX that macOS `textutil` writes from `tests/fixtures/textutil/report-en.html`.
pub const REPORT_EN: &[u8] = include_bytes!("../../tests/fixtures/textutil/report-en.docx");

/// A one-pixel PNG file: the picture of the Word-style fixture.
pub const PNG: &[u8] = include_bytes!("../../tests/fixtures/word-like/word/media/image1.png");

/// The Word-style fixture as a DOCX.
pub fn word_like() -> &'static [u8] {
    static ZIPPED: OnceLock<Vec<u8>> = OnceLock::new();
    ZIPPED.get_or_init(|| zip_parts(WORD_LIKE.iter().copied()))
}

/// The Word-style fixture with `main` in place of its main part: every other part, the
/// styles and relationships among them, stays valid.
pub fn word_like_with_main(main: &[u8]) -> Vec<u8> {
    zip_parts(WORD_LIKE.iter().map(|&(name, bytes)| {
        let bytes = if name == MAIN_PART { main } else { bytes };
        (name, bytes)
    }))
}

/// Zips `parts` as stored entries, in the order given.
fn zip_parts<'a>(parts: impl Iterator<Item = (&'a str, &'a [u8])>) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    for (name, bytes) in parts {
        writer
            .start_file(name, options)
            .expect("an entry starts in memory");
        writer
            .write_all(bytes)
            .expect("an entry is written in memory");
    }
    writer
        .finish()
        .expect("an archive is finished in memory")
        .into_inner()
}

/// What a reader sees of a document: every block of the outline, and the text of the body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reading {
    /// Every block, in the order [`Document::blocks`] gives them.
    pub blocks: Vec<Seen>,
    /// [`Document::text`].
    pub text: String,
}

/// One block of the outline as a reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    /// [`Block::address`](docxee::Block::address).
    pub address: Address,
    /// [`Block::kind`](docxee::Block::kind).
    pub kind: BlockKind,
    /// [`Block::has_hidden_text`](docxee::Block::has_hidden_text).
    pub hidden: bool,
    /// [`Block::text`](docxee::Block::text).
    pub text: String,
    /// [`Block::style`](docxee::Block::style).
    pub style: Option<SeenStyle>,
}

/// The paragraph style of a block as a reader sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeenStyle {
    /// [`BlockStyle::id`](docxee::BlockStyle::id).
    pub id: String,
    /// [`BlockStyle::name`](docxee::BlockStyle::name).
    pub name: Option<String>,
    /// [`BlockStyle::builtin`](docxee::BlockStyle::builtin).
    pub builtin: Option<ParagraphStyle>,
}

impl Reading {
    /// Reads `document` through every reading method, and checks that they agree: an
    /// address prints and parses back to itself and finds the text its block has, only a
    /// paragraph has a style, the paragraphs of the outline make up the text and the
    /// hidden text of the body, and a search for the start of a paragraph finds it there.
    pub fn of(document: &Document) -> Self {
        let mut blocks = Vec::new();
        for block in document.blocks() {
            let address = block.address().clone();
            let text = block.text().into_owned();
            let printed = address.to_string();
            assert_eq!(
                printed.parse::<Address>().as_ref(),
                Ok(&address),
                "{printed} parses back"
            );
            assert_eq!(
                document.block_text(&address).as_deref(),
                Some(text.as_str()),
                "{printed} finds the text of its block"
            );
            let style = block.style().map(|style| SeenStyle {
                id: style.id().to_owned(),
                name: style.name().map(str::to_owned),
                builtin: style.builtin(),
            });
            if style.is_some() {
                assert_eq!(block.kind(), BlockKind::Paragraph, "{printed} has a style");
            }
            blocks.push(Seen {
                address,
                kind: block.kind(),
                hidden: block.has_hidden_text(),
                text,
                style,
            });
        }
        let paragraphs = || {
            blocks
                .iter()
                .filter(|seen| seen.kind == BlockKind::Paragraph)
        };
        let text = document.text();
        let lines: Vec<&str> = paragraphs().map(|seen| seen.text.as_str()).collect();
        assert_eq!(text, lines.join("\n"), "the paragraphs make up the text");
        assert_eq!(
            document.has_hidden_text(),
            paragraphs().any(|seen| seen.hidden),
            "the paragraphs hold the hidden text"
        );
        if let Some(seen) = paragraphs().find(|seen| !seen.text.is_empty()) {
            // A carriage return in the text is matched as a line feed.
            let needle = seen.text.chars().take(3).collect::<String>();
            check_search(document, &seen.address, &needle.replace('\r', "\n"));
        }
        Self { blocks, text }
    }
}

/// Checks that every occurrence [`Document::find`] reports holds `needle` (without carriage
/// returns), a carriage return in the text counting as a line feed, and that the one at the
/// start of the paragraph at `address`, where `needle` was taken from, is among them.
fn check_search(document: &Document, address: &Address, needle: &str) {
    let mut found_at_start = false;
    for found in document.find(needle) {
        let text = found.paragraph().text();
        let held = text
            .get(found.range())
            .unwrap_or_else(|| panic!("{:?} lies inside {}", found.range(), found.address()));
        assert_eq!(
            held.replace('\r', "\n"),
            needle,
            "what {} holds there",
            found.address()
        );
        found_at_start |= found.address() == address && found.range().start == 0;
    }
    assert!(
        found_at_start,
        "{needle:?} is found at the start of {address}"
    );
}

/// Saves `document`, opens the saved bytes with the same limits, and checks that they
/// read as `reading`, what the document read as. Returns the saved bytes.
pub fn check_saved(document: &Document, reading: &Reading) -> Vec<u8> {
    let saved = document
        .save()
        .unwrap_or_else(|error| panic!("the document saves: {error}"));
    let reopened = Document::open_with_limits(saved.as_slice(), &limits())
        .unwrap_or_else(|error| panic!("the saved document opens again: {error}"));
    assert_eq!(
        &Reading::of(&reopened),
        reading,
        "the saved document reads as the document did"
    );
    saved
}

/// A document being edited, with what it read as and saved to after the last edit that
/// applied.
#[derive(Debug)]
pub struct Session {
    document: Document,
    reading: Reading,
    saved: Vec<u8>,
}

impl Session {
    /// Starts editing `document`, which must read the same once saved and opened again.
    pub fn new(document: Document) -> Self {
        let reading = Reading::of(&document);
        let saved = check_saved(&document, &reading);
        Self {
            document,
            reading,
            saved,
        }
    }

    /// What the document reads as now.
    pub fn reading(&self) -> &Reading {
        &self.reading
    }

    /// Turns tracking on or off, which keeps the revision.
    pub fn set_tracking(&mut self, tracking: Option<Tracking>) {
        let base = self.document.revision();
        self.document.set_tracking(tracking);
        assert_eq!(
            self.document.revision(),
            base,
            "tracking keeps the revision"
        );
    }

    /// Makes an edit with `edit`, which returns whether it applied, and checks the
    /// document after it.
    ///
    /// When the edit applied, the revision moved by one, or stayed when `moves` is false
    /// (an empty batch), `expect` accepts what the document reads as after the edit given
    /// what it read as before, and the saved document opens again and reads as the edited
    /// one. When the edit was refused, the revision, the reading and the saved bytes are as
    /// they were.
    pub fn edit(
        &mut self,
        moves: bool,
        edit: impl FnOnce(&mut Document) -> bool,
        expect: impl FnOnce(&Reading, &Reading),
    ) {
        let base = self.document.revision().number();
        if edit(&mut self.document) {
            let revision = base + u64::from(moves);
            assert_eq!(
                self.document.revision().number(),
                revision,
                "the revision moves"
            );
            let edited = Reading::of(&self.document);
            expect(&self.reading, &edited);
            self.saved = check_saved(&self.document, &edited);
            self.reading = edited;
        } else {
            assert_eq!(
                self.document.revision().number(),
                base,
                "a refused edit keeps the revision"
            );
            assert_eq!(
                Reading::of(&self.document),
                self.reading,
                "a refused edit leaves the document as it read"
            );
            let saved = self
                .document
                .save()
                .unwrap_or_else(|error| panic!("the document saves: {error}"));
            assert!(saved == self.saved, "a refused edit leaves the saved bytes");
        }
    }
}

/// Opens `bytes`, and when they open, reads the document, saves it, checks that the saved
/// document reads the same, and edits it as a caller would: formats and replaces the whole
/// text of each of its first paragraphs, inserts a row after the first row and deletes that
/// row, fills its first empty paragraphs and cells, the first alone and the others in one
/// batch, inserts Markdown after the first block and deletes it, each edit checked as
/// [`Session::edit`] checks it.
pub fn open_and_edit(bytes: &[u8]) {
    let Ok(document) = Document::open_with_limits(bytes, &limits()) else {
        return;
    };
    let mut session = Session::new(document);
    let paragraphs: Vec<(Address, String)> = session
        .reading()
        .blocks
        .iter()
        .filter(|seen| seen.kind == BlockKind::Paragraph && !seen.text.is_empty())
        .take(3)
        .map(|seen| (seen.address.clone(), seen.text.clone()))
        .collect();
    let unchanged = |before: &Reading, after: &Reading| {
        assert_eq!(after, before, "formatting changes no text");
    };
    for (address, text) in paragraphs {
        let bold = Format::new().bold(true);
        session.edit(
            true,
            |document| document.format_text(&address, &text, bold).is_ok(),
            unchanged,
        );
        session.edit(
            true,
            |document| document.replace_text(&address, &text, "Z").is_ok(),
            |_, after| {
                let seen = after.blocks.iter().find(|seen| seen.address == address);
                assert_eq!(
                    seen.map(|seen| seen.text.as_str()),
                    Some("Z"),
                    "{address} reads as replaced"
                );
            },
        );
    }
    let row = session
        .reading()
        .blocks
        .iter()
        .find(|seen| seen.kind == BlockKind::Row)
        .map(|seen| seen.address.clone());
    if let Some(row) = row {
        let inserted = OnceCell::new();
        session.edit(
            true,
            |document| {
                let applied = document.insert_row(&row, Position::After);
                applied.map(|address| inserted.set(address)).is_ok()
            },
            |_, after| {
                let address = inserted.get().expect("an insertion that applied returns");
                let seen = after.blocks.iter().find(|seen| seen.address == *address);
                assert!(
                    seen.is_some_and(
                        |seen| seen.kind == BlockKind::Row && seen.text.trim().is_empty()
                    ),
                    "the new row {address} is an empty row of the outline"
                );
            },
        );
        session.edit(
            true,
            |document| document.delete_block(&row).is_ok(),
            |_, _| {},
        );
    }
    fill_empty_blocks(&mut session);
    let Some(first) = session
        .reading()
        .blocks
        .first()
        .map(|seen| seen.address.clone())
    else {
        return;
    };
    session.edit(
        true,
        |document| {
            let inserted = document.insert_markdown(&first, Position::After, "# A\n\n*b* | c");
            inserted.is_ok()
        },
        |_, _| {},
    );
    session.edit(
        true,
        |document| document.delete_block(&first).is_ok(),
        |_, _| {},
    );
}

/// Fills the first four empty paragraphs and cells of the document that `session` edits,
/// none inside another: the first alone, and the others in one batch, the last first, so
/// that the batch reads its paragraphs ahead in an order other than the document's. A fill
/// that applies keeps the outline, and its block reads as the text it was filled with
/// followed by what it read before: the line feeds between its paragraphs.
fn fill_empty_blocks(session: &mut Session) {
    let mut fills: Vec<(Address, String)> = Vec::new();
    for seen in &session.reading().blocks {
        let printed = seen.address.to_string();
        let inside = |(outer, _): &(Address, String)| printed.starts_with(&format!("{outer}."));
        if matches!(seen.kind, BlockKind::Paragraph | BlockKind::Cell)
            && seen.text.chars().all(|c| c == '\n')
            && !fills.iter().any(inside)
        {
            let text = format!("Value\t{}", fills.len());
            fills.push((seen.address.clone(), text + &seen.text));
            if fills.len() == 4 {
                break;
            }
        }
    }
    let Some((first, rest)) = fills.split_first() else {
        return;
    };
    session.edit(
        true,
        |document| document.fill_text(&first.0, "Value\t0").is_ok(),
        reads_filled(std::slice::from_ref(first)),
    );
    let edits: Vec<Edit> = (1..fills.len())
        .rev()
        .map(|index| Edit::fill_text(fills[index].0.clone(), format!("Value\t{index}")))
        .collect();
    session.edit(
        !edits.is_empty(),
        |document| document.apply(document.revision(), &edits).is_ok(),
        reads_filled(rest),
    );
}

/// Checks that a document that read as `before` reads as `after` once `fills` applied, each
/// a block and what it reads as filled: a fill keeps the outline.
fn reads_filled(fills: &[(Address, String)]) -> impl FnOnce(&Reading, &Reading) + '_ {
    move |before, after| {
        let outline = |reading: &Reading| {
            let blocks = reading.blocks.iter();
            blocks
                .map(|seen| (seen.address.clone(), seen.kind))
                .collect::<Vec<_>>()
        };
        assert_eq!(outline(after), outline(before), "a fill keeps the outline");
        for (address, expected) in fills {
            let seen = after.blocks.iter().find(|seen| seen.address == *address);
            assert_eq!(
                seen.map(|seen| seen.text.as_str()),
                Some(expected.as_str()),
                "{address} reads as filled"
            );
        }
    }
}
