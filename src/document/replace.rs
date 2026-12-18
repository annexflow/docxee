//! Replacing a fragment of text inside a block, untracked or, while tracking, as a tracked
//! change (`tracked.rs`).

mod tracked;

use xot::{NameId, Node};

use super::Document;
use super::address::Address;
use super::edit::Journal;
use super::names::NO_BREAK_HYPHEN;
use super::paragraph::{Item, ItemKind, ParagraphText, ParagraphTree, Visibility};
use super::search;
use crate::{Boundary, EditError};
use tracked::{Marks, Path};

impl Document {
    /// Replaces the only occurrence of `fragment` in the block at `address` with
    /// `replacement`, keeping the formatting.
    ///
    /// The fragment is searched in the text of each paragraph of the block, as
    /// [`Document::block_text`] shows it; it never spans two paragraphs. It may span
    /// several runs: the new text then goes into the run where the fragment starts and
    /// takes its formatting, and the rest of the fragment is removed from the following
    /// runs. A tab, line feed or non-breaking hyphen (U+2011) in `replacement` becomes a
    /// `w:tab`, `w:br` or `w:noBreakHyphen` in that run. In the fragment, the replacement
    /// and the text searched, a carriage return counts as a line feed. The text around the
    /// fragment in the elements it touches is kept as written.
    ///
    /// Only the paragraph that holds the fragment is parsed and written anew; every other
    /// byte of the main part stays as it was.
    ///
    /// The edit is refused, and the document left unchanged, when the fragment is empty,
    /// is absent, occurs more than once (overlapping occurrences count, as
    /// [`Document::find`] reports them), or would cut a [`Boundary`]: a field, a bookmark,
    /// a link, a page break, or anything else that is not text between its ends or inside
    /// the text elements it touches, such as a symbol, a picture, a note reference or an
    /// XML comment. Replacing would move such content or lose what it is. An edit that would change the paragraph's text anywhere but in the
    /// fragment is refused as [`EditError::MalformedBlock`], and one that would grow the
    /// main part or the package past the [`Limits`](crate::Limits) the document was opened
    /// with as [`EditError::UnusablePart`], so that the saved file opens again.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// document.replace_text(&"p2".parse()?, "15 days", "30 days")?;
    /// # Ok(()) }
    /// ```
    pub fn replace_text(
        &mut self,
        address: &Address,
        fragment: &str,
        replacement: &str,
    ) -> Result<(), EditError> {
        self.run_alone(|document, journal| {
            document.replace_recorded(address, fragment, replacement, journal)
        })
    }

    /// Replaces a fragment as [`Document::replace_text`] does, recording in `journal` what
    /// the edit overwrote so that a batch can undo it.
    pub(super) fn replace_recorded(
        &mut self,
        address: &Address,
        fragment: &str,
        replacement: &str,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let fragment = search::line_feeds(fragment);
        let replacement = search::line_feeds(replacement);
        if fragment.is_empty() {
            return Err(EditError::EmptyFragment);
        }
        check_characters(&fragment)?;
        check_characters(&replacement)?;
        let (id, range) = self.locate(address, &fragment)?;
        self.replace_ranges(address, id, &[range], &replacement, journal)
    }

    /// Replaces every non-overlapping occurrence of `fragment` in a block and returns
    /// the count. Matches are chosen from left to right in each original paragraph.
    /// A replacement is never searched again. The same boundaries and formatting rules
    /// apply as for [`Document::replace_text`]. If no match exists or any match is
    /// refused, the entire block is left unchanged and the method returns an error.
    pub fn replace_all(
        &mut self,
        address: &Address,
        fragment: &str,
        replacement: &str,
    ) -> Result<usize, EditError> {
        let mut count = 0;
        self.run_alone(|document, journal| {
            count = document.replace_all_recorded(address, fragment, replacement, journal)?;
            Ok(())
        })?;
        Ok(count)
    }

