//! The editing core: a paragraph edited through its tree, and the journal that lets a batch
//! undo what its edits overwrote or deleted. See ADR 0004.

use std::io::{self, Read};
use std::mem;
use std::ops::Range;

use super::Document;
use super::address::Address;
use super::delete::Deleted;
use super::inserted::Fresh;
use super::paragraph::{ParagraphText, ParagraphTree, Visibility};
use super::relationships::Cached;
use super::row::{RowDeletion, RowInsertion};
use crate::EditError;

impl Document {
    /// Runs one edit outside a batch, as a batch of one: if it is refused, what it
    /// recorded before the refusal is undone; if it applies, the revision moves.
    ///
    /// Every public edit method goes through here, so that an edit of several steps, such
    /// as a part written before a paragraph is refused, leaves nothing behind.
    pub(super) fn run_alone(
        &mut self,
        edit: impl FnOnce(&mut Self, &mut Journal) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        let mut journal = Journal::new();
        if let Err(error) = edit(self, &mut journal) {
            self.undo(journal);
            return Err(error);
        }
        self.revision += 1;
        Ok(())
    }

    /// Edits paragraph `id` of the block at `address` through its tree.
    ///
    /// The paragraph's current XML is parsed and must read as the index does. `change`
    /// edits the tree, given what the paragraph reads as, and returns the text it must
    /// read as afterwards; the paragraph is then checked against it, written and recorded
    /// in `journal`. Nothing changes when `change` or a check refuses.
    pub(super) fn edit_paragraph(
        &mut self,
        address: &Address,
        id: usize,
        journal: &mut Journal,
        change: impl FnOnce(
            &mut ParagraphTree,
            &ParagraphText,
            Visibility<'_>,
        ) -> Result<String, EditError>,
    ) -> Result<(), EditError> {
        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message,
        };
        let mut tree = self.paragraph_tree(id).map_err(malformed)?;
        let visibility = Visibility {
            hiding: &self.hiding,
            table: self.index.paragraphs[id].table,
            fields: self.index.fields(id),
        };
        let before = tree.text(visibility);
        if before.text.as_str() != &*self.index.paragraphs[id].text {
            return Err(malformed(
                "the paragraph reads differently as a tree than while streaming".to_owned(),
            ));
        }
        let expected = change(&mut tree, &before, visibility)?;
        // Misplaced markup, such as a run's properties after its first child, could make
        // an edit change text it does not edit.
        let after = tree.text(visibility);
        if after.text != expected {
            return Err(malformed(
                "the edit would change text it does not edit".to_owned(),
            ));
        }
        let xml = tree.to_xml().map_err(malformed)?;
        let main_size = self.main_size - self.paragraph_length(id) as u64 + xml.len() as u64;
        self.check_size(&self.main, main_size, self.total_size(main_size, None))?;
        self.main_size = main_size;
        let paragraph = &mut self.index.paragraphs[id];
        let text = mem::replace(&mut paragraph.text, after.text.into_boxed_str());
        let hidden = mem::replace(&mut paragraph.hidden, after.hidden);
        let xml = self.edits.insert(id, xml);
        journal.push(Overwritten::Paragraph {
            id,
            text,
            hidden,
            xml,
        });
        Ok(())
    }

    /// Undoes recorded edits, latest first.
    pub(super) fn undo(&mut self, journal: Journal) {
        for overwritten in journal.into_iter().rev() {
            match overwritten {
                Overwritten::Paragraph {
                    id,
                    text,
                    hidden,
                    xml,
                } => {
                    let length = xml
                        .as_ref()
                        .map_or(self.index.paragraphs[id].range.len(), String::len);
                    self.main_size =
                        self.main_size + length as u64 - self.paragraph_length(id) as u64;
                    let paragraph = &mut self.index.paragraphs[id];
                    paragraph.text = text;
                    paragraph.hidden = hidden;
                    match xml {
                        Some(xml) => self.edits.insert(id, xml),
                        None => self.edits.remove(&id),
                    };
                }
                Overwritten::Part { name, held } => {
                    match held {
                        Some(held) => self.parts.insert(name, held),
                        None => self.parts.remove(&name),
                    };
                }
                Overwritten::Block(deleted) => self.restore(deleted),
                #[cfg(feature = "markdown")]
                Overwritten::Inserted(inserted) => self.uninsert(inserted),
                Overwritten::RowInserted(inserted) => self.uninsert_row(inserted),
                Overwritten::RowDeleted(deleted) => self.restore_row(deleted),
            }
        }
    }

    /// Length of a paragraph's current XML: as edited, or as in the original main part.
    fn paragraph_length(&self, id: usize) -> usize {
        self.edits
            .get(&id)
            .map_or(self.index.paragraphs[id].range.len(), String::len)
    }

    /// The current XML of a paragraph parsed as a tree: the edited XML, or the original
    /// bytes streamed out of the package.
    fn paragraph_tree(&self, id: usize) -> Result<ParagraphTree, String> {
        let paragraph = &self.index.paragraphs[id];
        let original;
        let xml = match self.edits.get(&id) {
            Some(xml) => xml.as_str(),
            None => {
                original = self.original_bytes(paragraph.range.clone())?;
                &original
            }
        };
        ParagraphTree::parse(xml, &self.index.bindings(paragraph.scope), self.index.word)
    }

    /// Bytes of the original main part in `range`, streamed without keeping the rest.
    fn original_bytes(&self, range: Range<usize>) -> Result<String, String> {
        let bytes = self
            .package
            .stream_part(&self.main, |input| {
                skip(input, range.start as u64)?;
                let mut bytes = vec![0; range.len()];
                input.read_exact(&mut bytes)?;
                Ok(bytes)
            })
            .map_err(|error| error.to_string())?;
        String::from_utf8(bytes).map_err(|error| error.to_string())
    }
}

