//! Versions of a document and batches of edits applied as one.

mod anchor;

use std::borrow::Cow;
use std::fmt;

use super::Document;
use super::address::Address;
use super::builtin_styles::ParagraphStyle;
use super::edit::Journal;
use super::format::Format;
use super::inserted::Position;
use super::picture::Picture;
use crate::{BatchError, EditError};

/// A version of a document: zero when it is opened, one more after every applied edit or
/// batch.
///
/// Addresses and texts that a caller read hold for the revision it read them at. Passing
/// that revision to [`Document::apply`] makes a batch planned on an older version fail
/// instead of landing on blocks that have moved.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Revision(u64);

impl Revision {
    /// The revision as a number, for sending it to another program.
    pub fn number(self) -> u64 {
        self.0
    }
}

impl From<u64> for Revision {
    fn from(number: u64) -> Self {
        Self(number)
    }
}

impl fmt::Display for Revision {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// One edit of a batch.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Edit {
    /// Replace the only occurrence of `fragment` in the block at `address`, as
    /// [`Document::replace_text`] does. Made with [`Edit::replace_text`].
    #[non_exhaustive]
    ReplaceText {
        /// The block to search.
        address: Address,
        /// The text to find; it must occur exactly once in the block.
        fragment: String,
        /// The text to put in its place.
        replacement: String,
    },
    /// Replace all non-overlapping matches in a block, as [`Document::replace_all`] does.
    #[non_exhaustive]
    ReplaceAll {
        /// The block to search.
        address: Address,
        /// The non-empty text to find.
        fragment: String,
        /// The text to put in place of each match.
        replacement: String,
    },
    /// Write `text` into the empty paragraph or cell at `address`, as
    /// [`Document::fill_text`] does. Made with [`Edit::fill_text`].
    #[non_exhaustive]
    FillText {
        /// The block to fill.
        address: Address,
        /// The text to write.
        text: String,
    },
    /// Give the only occurrence of `fragment` in the block at `address` the properties
    /// `format` sets, as [`Document::format_text`] does. Made with [`Edit::format_text`].
    #[non_exhaustive]
    FormatText {
        /// The block to search.
        address: Address,
        /// The text to format; it must occur exactly once in the block.
        fragment: String,
        /// The properties to set.
        format: Format,
    },
    /// Give every paragraph of the block at `address` a built-in paragraph style, as
    /// [`Document::set_paragraph_style`] does. Made with [`Edit::set_paragraph_style`].
    #[non_exhaustive]
    SetParagraphStyle {
        /// The block to style.
        address: Address,
        /// The style to give it.
        style: ParagraphStyle,
    },
    /// Insert a picture after the only occurrence of `after` in the block at `address`, as
    /// [`Document::insert_picture`] does. Made with [`Edit::insert_picture`].
    #[non_exhaustive]
    InsertPicture {
        /// The block to search.
        address: Address,
        /// The text the picture goes after; it must occur exactly once in the block.
        after: String,
        /// The picture to insert.
        picture: Picture,
    },
    /// Replace the file of picture `index` of the block at `address`, as
    /// [`Document::replace_picture`] does. Made with [`Edit::replace_picture`].
    #[non_exhaustive]
    ReplacePicture {
        /// The block that holds the picture.
        address: Address,
        /// The picture's index among the block's pictures, from zero.
        index: usize,
        /// The new file: PNG, JPEG or GIF.
        bytes: Vec<u8>,
    },
    /// Delete the block at `address`, as [`Document::delete_block`] does. Made with
    /// [`Edit::delete_block`].
    #[non_exhaustive]
    DeleteBlock {
        /// The block to delete.
        address: Address,
    },
    /// Insert a row with empty cells next to the row at `address`, as
    /// [`Document::insert_row`] does. Made with [`Edit::insert_row`].
    #[non_exhaustive]
    InsertRow {
        /// The row the new one goes next to, and copies.
        address: Address,
        /// Whether it goes before it or after it.
        position: Position,
    },
    /// Write `markdown` as blocks and insert them next to the block at `address`, as
    /// [`Document::insert_markdown`] does. Made with [`Edit::insert_markdown`].
    #[cfg(feature = "markdown")]
    #[non_exhaustive]
    InsertMarkdown {
        /// The block the new blocks go next to.
        address: Address,
        /// Whether they go before it or after it.
        position: Position,
        /// The text to write.
        markdown: String,
    },
}

