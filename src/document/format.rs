//! Formatting a fragment of text inside a block: properties set on the runs it covers, and
//! runs split where it starts or ends inside them.

use std::ops::Range;

use xot::{NameId, Node};

use super::Document;
use super::address::Address;
use super::edit::Journal;
use super::paragraph::{Item, ParagraphText, ParagraphTree, Visibility};
use super::replace::check_characters;
use super::search;
use crate::{Boundary, EditError};

/// Character formatting that [`Document::format_text`] gives a fragment.
///
/// Each property is left as the text has it, turned on, or turned off. A format starts
/// with every property left as it is, and each method sets one:
///
/// ```
/// use docxee::Format;
/// let emphasis = Format::new().bold(true).italic(false);
/// ```
///
/// A property turned off is written off explicitly (`w:val="0"`, or `w:val="none"` for an
/// underline), so that it holds against a style that turns it on.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub struct Format {
    bold: Option<bool>,
    italic: Option<bool>,
    underline: Option<bool>,
    strike: Option<bool>,
}

impl Format {
    /// A format that leaves every property as it is.
    pub const fn new() -> Self {
        Self {
            bold: None,
            italic: None,
            underline: None,
            strike: None,
        }
    }

    /// Bold on or off, for text in every script: `w:b` and `w:bCs`, as Word's Bold
    /// command sets them.
    #[must_use]
    pub const fn bold(mut self, on: bool) -> Self {
        self.bold = Some(on);
        self
    }

    /// Italic on or off, for text in every script: `w:i` and `w:iCs`.
    #[must_use]
    pub const fn italic(mut self, on: bool) -> Self {
        self.italic = Some(on);
        self
    }

    /// A single underline, or none: `w:u` with `w:val="single"` or `w:val="none"`. Any
    /// other underline the text has, double or wavy, becomes the one asked for.
    #[must_use]
    pub const fn underline(mut self, on: bool) -> Self {
        self.underline = Some(on);
        self
    }

    /// A single strikethrough on or off: `w:strike`. A double strikethrough that the run's
    /// own properties turn on (`w:dstrike`) is turned off either way, as an underline
    /// becomes the one asked for: Word draws one kind of line through text at a time.
    #[must_use]
    pub const fn strike(mut self, on: bool) -> Self {
        self.strike = Some(on);
        self
    }

    /// Whether the format leaves every property as it is.
    fn is_empty(self) -> bool {
        self == Self::new()
    }