    pub(super) fn replace_all_recorded(
        &mut self,
        address: &Address,
        fragment: &str,
        replacement: &str,
        journal: &mut Journal,
    ) -> Result<usize, EditError> {
        let fragment = search::line_feeds(fragment);
        let replacement = search::line_feeds(replacement);
        if fragment.is_empty() {
            return Err(EditError::EmptyFragment);
        }
        check_characters(&fragment)?;
        check_characters(&replacement)?;
        let paragraphs = self
            .block_paragraphs(address)
            .ok_or_else(|| EditError::NoSuchBlock {
                address: address.clone(),
            })?;
        let mut count = 0;
        for id in paragraphs {
            let text = search::line_feeds_in_text(&self.index.paragraphs[id].text);
            let ranges: Vec<_> = text
                .match_indices(fragment.as_ref())
                .map(|(start, hit)| start..start + hit.len())
                .collect();
            if ranges.is_empty() {
                continue;
            }
            let bytes = (replacement.len() as u64).saturating_mul(ranges.len() as u64);
            self.check_size(&self.main, bytes, self.total_size(bytes, None))?;
            self.replace_ranges(address, id, &ranges, &replacement, journal)?;
            count += ranges.len();
        }
        if count == 0 {
            return Err(EditError::FragmentNotFound {
                address: address.clone(),
            });
        }
        Ok(count)
    }

    // Keep just one journal entry per paragraph. Working backwards preserves the
    // original byte offsets. A split run can give an earlier match new nodes, so
    // refresh the text items before using them again.
    fn replace_ranges(
        &mut self,
        address: &Address,
        id: usize,
        ranges: &[std::ops::Range<usize>],
        replacement: &str,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        let cut = |boundary| EditError::CutsBoundary {
            address: address.clone(),
            boundary,
        };
        let tracking = self.tracking.clone();
        let mut ids = tracking
            .as_ref()
            .map(|_| self.new_change_ids())
            .transpose()?;
        let mut tracked = false;
        self.edit_paragraph(address, id, journal, |tree, original, visibility| {
            let mut expected = original.text.clone();
            let mut refreshed = None;
            for range in ranges.iter().rev() {
                let text = refreshed.as_ref().unwrap_or(original);
                if text.text != expected {
                    return Err(EditError::MalformedBlock {
                        address: address.clone(),
                        message: "a replacement changed surrounding text".to_owned(),
                    });
                }
                let path = tracking
                    .as_ref()
                    .map(|author| {
                        tree.tracked_path(text, range, visibility, author.author())
                            .map_err(cut)
                    })
                    .transpose()?;
                match path {
                    Some(Path::Tracked) => {
                        let ids = ids.as_mut().expect("tracked replacements have change ids");
                        let marks = Marks {
                            deletion: ids.take()?,
                            insertion: if replacement.is_empty() {
                                None
                            } else {
                                Some(ids.take()?)
                            },
                            tracking: tracking.as_ref().expect("a tracked path has an author"),
                        };
                        tree.replace_tracked(text, range.clone(), replacement, &marks);
                        tracked = true;
                    }
                    other => {
                        if let Some(boundary) =
                            tree.replace(text, range.clone(), replacement, visibility)
                        {
                            return Err(cut(boundary));
                        }
                        if let Some(Path::InPlace(own)) = other {
                            tree.remove_emptied(&own);
                        }
                    }
                }
                expected.replace_range(range.clone(), replacement);
                if range.start != ranges[0].start {
                    refreshed = Some(tree.text(visibility));
                }
            }
            Ok(expected)
        })?;
        if tracked {
            self.keep_change_ids(ids.expect("a tracked change has ids"), journal);
        }
        Ok(())
    }
}

impl ParagraphTree {
    /// Replaces the bytes `range` of `text` (this paragraph's text) with `replacement`,
    /// or returns the boundary that the range would cut and changes nothing.
    fn replace(
        &mut self,
        text: &ParagraphText,
        range: std::ops::Range<usize>,
        replacement: &str,
        visibility: Visibility<'_>,
    ) -> Option<Boundary> {
        let (start, end) = (range.start, range.end);
        let touched = text.touched(&range);
        let (Some(first), Some(last)) = (touched.first(), touched.last()) else {
            unreachable!("a non-empty match covers at least one item");
        };
        if let Some(boundary) = self.cut_boundary(&touched, visibility) {
            return Some(boundary);
        }

        // Items are whole characters, so a match starts and ends inside `w:t` items only,
        // and what lies around it there is text as written, kept as it is.
        let before = &text.text[first.range.start..start];
        let after = &text.text[end..last.range.end];
        let runs: Vec<Node> = touched
            .iter()
            .filter_map(|item| self.xot.parent(item.node))
            .collect();
        if touched.len() == 1 {
            self.write_text(first, joined(before, replacement, after));
        } else {
            self.write_text(first, joined(before, replacement, ""));
            for item in &touched[1..touched.len() - 1] {
                self.detach(item.node);
            }
            if after.is_empty() {
                self.detach(last.node);
            } else {
                self.set_element_text(last.node, after);
            }
        }
        for run in runs {
            self.remove_if_empty(run);
        }
        None
    }

