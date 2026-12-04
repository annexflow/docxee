//! Lossless editing of DOCX files.
//!
//! An edit changes what it touches and nothing else: parts that no edit reached are
//! copied from the source archive byte for byte, paragraphs that no edit reached keep their
//! bytes, and an edited paragraph keeps every element, attribute and namespace declaration
//! it had, including the ones this crate does not understand.
//!
//! - [`Package`] opens the ZIP container within [`Limits`] and saves it back.
//! - [`Document`] indexes the main document part in one streaming pass, lists its blocks
//!   with their [`Address`]es, text and paragraph [`BlockStyle`]s, replaces text inside a
//!   block with [`Document::replace_text`], writes text into an empty paragraph or cell
//!   with [`Document::fill_text`], formats a fragment of a block with
//!   [`Document::format_text`] and gives a block a built-in [`ParagraphStyle`] with
//!   [`Document::set_paragraph_style`], parsing only the paragraphs it changes.
//! - [`Document::insert_picture`] puts a [`Picture`] after a fragment of text, and
//!   [`Document::replace_picture`] swaps the file behind a picture.
//! - After [`Document::set_tracking`] with a [`Tracking`], a replacement is recorded as a
//!   tracked change for a person to accept or reject, and an edit that cannot be recorded
//!   yet is refused.
//! - With the `markdown` feature, `Document::from_markdown` writes a new document from
//!   Markdown.
//! - [`extract_text`] writes the text of a document, its tables as Markdown rows, as it
//!   reads the main part, without opening a [`Document`]: for search indexes and language
//!   models.
//!
//! Every error a call returns has a stable [`code`](EditError::code), such as
//! `fragment_ambiguous`, for a program to branch on, and a message that is complete on its
//! own: an error that wraps another includes its message and returns no
//! [`source`](std::error::Error::source).
//!
//! ```
//! # fn run(bytes: Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
//! let mut document = docxee::Document::open(bytes)?;
//! println!("{}", document.text());
//! document.replace_text(&"t1.r2.c3".parse()?, "4 500", "5 000")?;
//! let edited = document.save()?;
//! # Ok(()) }
//! ```

mod document;
mod error;
mod limits;
#[cfg(feature = "markdown")]
mod markdown;
mod package;
mod xml;

pub use document::{
    Address, Block, BlockKind, BlockStyle, Blocks, Document, Edit, Extracted, Format, GridPlace,
    MarkChange, Match, Matches, ParagraphStyle, ParseAddressError, Picture, Position, Revision,
    Tracking, TrackingError, extract_text, extract_text_to_string,
};
pub use error::{
    ArchiveError, BatchError, Boundary, EditError, ExtractError, OpenError, ReadError, SaveError,
    XmlError,
};
pub use limits::Limits;
pub use package::{Package, PartNames};

/// The README's example, compiled with the doc tests so that it keeps up with the API.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;
