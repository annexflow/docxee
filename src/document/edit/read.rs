//! Reading paragraphs for edits: one at a time, the paragraphs of a block in one pass, and
//! the paragraphs of a batch's fills ahead of its edits, in the order of the fills and
//! within a budget. Each reads a paragraph's current XML, as edited or as read ahead when
//! it has one, and otherwise the original bytes streamed out of the main part. See ADR
//! 0010.

use std::io;
use std::ops::Range;

use super::skip;
use crate::EditError;
use crate::document::Document;
use crate::document::address::Address;
use crate::document::paragraph::{ParagraphText, ParagraphTree, Visibility};

impl Document {
    /// Paragraph `id` of the block at `address` as [`Document::edit_paragraph`] starts
    /// from: its current XML parsed as a tree, what decides whether its text shows, and
    /// what it reads as, which must be what the index read. An edit that only checks a
    /// paragraph reads it here and changes nothing.
    pub(in crate::document) fn read_paragraph(
        &self,
        address: &Address,
        id: usize,
    ) -> Result<(ParagraphTree, Visibility<'_>, ParagraphText), EditError> {
        let original;
        let xml = match self.at_hand(id) {
            Some(xml) => xml,
            None => {
                let range = self.index.paragraphs[id].range.clone();
                original = self
                    .original_bytes(range)
                    .map_err(|message| malformed(address, message))?;
                &original
            }
        };
        self.parse_paragraph(address, id, xml)
    }