    /// The first boundary that a fragment over the `touched` items would cut.
    ///
    /// A fragment cuts a break that is more than a line break, and alternate content,
    /// whose other branch it could not change. It cuts a wrapper (field, content control,
    /// tracked change, hyperlink, inline markup, ruby) when its ends sit in different
    /// wrappers, or leaves a wrapper docxee does not know. It cuts anything but text inside
    /// a touched item, which is written anew or removed. Between its ends it cuts hidden
    /// text, which would stay while the visible text around it moved; a marker (field
    /// character, bookmark, comment, permission range, the start of a wrapper); and any
    /// other element that is not text, which would end up after the new text.
    fn cut_boundary(&self, touched: &[Item], visibility: Visibility<'_>) -> Option<Boundary> {
        let (Some(first), Some(last)) = (touched.first(), touched.last()) else {
            return None;
        };
        let (first, last) = (first.node, last.node);
        let paragraph = self.paragraph;
        let names = &self.names;
        if touched
            .iter()
            .any(|item| item.kind == ItemKind::Break && self.is_special_break(item.node))
        {
            return Some(Boundary::Break);
        }
        let alternate = [names.alternate_content];
        if [first, last]
            .iter()
            .any(|&node| self.nearest(node, paragraph, &alternate).is_some())
        {
            return Some(Boundary::AlternateContent);
        }
        let wrappers: [(Boundary, &[NameId]); 6] = [
            (Boundary::Field, &[names.fld_simple]),
            (Boundary::ContentControl, &[names.sdt]),
            (
                Boundary::TrackedChange,
                &[names.ins, names.del, names.move_from, names.move_to],
            ),
            (Boundary::Hyperlink, &[names.hyperlink]),
            (
                Boundary::Markup,
                &[names.smart_tag, names.custom_xml, names.dir, names.bdo],
            ),
            (Boundary::Ruby, &[names.rt, names.ruby_base]),
        ];
        for (boundary, kinds) in wrappers {
            if self.nearest(first, paragraph, kinds) != self.nearest(last, paragraph, kinds) {
                return Some(boundary);
            }
        }
        // Every touched item is written anew or removed, and with it what it holds.
        if touched.iter().any(|item| !self.holds_only_text(item.node)) {
            return Some(Boundary::InlineContent);
        }
        // A wrapper that holds the first item but not the last starts before the first
        // item, where the walk between the ends below does not look.
        let left = self
            .xot
            .ancestors(first)
            .skip(1)
            .take_while(|&node| node != paragraph)
            .filter(|&wrapper| !self.xot.ancestors(last).any(|node| node == wrapper))
            .find_map(|wrapper| self.cut_between(wrapper));
        if left.is_some() {
            return left;
        }
        if first == last {
            return None;
        }
        let paragraph_style = self.paragraph_style(visibility.hiding);
        self.walk(|name| names.hides_structure(name))
            .into_iter()
            .skip_while(|&node| node != first)
            .skip(1)
            .take_while(|&node| node != last)
            .find_map(|node| {
                if let Some(run) = self.text_run(node)
                    && self.has_text(node)
                    && self.run_hidden(run, visibility, paragraph_style)
                {
                    return Some(Boundary::HiddenText);
                }
                self.cut_between(node)
            })
    }

    /// The boundary that an element between a fragment's ends, or a wrapper it leaves,
    /// makes for a replacement: a marker, or content that is not text.
    fn cut_between(&self, node: Node) -> Option<Boundary> {
        let name = self.name(node)?;
        self.marker(name)
            .or_else(|| (!self.is_text_markup(name)).then_some(Boundary::InlineContent))
    }