    /// The run properties the format sets, by local name, with what each must say.
    fn settings(self) -> Vec<(&'static str, Setting)> {
        let toggles: [(Option<bool>, &[&'static str]); 3] = [
            (self.bold, &["b", "bCs"]),
            (self.italic, &["i", "iCs"]),
            (self.strike, &["strike"]),
        ];
        let mut settings = Vec::new();
        for (on, locals) in toggles {
            if let Some(on) = on {
                settings.extend(locals.iter().map(|&local| (local, Setting::Toggle(on))));
            }
        }
        if let Some(on) = self.underline {
            settings.push(("u", Setting::Underline(on)));
        }
        if self.strike.is_some() {
            settings.push(("dstrike", Setting::Cleared));
        }
        settings
    }
}

/// What one run property must say after the edit.
#[derive(Clone, Copy)]
enum Setting {
    /// An on/off property (`CT_OnOff`).
    Toggle(bool),
    /// `w:u`: a single underline, or none.
    Underline(bool),
    /// An on/off property turned off where the run has it, and not added where it does
    /// not.
    Cleared,
}

impl Setting {
    /// Whether a property's `w:val` already says what the setting asks for. An on/off
    /// property without a value is on.
    fn holds(self, value: Option<&str>) -> bool {
        match self {
            Self::Toggle(true) => value.is_none_or(|value| matches!(value, "1" | "true" | "on")),
            Self::Toggle(false) | Self::Cleared => {
                value.is_some_and(|value| matches!(value, "0" | "false" | "off"))
            }
            Self::Underline(true) => value == Some("single"),
            Self::Underline(false) => value == Some("none"),
        }
    }

    /// The `w:val` that says it; `None` for no value at all.
    fn value(self) -> Option<&'static str> {
        match self {
            Self::Toggle(true) => None,
            Self::Toggle(false) | Self::Cleared => Some("0"),
            Self::Underline(true) => Some("single"),
            Self::Underline(false) => Some("none"),
        }
    }
}

/// Run properties in the order the schema gives them in `w:rPr` (`CT_RPr`), which is the
/// order Word writes them in. `w:rPrChange` comes last.
const RUN_PROPERTIES: [&str; 40] = [
    "rStyle",
    "rFonts",
    "b",
    "bCs",
    "i",
    "iCs",
    "caps",
    "smallCaps",
    "strike",
    "dstrike",
    "outline",
    "shadow",
    "emboss",
    "imprint",
    "noProof",
    "snapToGrid",
    "vanish",
    "webHidden",
    "color",
    "spacing",
    "w",
    "kern",
    "position",
    "sz",
    "szCs",
    "highlight",
    "u",
    "effect",
    "bdr",
    "shd",
    "fitText",
    "vertAlign",
    "rtl",
    "cs",
    "em",
    "lang",
    "eastAsianLayout",
    "specVanish",
    "oMath",
    "rPrChange",
];

impl Document {
    /// Gives the only occurrence of `fragment` in the block at `address` the properties
    /// that `format` sets, and leaves the rest of each run as it was.
    ///
    /// The fragment is found as [`Document::replace_text`] finds it: in the text of one
    /// paragraph of the block, exactly once, overlapping occurrences counted, a carriage
    /// return as a line feed. Every run whose text the fragment covers gets the properties
    /// as direct formatting in its `w:rPr`, which is created as the run's first child when
    /// it has none: a property the run has is changed in place, a new one goes where the
    /// schema orders it, and every other property, known or not, stays where it is. A run
    /// in which the fragment starts or ends is split there first, and the new run, which
    /// holds the text outside the fragment, gets a copy of the run's properties, so that
    /// text keeps its formatting. The paragraph's text does not change, and only its
    /// paragraph is written anew.
    ///
    /// Formatting moves nothing, so between the fragment's ends it allows what a
    /// replacement refuses: bookmarks, comment ranges, permission ranges, page and column
    /// breaks, and the edges of hyperlinks, smart tags, custom XML and bidirectional
    /// embeddings. These only mark or annotate text: their runs are formatted in place, and
    /// each keeps its extent.
    ///
    /// A structure whose content Word regenerates or reverts apart from the text around
    /// it may hold the whole fragment, but the fragment may not cross its edge: a format
    /// spread across it would not hold. The edit is refused, and the document left
    /// unchanged, when the fragment
    ///
    /// - crosses a field, or a field lies between its ends ([`Boundary::Field`]): Word
    ///   writes a field's result anew when the field updates, and the field's code is
    ///   hidden text. Inside one result the edit is allowed;
    /// - crosses the edge of a content control ([`Boundary::ContentControl`]): forms and
    ///   data binding fill a control's content as a unit;
    /// - crosses the edge of a tracked insertion, deletion or move
    ///   ([`Boundary::TrackedChange`]): deleted text between the ends could not be
    ///   formatted with the rest and would come back as it was if the deletion is
    ///   rejected. A run whose formatting is itself a tracked change (`w:rPrChange`) is
    ///   refused the same way, since rejecting that change would undo this edit too and
    ///   accepting it would credit this edit to the reviewer;
    /// - crosses ruby ([`Boundary::Ruby`]), whose guide text is laid out apart from its
    ///   base;
    /// - lies in alternate content ([`Boundary::AlternateContent`]), even in one branch:
    ///   only the branch the text comes from could change.
    ///
    /// It is also refused when hidden text lies between the fragment's ends
    /// ([`Boundary::HiddenText`]): it would keep its formatting while the visible text
    /// around it changed, and the caller cannot see it. Content that is not text between
    /// the ends, such as a symbol, a note reference, a picture or a formula, refuses it as
    /// well ([`Boundary::InlineContent`]): it would take a format that the caller did not
    /// see in the text. Splitting the edit around such content formats the text on either
    /// side. Anything but text, such as an XML comment, inside a `w:t` that the fragment
    /// starts or ends in the middle of refuses it too, since splitting that element would
    /// drop it. Finally the edit is refused when the fragment is empty, absent or ambiguous,
    /// as for a replacement, when `format` sets nothing ([`EditError::EmptyFormat`]), and
    /// when the properties it writes would grow the document past its limits, as for a
    /// replacement ([`EditError::UnusablePart`]).
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::Format;
    /// document.format_text(&"p2".parse()?, "operations", Format::new().bold(true))?;
    /// # Ok(()) }
    /// ```
    pub fn format_text(
        &mut self,
        address: &Address,
        fragment: &str,
        format: Format,
    ) -> Result<(), EditError> {
        self.run_alone(|document, journal| {
            document.format_recorded(address, fragment, format, journal)
        })
    }

