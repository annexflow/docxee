//! New documents written from Markdown, behind the `markdown` feature.
//!
//! The text is read as CommonMark with tables and strikethrough, and its events are
//! written straight into the main part (`writer.rs`); the parts around it are written
//! from scratch (`package.rs`). Nothing loads what the text refers to: a picture becomes
//! its description, and raw HTML other than a line break stays as text.

mod package;
mod padding;
mod run;
mod table;
mod writer;

use pulldown_cmark::{Options, Parser};

use crate::{Document, Limits, OpenError};

pub(crate) use self::package::encode_target;
pub(crate) use self::writer::{Layout, Settings, Writer, Written};

impl Document {
    /// Writes a new document from Markdown and opens it.
    ///
    /// The text is read as CommonMark with GitHub's tables and strikethrough:
    ///
    /// - a heading takes Word's built-in style `heading 1` to `heading 6`, defined in
    ///   the new styles part, so that navigation panes and tables of contents find it;
    /// - bold, italic, strikethrough and code keep their look; a link to an `http`,
    ///   `https` or `mailto` address becomes a hyperlink, and any other link its text;
    /// - a list item starts with its marker as text, `•` or its number, and is indented; a
    ///   quote is indented too, with a grey bar on its left;
    /// - a code block is one paragraph in a monospace font, line by line;
    /// - a table keeps its header row, which repeats on every page, and the alignment of
    ///   its columns;
    /// - a picture becomes its description, and raw HTML stays as text, except an inline
    ///   `<br>`, which breaks the line, as in a table cell.
    ///
    /// The page is A4 with margins of one inch, and the text is Arial at 11 points.
    /// Characters that XML cannot hold are left out.
    ///
    /// The text and the document are held to the default [`Limits`]. A text longer than
    /// [`Limits::max_markdown_bytes`] is refused before it is parsed, since parsing holds
    /// the structure of the whole text. So is a text whose tables could make the parser pad
    /// short rows with more empty cells than the text has bytes (65,536 for a shorter one):
    /// the parser holds them all before the first is written. A main part or relationships part that would grow
    /// past [`Limits::max_part_bytes`] is refused with the error opening such a part gives,
    /// and the writer stops as soon as it does; the package written is then opened as
    /// [`Document::open_with_limits`] opens one.
    ///
    /// ```
    /// # fn run() -> Result<(), Box<dyn std::error::Error>> {
    /// let document = docxee::Document::from_markdown("# Lease\n\nThe term is **30 days**.")?;
    /// assert_eq!(document.text(), "Lease\nThe term is 30 days.");
    /// let bytes = document.save()?;
    /// # Ok(()) }
    /// ```
    pub fn from_markdown(markdown: &str) -> Result<Self, OpenError> {
        Self::from_markdown_with_limits(markdown, &Limits::default())
    }

    /// Writes a new document from Markdown as [`Document::from_markdown`] does, and opens
    /// it under `limits`.
    pub fn from_markdown_with_limits(markdown: &str, limits: &Limits) -> Result<Self, OpenError> {
        check(markdown, limits).map_err(|refusal| match refusal {
            Refusal::TooLarge { size, limit } => OpenError::MarkdownTooLarge { size, limit },
            Refusal::TablesTooSparse { cells, limit } => {
                OpenError::MarkdownTablesTooSparse { cells, limit }
            }
        })?;
        let bytes = package::write(events(markdown), limits)?;
        Self::open_with_limits(bytes, limits)
    }
}

/// Why a Markdown text is refused before it is parsed.
pub(crate) enum Refusal {
    /// The text is longer than [`Limits::max_markdown_bytes`].
    TooLarge { size: u64, limit: u64 },
    /// Its tables could make the parser pad short rows with more empty cells than `limit`.
    TablesTooSparse { cells: u64, limit: u64 },
}

/// Refuses a text that parsing could make cost more than its length: one longer than
/// `limits` allow, or whose tables the parser could pad with more empty cells than the
/// text has bytes.
pub(crate) fn check(markdown: &str, limits: &Limits) -> Result<(), Refusal> {
    let size = u64::try_from(markdown.len()).unwrap_or(u64::MAX);
    if size > limits.max_markdown_bytes() {
        return Err(Refusal::TooLarge {
            size,
            limit: limits.max_markdown_bytes(),
        });
    }
    let (cells, limit) = (padding::cells(markdown), padding::limit(markdown));
    if cells > limit {
        return Err(Refusal::TablesTooSparse { cells, limit });
    }
    Ok(())
}

/// The events of a text in the dialect: CommonMark with GitHub's tables and
/// strikethrough.
pub(crate) fn events(markdown: &str) -> Parser<'_> {
    Parser::new_ext(
        markdown,
        Options::ENABLE_TABLES | Options::ENABLE_STRIKETHROUGH,
    )
}
