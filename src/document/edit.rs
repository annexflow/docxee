//! The editing core: a paragraph edited through its tree, and the journal that lets a batch
//! undo what its edits overwrote or deleted. How the paragraph is read is in `read.rs`. See
//! ADR 0004.

mod read;

use std::io::{self, Read};
use std::mem;

pub(super) use read::ReadAhead;
use read::malformed;

use super::Document;
use super::address::Address;
use super::block_style::too_many_ids;
use super::delete::Deleted;
use super::index::Flags;
use super::inserted::Fresh;
use super::paragraph::{ParagraphText, ParagraphTree, Visibility};
use super::picture::PictureIds;
use super::row::{RowDeletion, RowInsertion};
use super::{content_types, relationships};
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
    /// in `journal`, and its style is read again from the tree, so that an edit of its
    /// properties shows in the outline. Nothing changes when `change` or a check refuses.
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
        let (mut tree, visibility, before) = self.read_paragraph(address, id)?;
        let expected = change(&mut tree, &before, visibility)?;
        // Misplaced markup, such as a run's properties after its first child, could make
        // an edit change text it does not edit.
        let after = tree.text(visibility);
        if after.text != expected {
            return Err(malformed(
                address,
                "the edit would change text it does not edit".to_owned(),
            ));
        }
        let xml = tree
            .to_xml()
            .map_err(|message| malformed(address, message))?;
        let main_size = self.main_size - self.paragraph_length(id) as u64 + xml.len() as u64;
        self.check_size(&self.main, main_size, self.total_size(main_size, None))?;
        let style = (self.index.styles.position(tree.style_id()))
            .ok_or_else(|| too_many_ids(&self.main))?;
        self.main_size = main_size;
        let style = self.index.set_style(id, style);
        let changes = tree.changes();
        let paragraph = &mut self.index.paragraphs[id];
        let text = mem::replace(&mut paragraph.text, after.text.into_boxed_str());
        let flags = paragraph.flags;
        paragraph.flags = flags.with_text(after.hidden, changes);
        let xml = self.edits.insert(id, xml);
        journal.push(Overwritten::Paragraph {
            id,
            text,
            flags,
            style,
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
                    flags,
                    style,
                    xml,
                } => {
                    let length = xml
                        .as_ref()
                        .map_or(self.index.paragraphs[id].range.len(), String::len);
                    self.main_size =
                        self.main_size + length as u64 - self.paragraph_length(id) as u64;
                    self.index.set_style(id, style);
                    let paragraph = &mut self.index.paragraphs[id];
                    paragraph.text = text;
                    paragraph.flags = flags;
                    match xml {
                        Some(xml) => self.edits.insert(id, xml),
                        None => self.edits.remove(&id),
                    };
                }
                Overwritten::Part { name, held } => {
                    match held {
                        Some(held) => self.hold(name, held),
                        None => self.unhold(&name),
                    };
                }
                Overwritten::Block(deleted) => self.restore(deleted),
                #[cfg(feature = "markdown")]
                Overwritten::Inserted(inserted) => self.uninsert(inserted),
                Overwritten::RowInserted(inserted) => self.uninsert_row(inserted),
                Overwritten::RowDeleted(deleted) => self.restore_row(deleted),
                Overwritten::ChangeIds(next) => self.restore_change_ids(next),
            }
        }
    }

    /// Length of a paragraph's current XML: as edited, or as in the original main part.
    fn paragraph_length(&self, id: usize) -> usize {
        self.edits
            .get(&id)
            .map_or(self.index.paragraphs[id].range.len(), String::len)
    }
}

/// What successful edits of a batch overwrote, in the order they ran, and what the batch
/// keeps read while it runs.
#[derive(Default)]
pub(super) struct Journal {
    overwritten: Vec<Overwritten>,
    /// The relationships part the batch adds to, read once: see `relationships.rs`.
    pub(super) relationships: Option<relationships::Cached>,
    /// The content types part the batch adds to, read once: see `content_types.rs`.
    pub(super) content_types: Option<content_types::Cached>,
    /// What the batch keeps to name new pictures: see `picture/ids.rs`.
    pub(super) pictures: Option<PictureIds>,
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

    /// What edits overwrote after the first `start`, in the order they ran.
    pub(super) fn since(&self, start: usize) -> &[Overwritten] {
        &self.overwritten[start..]
    }

    /// How many records the journal holds.
    pub(super) fn len(&self) -> usize {
        self.overwritten.len()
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
        /// Whether it had hidden text, and its tracked changes.
        flags: Flags,
        /// The position of its style's id in [`Index::styles`](super::index::Index::styles).
        style: usize,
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
    /// The id that the next tracked change was to take, if a tracked edit had taken one,
    /// before an edit took ids.
    ChangeIds(Option<u64>),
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

    /// An edit reads the paragraph's tracked changes again from the tree it leaves, as it
    /// reads its hidden text, and undoing the edit restores what the index had.
    #[test]
    fn an_edit_updates_the_changes_and_undoing_it_restores_them() {
        let mut document = Document::open(REPORT).expect("opens");
        let p1: Address = "p1".parse().expect("an address");
        let tracked = |document: &Document| {
            let block = document.blocks().next().expect("a first block");
            (block.has_tracked_changes(), document.has_tracked_changes())
        };
        assert_eq!(tracked(&document), (false, false));
        let mut journal = Journal::new();
        document
            .edit_paragraph(&p1, 0, &mut journal, |tree, text, _| {
                let insertion = tree.xot.new_element(tree.names.ins);
                tree.xot
                    .append(tree.paragraph, insertion)
                    .expect("an element can be appended");
                Ok(text.text.clone())
            })
            .expect("edits");
        assert_eq!(tracked(&document), (true, true));
        document.undo(journal);
        assert_eq!(tracked(&document), (false, false));
    }

    /// The tree of every paragraph of the fixtures reads the tracked changes the index read
    /// for it, and so does that of every `.docx` file in the directory `DOCXEE_CORPUS`
    /// names, when it names one: documents that Word and others wrote, beside the markup
    /// the unit tests of `index.rs` place by hand.
    #[test]
    fn the_trees_of_the_fixtures_and_the_corpus_read_the_changes_the_index_read() {
        let mut documents = vec![
            REPORT.to_vec(),
            include_bytes!("../../tests/fixtures/textutil/contract-ru.docx").to_vec(),
        ];
        if let Some(corpus) = std::env::var_os("DOCXEE_CORPUS") {
            for entry in std::fs::read_dir(corpus).expect("the corpus is a directory") {
                let path = entry.expect("the corpus lists").path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "docx")
                {
                    documents.push(std::fs::read(&path).expect("a corpus file reads"));
                }
            }
        }
        // The address is named only in errors.
        let address: Address = "p1".parse().expect("an address");
        for bytes in documents {
            let Ok(document) = Document::open(bytes) else {
                continue;
            };
            let paragraphs = &document.index.paragraphs;
            let ids: Vec<usize> = (0..paragraphs.len()).collect();
            let mut next = ids.iter();
            document
                .check_paragraphs(&address, &ids, |tree, _, _| {
                    let id = *next.next().expect("one paragraph at a time");
                    assert_eq!(
                        tree.changes(),
                        paragraphs[id].changes(),
                        "paragraph {id} of {} bytes",
                        paragraphs[id].range.len()
                    );
                    Ok(())
                })
                .expect("every paragraph reads");
            assert!(next.next().is_none(), "every paragraph was read");
        }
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
