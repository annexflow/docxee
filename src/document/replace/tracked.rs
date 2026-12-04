//! Replacing a fragment as a tracked change: the runs of the fragment wrapped in a
//! deletion, and the new text in a run inside an insertion after it. See ADR 0015.

use std::ops::Range;

use xot::Node;

use super::joined;
use crate::Boundary;
use crate::document::Tracking;
use crate::document::paragraph::{ParagraphText, ParagraphTree, Visibility};

/// How a fragment is replaced while tracking.
pub(super) enum Path {
    /// In place, untracked: the fragment lies wholly inside insertions of the tracking
    /// author, listed innermost first, which Word changes in place too.
    InPlace(Vec<Node>),
    /// As a deletion of the fragment and an insertion of the replacement.
    Tracked,
}

/// What a tracked replacement records: the ids of its deletion and of its insertion, none
/// for an empty replacement, and who made it, when.
pub(super) struct Marks<'a> {
    pub(super) deletion: u64,
    pub(super) insertion: Option<u64>,
    pub(super) tracking: &'a Tracking,
}

impl ParagraphTree {
    /// How the bytes `range` of `text` (this paragraph's text) are replaced while
    /// tracking, or the boundary a replacement would cut, changing nothing.
    ///
    /// A tracked replacement refuses what an untracked one refuses
    /// ([`ParagraphTree::cut_boundary`]), and also a fragment inside a change that is not
    /// an insertion of the tracking author, such as another author's insertion or a move,
    /// and runs whose formatting is a tracked change: the new run would copy the change.
    /// Deleted text is not part of the paragraph's text, so no fragment lies in a deletion.
    /// Outside changes, it refuses what [`ParagraphTree::unwrappable`] finds.
    pub(super) fn tracked_path(
        &self,
        text: &ParagraphText,
        range: &Range<usize>,
        visibility: Visibility<'_>,
        author: &str,
    ) -> Result<Path, Boundary> {
        let touched = text.touched(range);
        if let Some(boundary) = self.cut_boundary(&touched, visibility) {
            return Err(boundary);
        }
        let runs = self.runs_of(&touched);
        if runs.iter().any(|&run| self.has_formatting_change(run)) {
            return Err(Boundary::TrackedChange);
        }
        // The fragment's ends share their changes, and none starts between them.
        let names = &self.names;
        let first = touched
            .first()
            .expect("a non-empty match covers at least one item")
            .node;
        let changes = [names.ins, names.del, names.move_from, names.move_to];
        let wrappers: Vec<Node> = self
            .xot
            .ancestors(first)
            .skip(1)
            .take_while(|&node| node != self.paragraph)
            .filter(|&node| self.name(node).is_some_and(|name| changes.contains(&name)))
            .collect();
        if wrappers.is_empty() {
            return match self.unwrappable(&runs) {
                Some(boundary) => Err(boundary),
                None => Ok(Path::Tracked),
            };
        }
        let own = wrappers.iter().all(|&wrapper| {
            self.name(wrapper) == Some(names.ins)
                && self.xot.get_attribute(wrapper, names.author) == Some(author)
        });
        if own {
            Ok(Path::InPlace(wrappers))
        } else {
            Err(Boundary::TrackedChange)
        }
    }

    /// What keeps the `runs` of a fragment, in document order, from moving into one
    /// deletion as they are, if anything.
    ///
    /// The runs must share a parent that holds a deletion beside text: the paragraph, a
    /// hyperlink, a simple field, a content control, a smart tag, custom XML or a
    /// bidirectional embedding. Ruby text is refused until a document made in Word shows
    /// how Word tracks it, and so is an element docxee does not know. Between the first
    /// run and the last, every element must be a run with no run inside it, or an empty
    /// proofing mark: the text of a run nested in another, or in a proofing mark, would
    /// stay live inside the deletion.
    fn unwrappable(&self, runs: &[Node]) -> Option<Boundary> {
        let names = &self.names;
        let (Some(&first), Some(&last)) = (runs.first(), runs.last()) else {
            unreachable!("a non-empty match covers at least one run");
        };
        let parent = self.xot.parent(first).expect("a run has a parent");
        if runs.iter().any(|&run| self.xot.parent(run) != Some(parent)) {
            return Some(Boundary::InlineContent);
        }
        let holders = [
            names.hyperlink,
            names.fld_simple,
            names.sdt_content,
            names.smart_tag,
            names.custom_xml,
            names.dir,
            names.bdo,
        ];
        match self.name(parent) {
            _ if parent == self.paragraph => {}
            Some(name) if name == names.rt || name == names.ruby_base => {
                return Some(Boundary::Ruby);
            }
            Some(name) if holders.contains(&name) => {}
            _ => return Some(Boundary::InlineContent),
        }
        let fits = |node: Node| match self.name(node) {
            Some(name) if name == names.r => !self
                .xot
                .descendants(node)
                .skip(1)
                .any(|inner| self.name(inner) == Some(names.r)),
            Some(name) if name == names.proof_err => self.xot.first_child(node).is_none(),
            Some(_) => false,
            None => true,
        };
        let between = |nodes: &[Node]| {
            let mut inner = nodes.iter().filter(|&&node| node != first && node != last);
            inner.all(|&node| fits(node))
        };
        match self.siblings(first, last) {
            Some(nodes) if between(&nodes) => None,
            _ => Some(Boundary::InlineContent),
        }
    }