    /// Reads paragraphs `ids` of the block at `address`, in document order, as
    /// [`Document::read_paragraph`] reads one, and runs `check` on each until one is
    /// refused. Those not at hand are streamed out of the main part in one pass and parsed
    /// one at a time, so that checking a cell of many paragraphs reads the part once and
    /// holds one paragraph.
    pub(in crate::document) fn check_paragraphs(
        &self,
        address: &Address,
        ids: &[usize],
        mut check: impl FnMut(&ParagraphTree, &ParagraphText, Visibility<'_>) -> Result<(), EditError>,
    ) -> Result<(), EditError> {
        if ids.iter().all(|&id| self.at_hand(id).is_some()) {
            for &id in ids {
                let (tree, visibility, text) = self.read_paragraph(address, id)?;
                check(&tree, &text, visibility)?;
            }
            return Ok(());
        }
        self.package
            .stream_part(&self.main, |input| {
                let mut at = 0;
                for &id in ids {
                    let read = match self.at_hand(id) {
                        Some(xml) => self.parse_paragraph(address, id, xml),
                        None => {
                            let range = &self.index.paragraphs[id].range;
                            let gap = range
                                .start
                                .checked_sub(at)
                                .ok_or(io::ErrorKind::InvalidData)?;
                            skip(input, gap as u64)?;
                            let mut bytes = vec![0; range.len()];
                            input.read_exact(&mut bytes)?;
                            at = range.end;
                            match String::from_utf8(bytes) {
                                Ok(xml) => self.parse_paragraph(address, id, &xml),
                                Err(error) => Err(malformed(address, error.to_string())),
                            }
                        }
                    };
                    let checked =
                        read.and_then(|(tree, visibility, text)| check(&tree, &text, visibility));
                    if checked.is_err() {
                        return Ok(checked);
                    }
                }
                Ok(Ok(()))
            })
            .map_err(|error| malformed(address, error.to_string()))?
    }

    /// The current XML of paragraph `id` when it needs no read of the main part: as an
    /// edit left it, or as a batch read it ahead.
    pub(in crate::document) fn at_hand(&self, id: usize) -> Option<&str> {
        self.edits
            .get(&id)
            .map(String::as_str)
            .or_else(|| self.read_ahead.window.get(id))
    }

    /// Paragraph `id` of the block at `address` parsed from its current XML, `xml`, as
    /// [`Document::read_paragraph`] returns it.
    fn parse_paragraph(
        &self,
        address: &Address,
        id: usize,
        xml: &str,
    ) -> Result<(ParagraphTree, Visibility<'_>, ParagraphText), EditError> {
        let paragraph = &self.index.paragraphs[id];
        let tree =
            ParagraphTree::parse(xml, &self.index.bindings(paragraph.scope), self.index.word)
                .map_err(|message| malformed(address, message))?;
        let visibility = Visibility {
            hiding: &self.hiding,
            table: paragraph.table,
            fields: self.index.fields(id),
        };
        let text = tree.text(visibility);
        if text.text.as_str() != &*paragraph.text {
            return Err(malformed(
                address,
                "the paragraph reads differently as a tree than while streaming".to_owned(),
            ));
        }
        Ok((tree, visibility, text))
    }

    /// Plans what a batch reads ahead, given for each of its edits, in order, the
    /// paragraphs it parses when it is a fill whose block was found. A paragraph is planned
    /// once, with the first fill that parses it, and not at all when it has hidden text,
    /// which a fill refuses, or its XML is at hand: edited or inserted, it has no bytes of
    /// its own in the main part. Each fill then calls [`Document::read_ahead`]: a batch
    /// whose fills each streamed their paragraphs out of the part would read the part up to
    /// each of them, as many times as it has fills.
    pub(in crate::document) fn plan_read_ahead(
        &self,
        edits: impl ExactSizeIterator<Item = Option<Vec<usize>>>,
    ) -> ReadAhead {
        let paragraphs = &self.index.paragraphs;
        // A bit for each paragraph of the document: whether a fill before planned it.
        let mut seen = vec![0_u64; paragraphs.len().div_ceil(64)];
        let mut first_time = |id: usize| {
            let (word, bit) = (&mut seen[id / 64], 1 << (id % 64));
            let first = *word & bit == 0;
            *word |= bit;
            first
        };
        let mut plan = ReadAhead {
            starts: Vec::with_capacity(edits.len() + 1),
            ..ReadAhead::default()
        };
        for ids in edits {
            plan.starts.push(plan.planned.len());
            plan.planned.extend(ids.into_iter().flatten().filter(|&id| {
                !paragraphs[id].hidden && !self.edits.contains_key(&id) && first_time(id)
            }));
        }
        if plan.planned.is_empty() {
            return ReadAhead::default();
        }
        plan.starts.push(plan.planned.len());
        plan.planned.shrink_to_fit();
        plan
    }

    /// Has what the fill being applied planned read ahead, when some of it is not at hand:
    /// reads, in one pass over the main part and in place of the window read before, the
    /// original XML of the paragraphs that this fill and the fills after it in the batch
    /// planned, whole fills at a time, at most [`READ_AHEAD_BYTES`] in all. The pass reads
    /// the part up to the farthest of them, which the fill that parses it would read up to
    /// alone, so that a batch reads the part once for each window whatever the order of its
    /// fills; a paragraph that a later fill parses again once its window has passed is read
    /// alone. Paragraphs edited since the plan have their XML at hand and are left out.
    /// A fill whose paragraphs take more than the budget, or a read that fails, reads them
    /// when it parses them, which then reports what it meets; after a failed read, the
    /// batch reads nothing more ahead.
    pub(in crate::document) fn read_ahead(&mut self) {
        let plan = &self.read_ahead;
        let edit = plan.edit;
        if plan
            .planned_by(edit)
            .iter()
            .all(|&id| self.at_hand(id).is_some())
        {
            return;
        }
        // What was read before served fills before this one, and goes first, so that a
        // batch holds one window at a time.
        self.read_ahead.window = Window::default();
        let plan = &self.read_ahead;
        let paragraphs = &self.index.paragraphs;
        let unread = |id: &&usize| !self.edits.contains_key(id);
        let (mut left, mut count, mut length, mut end) = (READ_AHEAD_BYTES, 0, 0, edit);
        while end + 1 < plan.starts.len() {
            let ids = plan.planned_by(end).iter().filter(unread);
            let (fill_count, fill_length) = ids.fold((0, 0), |(count, length), &id| {
                (count + 1, length + paragraphs[id].range.len())
            });
            let cost = fill_length.saturating_add(fill_count * READ_AHEAD_ENTRY);
            let Some(rest) = left.checked_sub(cost) else {
                break;
            };
            (left, count, length, end) = (rest, count + fill_count, length + fill_length, end + 1);
        }
        if count == 0 {
            return;
        }
        let window = &plan.planned[plan.starts[edit]..plan.starts[end]];
        let mut ends: Vec<(usize, usize)> = Vec::with_capacity(count);
        ends.extend(window.iter().filter(unread).map(|&id| (id, 0)));
        // Paragraphs of the original part are numbered in the order they stand in it.
        ends.sort_unstable_by_key(|&(id, _)| id);
        let read = self.package.stream_part(&self.main, |input| {
            let mut xml = Vec::with_capacity(length);
            let mut at = 0;
            for (id, end) in &mut ends {
                let range = &paragraphs[*id].range;
                let gap = range
                    .start
                    .checked_sub(at)
                    .ok_or(io::ErrorKind::InvalidData)?;
                skip(input, gap as u64)?;
                let start = xml.len();
                xml.resize(start + range.len(), 0);
                input.read_exact(&mut xml[start..])?;
                at = range.end;
                *end = xml.len();
            }
            String::from_utf8(xml).map_err(|_| io::ErrorKind::InvalidData.into())
        });
        match read {
            Ok(xml) => self.read_ahead.window = Window { ends, xml },
            Err(_) => self.read_ahead = ReadAhead::default(),
        }
    }

    /// Drops what [`Document::plan_read_ahead`] planned and what was read for it.
    pub(in crate::document) fn forget_read_ahead(&mut self) {
        self.read_ahead = ReadAhead::default();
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

/// What a batch reads ahead for its fills: the paragraphs they parse, in the order of the
/// fills, and the original XML of those read in the last pass. See ADR 0010.
#[derive(Debug, Default)]
pub(in crate::document) struct ReadAhead {
    /// Paragraphs the batch's fills parse, in the order of the fills, each once.
    planned: Vec<usize>,
    /// Where the paragraphs that each edit of the batch planned start in `planned`, and
    /// where the last edit's end; empty when the batch planned none.
    starts: Vec<usize>,
    /// Index in the batch of the edit being applied.
    edit: usize,
    /// What the last pass read.
    window: Window,
}

impl ReadAhead {
    /// Tells the plan which edit of the batch is applied next: a fill reads ahead from its
    /// own place in the plan.
    pub(in crate::document) fn start_edit(&mut self, index: usize) {
        self.edit = index;
    }

    /// The paragraphs that edit `edit` of the batch planned: none for an edit that is not
    /// a fill, or when the batch planned none.
    fn planned_by(&self, edit: usize) -> &[usize] {
        match (self.starts.get(edit), self.starts.get(edit + 1)) {
            (Some(&start), Some(&end)) => &self.planned[start..end],
            _ => &[],
        }
    }
}

/// The original XML of paragraphs read in one pass, one after another in one buffer, so
/// that what the window holds is what it counts.
#[derive(Debug, Default)]
struct Window {
    /// Each paragraph read, by its index in ascending order, with where its XML ends in
    /// `xml`; it starts where the one before ends.
    ends: Vec<(usize, usize)>,
    xml: String,
}

impl Window {
    /// The XML of paragraph `id`, when the window holds it.
    fn get(&self, id: usize) -> Option<&str> {
        let at = self.ends.binary_search_by_key(&id, |&(id, _)| id).ok()?;
        let start = at.checked_sub(1).map_or(0, |before| self.ends[before].1);
        Some(&self.xml[start..self.ends[at].1])
    }
}

/// The most a batch holds read ahead at a time: the XML of its paragraphs, and
/// [`READ_AHEAD_ENTRY`] for each. Thousands of blanks of a few hundred bytes each fit in
/// one pass; a batch of more reads the part again for the rest.
const READ_AHEAD_BYTES: usize = 1 << 20;

/// What keeping one paragraph read ahead costs besides its XML: its entry in
/// [`Window::ends`], whose buffers are allocated to the size the window needs.
const READ_AHEAD_ENTRY: usize = size_of::<(usize, usize)>();

/// The refusal of an edit of the block at `address` whose paragraph cannot be read as the
/// index read it.
pub(super) fn malformed(address: &Address, message: String) -> EditError {
    EditError::MalformedBlock {
        address: address.clone(),
        message,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::delete::tests::docx;

    /// The budget counts what a window allocates, so it holds however small the paragraphs:
    /// a batch that fills two hundred thousand `<w:p/>`, 1.2 MB of XML, reads ahead as many
    /// as fit in a mebibyte with their entries, where counting their XML alone would keep
    /// nearly four times that.
    #[test]
    fn a_window_allocates_no_more_than_its_budget() {
        let count = 200_000;
        let mut document = Document::open(docx(&"<w:p/>".repeat(count))).expect("opens");
        document.read_ahead = document.plan_read_ahead((0..count).map(|id| Some(vec![id])));
        document.read_ahead.start_edit(0);
        document.read_ahead();
        let window = &document.read_ahead.window;
        let held = window.xml.capacity() + window.ends.capacity() * size_of::<(usize, usize)>();
        assert!(held <= READ_AHEAD_BYTES, "the window holds {held} bytes");
        assert!(
            held > READ_AHEAD_BYTES - 64,
            "the window holds {held} bytes, short of what fits"
        );
    }
}