/// What successful edits of a batch overwrote, in the order they ran, and what the batch
/// keeps read while it runs.
#[derive(Default)]
pub(super) struct Journal {
    overwritten: Vec<Overwritten>,
    /// The relationships part the batch adds to, read once: see `relationships.rs`.
    pub(super) relationships: Option<Cached>,
}

impl Journal {
    pub(super) fn new() -> Self {
        Self::default()
    }

    pub(super) fn push(&mut self, overwritten: Overwritten) {
        self.overwritten.push(overwritten);
    }

    #[cfg(test)]
    pub(super) fn is_empty(&self) -> bool {
        self.overwritten.is_empty()
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = &Overwritten> {
        self.overwritten.iter()
    }
}

impl IntoIterator for Journal {
    type Item = Overwritten;
    type IntoIter = std::vec::IntoIter<Overwritten>;

    fn into_iter(self) -> Self::IntoIter {
        self.overwritten.into_iter()
    }
}

/// What one edit overwrote.
pub(super) enum Overwritten {
    /// A paragraph of the main part.
    Paragraph {
        id: usize,
        text: Box<str>,
        hidden: bool,
        /// The paragraph's edited XML, if an earlier edit had changed it.
        xml: Option<String>,
    },
    /// A part other than the main part, written or removed.
    Part {
        /// Canonical name of the part.
        name: String,
        /// What earlier edits had left for the part, if any had touched it: its bytes, or
        /// `None` when one had removed it.
        held: Option<Option<Vec<u8>>>,
    },
    /// A block of the main part, deleted.
    Block(Deleted),
    /// Blocks inserted into the main part.
    #[cfg(feature = "markdown")]
    Inserted(super::insert::Inserted),
    /// A table row inserted into the main part.
    RowInserted(RowInsertion),
    /// A table row of the main part, deleted.
    RowDeleted(RowDeletion),
}

impl Overwritten {
    /// What the batch had inserted before, when this records an insertion.
    pub(super) fn fresh(&self) -> Option<Fresh> {
        match self {
            #[cfg(feature = "markdown")]
            Self::Inserted(inserted) => Some(inserted.fresh()),
            Self::RowInserted(inserted) => Some(inserted.fresh()),
            _ => None,
        }
    }
}

/// Reads and drops exactly `count` bytes.
pub(super) fn skip(input: &mut dyn Read, count: u64) -> io::Result<()> {
    let skipped = io::copy(&mut input.take(count), &mut io::sink())?;
    if skipped != count {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const REPORT: &[u8] = include_bytes!("../../tests/fixtures/textutil/report-en.docx");

    /// Every kind of paragraph edit relies on this: an edit refused by its own change, or
    /// by the check that the paragraph reads as the edit says, leaves nothing behind.
    #[test]
    fn a_refused_paragraph_edit_changes_nothing() {
        let mut document = Document::open(REPORT).expect("opens");
        let p1: Address = "p1".parse().expect("an address");
        let mut journal = Journal::new();
        let refused = document.edit_paragraph(&p1, 0, &mut journal, |_, _, _| {
            Err(EditError::EmptyFragment)
        });
        assert_eq!(refused, Err(EditError::EmptyFragment));
        let refused = document.edit_paragraph(&p1, 0, &mut journal, |tree, text, visibility| {
            let run = tree
                .text_run(text.items[0].node)
                .expect("text sits in a run");
            tree.xot.remove(run).expect("a run can be removed");
            assert_eq!(tree.text(visibility).text, "");
            Ok(text.text.clone())
        });
        assert!(
            matches!(refused, Err(EditError::MalformedBlock { ref message, .. }) if message.contains("does not edit")),
            "{refused:?}"
        );
        assert!(journal.is_empty());
        assert!(!document.is_edited());
        assert_eq!(
            document.block_text(&p1).as_deref(),
            Some("Quarterly report")
        );
    }

    /// A standalone edit of several steps, refused after it wrote a part and edited a
    /// paragraph, leaves the document as it was and does not move the revision.
    #[test]
    fn a_standalone_edit_refused_midway_leaves_nothing_behind() {
        let mut document = Document::open(REPORT).expect("opens");
        let p1: Address = "p1".parse().expect("an address");
        let revision = document.revision();
        let refused = document.run_alone(|document, journal| {
            document.set_part("word/media/image1.png", b"picture".to_vec(), journal)?;
            document.replace_recorded(&p1, "Quarterly", "Annual", journal)?;
            Err(EditError::EmptyFragment)
        });
        assert_eq!(refused, Err(EditError::EmptyFragment));
        assert_eq!(document.revision(), revision);
        assert!(!document.is_edited());
        assert_eq!(
            document.block_text(&p1).as_deref(),
            Some("Quarterly report")
        );
        assert_eq!(
            document.save().expect("saves"),
            document.package().save().expect("saves")
        );
    }
}