    /// Formats a fragment as [`Document::format_text`] does, recording in `journal` what
    /// the edit overwrote so that a batch can undo it.
    pub(super) fn format_recorded(
        &mut self,
        address: &Address,
        fragment: &str,
        format: Format,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        self.refuse_while_tracking()?;
        let fragment = search::line_feeds(fragment);
        if fragment.is_empty() {
            return Err(EditError::EmptyFragment);
        }
        check_characters(&fragment)?;
        if format.is_empty() {
            return Err(EditError::EmptyFormat);
        }
        let (id, range) = self.locate(address, &fragment)?;
        self.edit_paragraph(address, id, journal, |tree, text, visibility| {
            tree.format(text, range, format, visibility)
                .map_err(|boundary| EditError::CutsBoundary {
                    address: address.clone(),
                    boundary,
                })?;
            Ok(text.text.clone())
        })
    }
}

/// Which side of a node a split moves to a new node.
#[derive(Clone, Copy)]
enum Side {
    Before,
    After,
}

impl ParagraphTree {
    /// Gives the runs of the bytes `range` of `text` (this paragraph's text) the
    /// properties `format` sets, or returns the boundary that the range would cut and
    /// changes nothing.
    fn format(
        &mut self,
        text: &ParagraphText,
        range: Range<usize>,
        format: Format,
        visibility: Visibility<'_>,
    ) -> Result<(), Boundary> {
        let touched = text.touched(&range);
        let w = self.xot.namespace_for_name(self.names.r_pr);
        let order: Vec<NameId> = RUN_PROPERTIES
            .iter()
            .map(|local| self.xot.add_name_ns(local, w))
            .collect();
        let runs = self.runs_of(&touched);
        if let Some(boundary) = self.format_boundary(&touched, &runs, visibility) {
            return Err(boundary);
        }
        self.split_at_fragment(text, range, &touched, &runs)?;
        let settings: Vec<(NameId, Setting)> = format
            .settings()
            .into_iter()
            .map(|(local, setting)| (self.xot.add_name_ns(local, w), setting))
            .collect();
        for run in runs {
            self.set_properties(run, &settings, &order);
        }
        Ok(())
    }