    /// The nodes from `first` to `last`, a later sibling of it, or `None` when `last`
    /// does not follow `first`.
    fn siblings(&self, first: Node, last: Node) -> Option<Vec<Node>> {
        let mut nodes = vec![first];
        let mut node = first;
        while node != last {
            node = self.xot.next_sibling(node)?;
            nodes.push(node);
        }
        Some(nodes)
    }

    /// Removes the tracking author's insertions `own`, innermost first, that a
    /// replacement in place left empty, and any inline wrapper this leaves empty: an
    /// insertion that holds nothing records nothing.
    pub(super) fn remove_emptied(&mut self, own: &[Node]) {
        for &insertion in own {
            self.remove_if_empty(insertion);
        }
    }

    /// Replaces the bytes `range` of `text` (this paragraph's text) with `replacement` as
    /// a tracked change, once [`ParagraphTree::tracked_path`] chose the tracked path.
    ///
    /// The runs where the fragment starts and ends are split there, as a format splits
    /// them, and the runs from the first to the last, with what lies between them, move
    /// into one `w:del` in their place, their `w:t` turned into `w:delText`. A non-empty
    /// replacement follows in a `w:ins`, in a new run with a copy of the properties of the
    /// run where the fragment starts and none of its attributes, such as its revision
    /// ids: docxee writes the run, and stamps it with no editing session of Word.
    pub(super) fn replace_tracked(
        &mut self,
        text: &ParagraphText,
        range: Range<usize>,
        replacement: &str,
        marks: &Marks<'_>,
    ) {
        let touched = text.touched(&range);
        let runs = self.runs_of(&touched);
        self.split_at_fragment(text, range, &touched, &runs)
            .expect("the tracked path holds only text in the items it touches");
        let (Some(&first), Some(&last)) = (runs.first(), runs.last()) else {
            unreachable!("every item sits in a run");
        };
        let wrapped = self
            .siblings(first, last)
            .expect("the tracked path holds the runs of a fragment under one parent");
        let deletion = self.xot.new_element(self.names.del);
        self.xot
            .insert_before(first, deletion)
            .expect("a run accepts a sibling");
        for node in wrapped {
            self.xot
                .append(deletion, node)
                .expect("a new deletion accepts the runs of the paragraph");
            if self.name(node) == Some(self.names.r) {
                let texts: Vec<Node> = self
                    .xot
                    .children(node)
                    .filter(|&child| self.name(child) == Some(self.names.t))
                    .collect();
                for item in texts {
                    self.xot
                        .element_mut(item)
                        .expect("a text item is an element")
                        .set_name(self.names.del_text);
                }
            }
        }
        self.mark(deletion, marks.deletion, marks.tracking);
        let Some(id) = marks.insertion else {
            return;
        };
        let insertion = self.xot.new_element(self.names.ins);
        self.xot
            .insert_after(deletion, insertion)
            .expect("a deletion accepts a sibling");
        self.mark(insertion, id, marks.tracking);
        let properties = self.run_properties(first);
        let run = self.empty_copy(first, properties, false);
        self.xot
            .append(insertion, run)
            .expect("a new insertion accepts a run");
        for piece in joined("", replacement, "") {
            let node = self.new_piece(&piece);
            self.xot.append(run, node).expect("a new run accepts text");
        }
    }

    /// Gives the change `element`, already in the tree, its id, author and date.
    fn mark(&mut self, element: Node, id: u64, tracking: &Tracking) {
        let names = &self.names;
        let (id_name, author, date) = (names.id, names.author, names.date);
        self.xot.set_attribute(element, id_name, id.to_string());
        self.xot.set_attribute(element, author, tracking.author());
        if let Some(when) = tracking.date() {
            self.xot.set_attribute(element, date, format!("{when}Z"));
        }
        self.declare_word_prefix(element);
    }
}