    pub(super) fn marker(&self, name: NameId) -> Option<Boundary> {
        let names = &self.names;
        let markers: [(Boundary, &[NameId]); 10] = [
            (
                Boundary::Field,
                &[
                    names.fld_char,
                    names.fld_simple,
                    names.instr_text,
                    names.del_instr_text,
                ],
            ),
            (
                Boundary::Bookmark,
                &[names.bookmark_start, names.bookmark_end],
            ),
            (
                Boundary::Comment,
                &[
                    names.comment_range_start,
                    names.comment_range_end,
                    names.comment_reference,
                ],
            ),
            (Boundary::ContentControl, &[names.sdt]),
            (
                Boundary::TrackedChange,
                &[
                    names.ins,
                    names.del,
                    names.move_from,
                    names.move_to,
                    names.move_from_range_start,
                    names.move_from_range_end,
                    names.move_to_range_start,
                    names.move_to_range_end,
                ],
            ),
            (Boundary::Hyperlink, &[names.hyperlink]),
            (
                Boundary::Markup,
                &[names.smart_tag, names.custom_xml, names.dir, names.bdo],
            ),
            (Boundary::Ruby, &[names.ruby, names.rt, names.ruby_base]),
            (Boundary::Permission, &[names.perm_start, names.perm_end]),
            (Boundary::AlternateContent, &[names.alternate_content]),
        ];
        markers
            .into_iter()
            .find(|(_, kinds)| kinds.contains(&name))
            .map(|(boundary, _)| boundary)
    }

    /// Whether an element between a fragment's ends is part of its text: a run, its
    /// properties, a text item, or a proofing or layout mark that Word rewrites anyway.
    fn is_text_markup(&self, name: NameId) -> bool {
        let names = &self.names;
        [
            names.r,
            names.r_pr,
            names.t,
            names.tab,
            names.br,
            names.cr,
            names.no_break_hyphen,
            names.proof_err,
            names.last_rendered_page_break,
        ]
        .contains(&name)
    }

    /// Whether a `w:br` is more than a line break: a page or column break, or one that
    /// clears floating objects. Written anew it would be a plain `w:br`.
    fn is_special_break(&self, node: Node) -> bool {
        let names = &self.names;
        if self.name(node) != Some(names.br) {
            return false;
        }
        let value = |attribute| self.xot.get_attribute(node, attribute);
        value(names.break_type).is_some_and(|kind| kind != "textWrapping")
            || value(names.break_clear).is_some_and(|clear| clear != "none")
    }

    /// The closest ancestor of `node` below `paragraph` whose name is one of `kinds`.
    pub(super) fn nearest(&self, node: Node, paragraph: Node, kinds: &[NameId]) -> Option<Node> {
        let xot = &self.xot;
        std::iter::successors(xot.parent(node), |&ancestor| xot.parent(ancestor))
            .take_while(|&ancestor| ancestor != paragraph)
            .find(|&ancestor| {
                self.name(ancestor)
                    .is_some_and(|name| kinds.contains(&name))
            })
    }

    /// Puts `pieces` where `item` is, inside the same run. A `w:t` item is reused when the
    /// pieces start with text; otherwise new elements go before it and the item is removed.
    fn write_text(&mut self, item: &Item, pieces: Vec<Piece>) {
        let mut pieces = pieces.into_iter().peekable();
        let reuse = item.kind == ItemKind::Text && matches!(pieces.peek(), Some(Piece::Text(_)));
        if reuse {
            let Some(Piece::Text(head)) = pieces.next() else {
                unreachable!("checked above");
            };
            self.set_element_text(item.node, &head);
            let mut previous = item.node;
            for piece in pieces {
                let node = self.new_piece(&piece);
                self.xot
                    .insert_after(previous, node)
                    .expect("a run child accepts a sibling");
                previous = node;
            }
        } else {
            for piece in pieces {
                let node = self.new_piece(&piece);
                self.xot
                    .insert_before(item.node, node)
                    .expect("a run child accepts a sibling");
            }
            self.detach(item.node);
        }
    }

    pub(super) fn new_piece(&mut self, piece: &Piece) -> Node {
        match piece {
            Piece::Text(text) => {
                let element = self.xot.new_element(self.names.t);
                self.set_element_text(element, text);
                element
            }
            Piece::Tab => self.xot.new_element(self.names.tab),
            Piece::Break => self.xot.new_element(self.names.br),
            Piece::NoBreakHyphen => self.xot.new_element(self.names.no_break_hyphen),
        }
    }