    /// The first boundary that formatting the `touched` items, in `runs`, would cut:
    /// alternate content or a wrapper edge at the ends, then what lies between them, then
    /// a tracked formatting change on a run.
    ///
    /// See [`Document::format_text`] for what is refused and why. Between the ends this
    /// allows runs and their text, proofing and layout marks, bookmarks, comment ranges and
    /// references, permission ranges, and hyperlinks, smart tags, custom XML and
    /// bidirectional embeddings with their properties.
    fn format_boundary(
        &self,
        touched: &[Item],
        runs: &[Node],
        visibility: Visibility<'_>,
    ) -> Option<Boundary> {
        let (Some(first), Some(last)) = (touched.first(), touched.last()) else {
            return None;
        };
        let (first, last) = (first.node, last.node);
        let paragraph = self.paragraph;
        let names = &self.names;
        let alternate = [names.alternate_content];
        if [first, last]
            .iter()
            .any(|&node| self.nearest(node, paragraph, &alternate).is_some())
        {
            return Some(Boundary::AlternateContent);
        }
        let wrappers: [(Boundary, &[NameId]); 4] = [
            (Boundary::Field, &[names.fld_simple]),
            (Boundary::ContentControl, &[names.sdt]),
            (
                Boundary::TrackedChange,
                &[names.ins, names.del, names.move_from, names.move_to],
            ),
            (Boundary::Ruby, &[names.rt, names.ruby_base]),
        ];
        for (boundary, kinds) in wrappers {
            if self.nearest(first, paragraph, kinds) != self.nearest(last, paragraph, kinds) {
                return Some(boundary);
            }
        }
        // A wrapper that holds the first item but not the last starts before the first
        // item, where the walk between the ends below does not look.
        let left = self
            .xot
            .ancestors(first)
            .skip(1)
            .take_while(|&node| node != paragraph)
            .filter(|&wrapper| !self.xot.ancestors(last).any(|node| node == wrapper))
            .find_map(|wrapper| self.format_across(wrapper));
        if left.is_some() {
            return left;
        }
        let annotation_properties = [names.smart_tag_pr, names.custom_xml_pr];
        let paragraph_style = self.paragraph_style(visibility.hiding);
        let walked = if first == last {
            Vec::new()
        } else {
            self.walk(|name| names.hides_structure(name) || annotation_properties.contains(&name))
        };
        let between = walked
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
                self.format_across(node)
            });
        if between.is_some() {
            return between;
        }
        runs.iter()
            .any(|&run| self.has_formatting_change(run))
            .then_some(Boundary::TrackedChange)
    }

    /// The runs that hold the `touched` items, in document order, each once.
    pub(super) fn runs_of(&self, touched: &[Item]) -> Vec<Node> {
        // A run's items are its children, so they follow one another.
        let mut runs: Vec<Node> = touched
            .iter()
            .filter_map(|item| self.xot.parent(item.node))
            .collect();
        runs.dedup();
        runs
    }

    /// Whether the formatting of `run` is a tracked change: its properties hold a
    /// `w:rPrChange`.
    pub(super) fn has_formatting_change(&self, run: Node) -> bool {
        self.run_properties(run).is_some_and(|properties| {
            self.xot
                .children(properties)
                .any(|child| self.name(child) == Some(self.names.r_pr_change))
        })
    }

    /// Splits the `runs` that hold the `touched` items of a fragment over the bytes
    /// `range` of `text` where the fragment starts or ends inside them, so that they hold
    /// the fragment and nothing before or after it: what lies outside goes into new runs
    /// on either side, with the run's attributes and a copy of its properties. Refused,
    /// changing nothing, when the fragment starts or ends inside a `w:t` that holds
    /// anything but text, which splitting it would drop.
    pub(super) fn split_at_fragment(
        &mut self,
        text: &ParagraphText,
        range: Range<usize>,
        touched: &[Item],
        runs: &[Node],
    ) -> Result<(), Boundary> {
        let (start, end) = (range.start, range.end);
        let (Some(first), Some(last)) = (touched.first(), touched.last()) else {
            unreachable!("a non-empty match covers at least one item");
        };
        // Items are whole characters, so a fragment starts or ends inside `w:t` items only.
        // Splitting one writes its text anew, which would drop anything else it holds.
        let split = [
            (start > first.range.start, first),
            (end < last.range.end, last),
        ];
        if split
            .iter()
            .any(|&(splits, item)| splits && !self.holds_only_text(item.node))
        {
            return Err(Boundary::InlineContent);
        }
        if end < last.range.end {
            let kept = &text.text[last.range.start..end];
            self.split_text(
                last.node,
                kept,
                &text.text[end..last.range.end],
                Side::After,
            );
        }
        if start > first.range.start {
            let kept = &text.text[start..first.range.end.min(end)];
            self.split_text(
                first.node,
                kept,
                &text.text[first.range.start..start],
                Side::Before,
            );
        }
        let (Some(&first_run), Some(&last_run)) = (runs.first(), runs.last()) else {
            unreachable!("every item sits in a run");
        };
        self.split_run(last_run, last.node, Side::After);
        self.split_run(first_run, first.node, Side::Before);
        Ok(())
    }

    /// The boundary that formatting across the element `node`, or the edge of one, would
    /// cut; `None` when it may.
    fn format_across(&self, node: Node) -> Option<Boundary> {
        let name = self.name(node)?;
        if self.formats_across(name) {
            return None;
        }
        Some(self.format_marker(name).unwrap_or(Boundary::InlineContent))
    }

    /// Whether formatting may run across an element between a fragment's ends: a run, its
    /// properties or text, a mark that only marks a place or annotates text, or a wrapper
    /// that only annotates it.
    fn formats_across(&self, name: NameId) -> bool {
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
            names.bookmark_start,
            names.bookmark_end,
            names.comment_range_start,
            names.comment_range_end,
            names.comment_reference,
            names.perm_start,
            names.perm_end,
            names.hyperlink,
            names.smart_tag,
            names.smart_tag_pr,
            names.custom_xml,
            names.custom_xml_pr,
            names.dir,
            names.bdo,
        ]
        .contains(&name)
    }

    /// The boundary that an element between a fragment's ends makes for formatting, when
    /// it is one of the structures [`Document::format_text`] refuses.
    fn format_marker(&self, name: NameId) -> Option<Boundary> {
        let names = &self.names;
        let markers: [(Boundary, &[NameId]); 5] = [
            (
                Boundary::Field,
                &[
                    names.fld_char,
                    names.fld_simple,
                    names.instr_text,
                    names.del_instr_text,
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
            (Boundary::Ruby, &[names.ruby, names.rt, names.ruby_base]),
            (Boundary::AlternateContent, &[names.alternate_content]),
        ];
        markers
            .into_iter()
            .find(|(_, kinds)| kinds.contains(&name))
            .map(|(boundary, _)| boundary)
    }

    /// The properties of a run: a `w:rPr` that is its first child element.
    pub(super) fn run_properties(&self, run: Node) -> Option<Node> {
        self.xot
            .children(run)
            .find(|&child| self.xot.is_element(child))
            .filter(|&first| self.name(first) == Some(self.names.r_pr))
    }

    /// Splits the `w:t` `element` in two: `kept` stays in it, and `split` goes into a copy
    /// of it on `side`.
    fn split_text(&mut self, element: Node, kept: &str, split: &str, side: Side) {
        let copy = self.xot.clone_node(element);
        self.set_element_text(copy, split);
        self.set_element_text(element, kept);
        match side {
            Side::Before => self.xot.insert_before(element, copy),
            Side::After => self.xot.insert_after(element, copy),
        }
        .expect("a run child accepts a sibling");
    }

    /// Moves what lies on `side` of `at` in `run` into a new run on that side, with the
    /// run's attributes and a copy of its properties. The properties themselves stay, and
    /// nothing happens when no element would move.
    fn split_run(&mut self, run: Node, at: Node, side: Side) {
        let properties = self.run_properties(run);
        let children: Vec<Node> = self.xot.children(run).collect();
        let position = |node| children.iter().position(|&child| child == node);
        let at = position(at).expect("an item is a child of its run");
        let moved = match side {
            Side::Before => {
                let from = properties.and_then(position).map_or(0, |index| index + 1);
                &children[from..at]
            }
            Side::After => &children[at + 1..],
        };
        if !moved.iter().any(|&child| self.xot.is_element(child)) {
            return;
        }
        let copy = self.empty_copy(run, properties, true);
        match side {
            Side::Before => self.xot.insert_before(run, copy),
            Side::After => self.xot.insert_after(run, copy),
        }
        .expect("a run accepts a sibling");
        // In order, so that no two text nodes meet and merge.
        for &child in moved {
            self.xot
                .append(copy, child)
                .expect("a new run accepts the children of a run");
        }
    }

    /// A new run with the namespace declarations of `run`, its attributes when
    /// `attributes` holds, and a copy of its `properties`.
    pub(super) fn empty_copy(
        &mut self,
        run: Node,
        properties: Option<Node>,
        attributes: bool,
    ) -> Node {
        let xot = &mut self.xot;
        let copy = xot.new_element(self.names.r);
        for (prefix, namespace) in xot.namespace_declarations(run) {
            xot.namespaces_mut(copy).insert(prefix, namespace);
        }
        let attributes: Vec<(NameId, String)> = if attributes {
            xot.attributes(run)
                .iter()
                .map(|(name, value)| (name, value.clone()))
                .collect()
        } else {
            Vec::new()
        };
        for (name, value) in attributes {
            xot.set_attribute(copy, name, value);
        }
        if let Some(properties) = properties {
            let properties = xot.clone_node(properties);
            xot.append(copy, properties)
                .expect("a new run accepts properties");
        }
        copy
    }

    /// Makes each property of `settings` say what it asks for in the properties of `run`,
    /// creating them as the run's first child when it has none. A property the run has is
    /// changed in place; a missing one goes after the last property that `order` puts
    /// before it, or else before the first one it knows.
    fn set_properties(&mut self, run: Node, settings: &[(NameId, Setting)], order: &[NameId]) {
        let properties = match self.run_properties(run) {
            Some(properties) => properties,
            None => {
                let properties = self.xot.new_element(self.names.r_pr);
                self.xot
                    .prepend(run, properties)
                    .expect("a run accepts properties");
                properties
            }
        };
        let val = self.names.val;
        for &(name, setting) in settings {
            let present: Vec<Node> = self
                .xot
                .children(properties)
                .filter(|&child| self.name(child) == Some(name))
                .collect();
            if present.is_empty() {
                if matches!(setting, Setting::Cleared) {
                    continue;
                }
                let element = self.xot.new_element(name);
                self.insert_property(properties, element, order);
                if let Some(value) = setting.value() {
                    self.xot.set_attribute(element, val, value);
                    self.declare_word_prefix(element);
                }
                continue;
            }
            for element in present {
                if setting.holds(self.xot.get_attribute(element, val)) {
                    continue;
                }
                match setting.value() {
                    Some(value) => {
                        self.xot.set_attribute(element, val, value);
                        self.declare_word_prefix(element);
                    }
                    None => self.xot.remove_attribute(element, val),
                }
            }
        }
    }

    /// Puts a new property `element` into `properties` where `order` places it among the
    /// properties it knows; elements it does not know stay where they are.
    fn insert_property(&mut self, properties: Node, element: Node, order: &[NameId]) {
        let rank = |node: Node| {
            self.name(node)
                .and_then(|name| order.iter().position(|&known| known == name))
        };
        let own = rank(element).expect("a property the crate sets is in the schema order");
        let known: Vec<(Node, usize)> = self
            .xot
            .children(properties)
            .filter_map(|child| rank(child).map(|rank| (child, rank)))
            .collect();
        let placed = if let Some(&(before, _)) = known.iter().rev().find(|&&(_, rank)| rank < own) {
            self.xot.insert_after(before, element)
        } else if let Some(&(after, _)) = known.first() {
            self.xot.insert_before(after, element)
        } else {
            self.xot.prepend(properties, element)
        };
        placed.expect("run properties accept a property");
    }
}