impl Edit {
    /// An edit that replaces `fragment` with `replacement` in the block at `address`.
    pub fn replace_text(
        address: Address,
        fragment: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self::ReplaceText {
            address,
            fragment: fragment.into(),
            replacement: replacement.into(),
        }
    }

    /// An edit that replaces every non-overlapping match in a block.
    pub fn replace_all(
        address: Address,
        fragment: impl Into<String>,
        replacement: impl Into<String>,
    ) -> Self {
        Self::ReplaceAll {
            address,
            fragment: fragment.into(),
            replacement: replacement.into(),
        }
    }

    /// An edit that writes `text` into the empty paragraph or cell at `address`.
    pub fn fill_text(address: Address, text: impl Into<String>) -> Self {
        Self::FillText {
            address,
            text: text.into(),
        }
    }

    /// An edit that gives `fragment` in the block at `address` the properties `format`
    /// sets.
    pub fn format_text(address: Address, fragment: impl Into<String>, format: Format) -> Self {
        Self::FormatText {
            address,
            fragment: fragment.into(),
            format,
        }
    }

    /// An edit that gives the paragraphs of the block at `address` the built-in `style`.
    pub fn set_paragraph_style(address: Address, style: ParagraphStyle) -> Self {
        Self::SetParagraphStyle { address, style }
    }

    /// An edit that inserts `picture` after `after` in the block at `address`.
    pub fn insert_picture(address: Address, after: impl Into<String>, picture: Picture) -> Self {
        Self::InsertPicture {
            address,
            after: after.into(),
            picture,
        }
    }

    /// An edit that replaces the file of picture `index` of the block at `address` with
    /// `bytes`.
    pub fn replace_picture(address: Address, index: usize, bytes: impl Into<Vec<u8>>) -> Self {
        Self::ReplacePicture {
            address,
            index,
            bytes: bytes.into(),
        }
    }

    /// An edit that deletes the block at `address`.
    pub fn delete_block(address: Address) -> Self {
        Self::DeleteBlock { address }
    }

    /// An edit that inserts a row before or after the row at `address`.
    pub fn insert_row(address: Address, position: Position) -> Self {
        Self::InsertRow { address, position }
    }

    /// An edit that writes `markdown` as blocks and inserts them before or after the block
    /// at `address`.
    #[cfg(feature = "markdown")]
    pub fn insert_markdown(
        address: Address,
        position: Position,
        markdown: impl Into<String>,
    ) -> Self {
        Self::InsertMarkdown {
            address,
            position,
            markdown: markdown.into(),
        }
    }

    /// The block the edit applies to.
    fn address(&self) -> &Address {
        match self {
            Self::ReplaceText { address, .. }
            | Self::ReplaceAll { address, .. }
            | Self::FillText { address, .. }
            | Self::FormatText { address, .. }
            | Self::SetParagraphStyle { address, .. }
            | Self::InsertPicture { address, .. }
            | Self::ReplacePicture { address, .. }
            | Self::DeleteBlock { address }
            | Self::InsertRow { address, .. } => address,
            #[cfg(feature = "markdown")]
            Self::InsertMarkdown { address, .. } => address,
        }
    }

    /// Whether the edit renumbers blocks after the one it applies to.
    fn renumbers(&self) -> bool {
        match self {
            Self::DeleteBlock { .. } | Self::InsertRow { .. } => true,
            #[cfg(feature = "markdown")]
            Self::InsertMarkdown { .. } => true,
            _ => false,
        }
    }
}

impl Document {
    /// The current revision of the document.
    pub fn revision(&self) -> Revision {
        Revision(self.revision)
    }