    /// Replaces the content of a `w:t` with `text`, marking it to preserve spaces when
    /// Word would otherwise trim or collapse them: white space at either end, or two
    /// spaces in a row.
    pub(super) fn set_element_text(&mut self, element: Node, text: &str) {
        let xot = &mut self.xot;
        let children: Vec<Node> = xot.children(element).collect();
        for child in children {
            xot.remove(child)
                .expect("a child of an element can be removed");
        }
        if !text.is_empty() {
            let node = xot.new_text(text);
            xot.append(element, node).expect("a w:t accepts text");
        }
        let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        let needs_preserve =
            text.starts_with(space) || text.ends_with(space) || text.contains("  ");
        if needs_preserve && xot.get_attribute(element, self.names.xml_space) != Some("preserve") {
            xot.set_attribute(element, self.names.xml_space, "preserve");
        }
    }

    /// Removes a run, or an insertion, that holds nothing but its properties, then any
    /// inline wrapper that this leaves empty.
    fn remove_if_empty(&mut self, run: Node) {
        let names = &self.names;
        let wrappers = [
            names.hyperlink,
            names.smart_tag,
            names.custom_xml,
            names.dir,
            names.bdo,
        ];
        let properties = [names.r_pr, names.smart_tag_pr, names.custom_xml_pr];
        let mut node = run;
        loop {
            let xot = &self.xot;
            if xot.is_removed(node) {
                return;
            }
            let empty = xot.children(node).all(|child| match self.name(child) {
                Some(name) => properties.contains(&name),
                None => xot
                    .text_str(child)
                    .is_some_and(|text| text.trim().is_empty()),
            });
            if !empty {
                return;
            }
            let parent = xot.parent(node);
            self.detach(node);
            match parent {
                Some(parent)
                    if self
                        .name(parent)
                        .is_some_and(|name| wrappers.contains(&name)) =>
                {
                    node = parent;
                }
                _ => return,
            }
        }
    }

    fn detach(&mut self, node: Node) {
        self.xot
            .remove(node)
            .expect("an element inside a paragraph can be removed");
    }
}

/// What a replacement writes into a run.
pub(super) enum Piece {
    Text(String),
    Tab,
    Break,
    NoBreakHyphen,
}

/// The pieces of a `w:t` cut around a fragment: `before` and `after` as they were written,
/// so that a tab or line feed there stays a character, and `replacement` in between with
/// its tabs, line feeds and non-breaking hyphens as elements. Neighbouring text is one
/// piece.
pub(super) fn joined(before: &str, replacement: &str, after: &str) -> Vec<Piece> {
    fn push_text(pieces: &mut Vec<Piece>, text: &str) {
        if text.is_empty() {
            return;
        }
        match pieces.last_mut() {
            Some(Piece::Text(last)) => last.push_str(text),
            _ => pieces.push(Piece::Text(text.to_owned())),
        }
    }
    let mut pieces = Vec::new();
    push_text(&mut pieces, before);
    let mut rest = replacement;
    while let Some(at) = rest.find(['\t', '\n', NO_BREAK_HYPHEN]) {
        push_text(&mut pieces, &rest[..at]);
        let character = rest[at..].chars().next().expect("found at a character");
        pieces.push(match character {
            '\t' => Piece::Tab,
            '\n' => Piece::Break,
            _ => Piece::NoBreakHyphen,
        });
        rest = &rest[at + character.len_utf8()..];
    }
    push_text(&mut pieces, rest);
    push_text(&mut pieces, after);
    pieces
}

/// Refuses characters outside the XML 1.0 `Char` production.
pub(super) fn check_characters(text: &str) -> Result<(), EditError> {
    match text
        .chars()
        .find(|&c| !matches!(c, '\t' | '\n' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..))
    {
        Some(character) => Err(EditError::InvalidCharacter { character }),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_characters_and_noncharacters_are_refused() {
        assert_eq!(
            check_characters("a\u{1}b"),
            Err(EditError::InvalidCharacter { character: '\u{1}' })
        );
        assert!(check_characters("\u{fffe}").is_err());
        assert!(check_characters("tab\tline\n€ 😀").is_ok());
    }
}