    /// Applies `edits` in order as one change, or none of them.
    ///
    /// The batch is refused if the document is no longer at `base`, the revision the
    /// caller planned the edits against. Each edit sees the effect of the ones before it.
    /// If any edit is refused, the edits before it are undone, the document stays at
    /// `base`, and the error says which edit failed and why. On success the document moves
    /// to the next revision, which is returned; an empty batch changes nothing.
    ///
    /// Every address names a block of `base`, as the caller read it: deleting or
    /// inserting blocks does not renumber the blocks that later edits of the batch name,
    /// and an error names the address the edit was given; rows and cells alike. An edit of
    /// a block that an earlier edit deleted, or that lies inside one, is refused as
    /// [`EditError::NoSuchBlock`]. Blocks and rows the batch inserts have no address in
    /// `base`, so no later edit of the batch names them; blocks or rows it inserts after
    /// one block or row follow each other in the batch's order.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::Edit;
    /// let base = document.revision();
    /// let next = document.apply(base, &[
    ///     Edit::delete_block("p2".parse()?),
    ///     // The third paragraph of `base`, second after the deletion.
    ///     Edit::replace_text("p3".parse()?, "15 days", "30 days"),
    ///     Edit::replace_text("t1.r2.c3".parse()?, "4 500", "5 000"),
    /// ])?;
    /// # Ok(()) }
    /// ```
    pub fn apply(&mut self, base: Revision, edits: &[Edit]) -> Result<Revision, BatchError> {
        if base != self.revision() {
            return Err(BatchError::StaleRevision {
                base,
                current: self.revision(),
            });
        }
        if edits.is_empty() {
            return Ok(base);
        }
        // Fills parse paragraphs all over the part: read them ahead a window at a time,
        // not one each. An address names a block of `base`, which the document still is.
        if edits
            .iter()
            .any(|edit| matches!(edit, Edit::FillText { .. }))
        {
            self.read_ahead = self.plan_read_ahead(edits.iter().map(|edit| match edit {
                Edit::FillText { address, .. } => self.fill_paragraphs(address).ok(),
                _ => None,
            }));
        }
        let applied = self.apply_in_order(edits);
        self.forget_read_ahead();
        applied?;
        self.revision += 1;
        Ok(self.revision())
    }

    /// Applies `edits` in order, or undoes those applied and names the one refused.
    fn apply_in_order(&mut self, edits: &[Edit]) -> Result<(), BatchError> {
        // Once an edit renumbered blocks, later edits find their blocks by anchor.
        let anchors: Option<Vec<_>> = edits.iter().any(Edit::renumbers).then(|| {
            edits
                .iter()
                .map(|edit| self.anchor(edit.address()))
                .collect()
        });
        let mut renumbered = false;
        let mut journal = Journal::new();
        for (index, edit) in edits.iter().enumerate() {
            self.read_ahead.start_edit(index);
            let given = edit.address();
            let result = match &anchors {
                Some(anchors) if renumbered => {
                    match anchors[index].and_then(|anchor| self.address_of(anchor)) {
                        Some(now) => self
                            .apply_one(edit, &now, &mut journal)
                            .map_err(|error| error.at(given)),
                        None => Err(EditError::NoSuchBlock {
                            address: given.clone(),
                        }),
                    }
                }
                _ => self.apply_one(edit, given, &mut journal),
            };
            if let Err(error) = result {
                self.undo(journal);
                return Err(BatchError::Refused { index, error });
            }
            renumbered |= edit.renumbers();
        }
        Ok(())
    }

    /// Applies one edit of a batch to the block at `address`, recording what it overwrote
    /// in `journal`.
    fn apply_one(
        &mut self,
        edit: &Edit,
        address: &Address,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        match edit {
            Edit::ReplaceText {
                fragment,
                replacement,
                ..
            } => self.replace_recorded(address, fragment, replacement, journal),
            Edit::ReplaceAll {
                fragment,
                replacement,
                ..
            } => self
                .replace_all_recorded(address, fragment, replacement, journal)
                .map(drop),
            Edit::FillText { text, .. } => self.fill_recorded(address, text, journal),
            Edit::FormatText {
                fragment, format, ..
            } => self.format_recorded(address, fragment, *format, journal),
            Edit::SetParagraphStyle { style, .. } => {
                self.set_paragraph_style_recorded(address, *style, journal)
            }
            Edit::InsertPicture { after, picture, .. } => {
                self.insert_picture_recorded(address, after, picture, journal)
            }
            Edit::ReplacePicture { index, bytes, .. } => {
                self.replace_picture_recorded(address, *index, Cow::Borrowed(bytes), journal)
            }
            Edit::DeleteBlock { .. } => self.delete_recorded(address, journal),
            Edit::InsertRow { position, .. } => self
                .insert_row_recorded(address, *position, journal)
                .map(drop),
            #[cfg(feature = "markdown")]
            Edit::InsertMarkdown {
                position, markdown, ..
            } => self
                .insert_markdown_recorded(address, *position, markdown, journal)
                .map(drop),
        }
    }
}
