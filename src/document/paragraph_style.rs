//! Giving a block a built-in paragraph style: the style found in the styles part by its
//! name, or a definition of it added there, and `w:pStyle` set on each paragraph.

use std::collections::HashSet;
use std::io::{BufRead, BufReader};

use quick_xml::events::Event;
use xot::Node;

use super::Document;
use super::address::Address;
use super::builtin_styles::ParagraphStyle;
use super::edit::Journal;
use super::paragraph::ParagraphTree;
use crate::xml::{ScanError, Scanned, Scanner, Space, skip_byte_order_mark};
use crate::{Boundary, EditError, Limits};

impl Document {
    /// Gives every paragraph of the block at `address` the built-in paragraph `style`.
    ///
    /// The style is the paragraph style of the styles part whose name (`w:name`) is the
    /// style's [built-in name](ParagraphStyle::name), ignoring ASCII case; ids are never
    /// compared, since a document made in another language translates them. A document
    /// that lacks the style gets a plain definition of it, written into the styles part
    /// before the end of its root element, with an id no style has or refers to; it is
    /// based on the document's `Normal` style when there is one. Every other byte of the
    /// styles part stays as it was.
    ///
    /// The new definition's id is also one that no part of the package names in a
    /// `w:pStyle`, `w:rStyle` or `w:tblStyle`: a paragraph that names a style the document
    /// lacks has the default style, and would otherwise take the new one. Finding such
    /// names reads every XML part, the main part included, once: the first style added to
    /// a document costs about as much as opening it did, and every later edit reads only
    /// the styles part.
    ///
    /// Each paragraph's `w:pStyle` names the style: an existing one changes in place, and
    /// otherwise one is written as the first of the paragraph's properties. The text stays
    /// as it is. A content control, a row or a cell sets every paragraph it holds, and one
    /// that holds none changes nothing, though it is refused as one that holds some would
    /// be. Setting the style a paragraph has is an edit like any other.
    ///
    /// The edit is refused, and the document left unchanged, when there is no block at
    /// `address`, when the block is or holds a table ([`EditError::TableBlock`]: a table's
    /// paragraphs are styled through its rows or cells), when the document has no styles part
    /// ([`EditError::NoStylesPart`]), when the styles part names no single paragraph style
    /// of that name ([`EditError::StyleConflict`]), and when the style would hide text or
    /// show text the paragraph's present style hides ([`EditError::ChangesHiddenText`]).
    /// A style whose id no paragraph names is refused once the paragraphs name as many
    /// distinct ids as fit in 32 bits ([`EditError::UnusablePart`], of the main part), which
    /// takes a main part of tens of gigabytes.
    ///
    /// It is also refused when a paragraph's properties are a tracked change of formatting
    /// (`w:pPrChange` in its `w:pPr`), as [`Boundary::TrackedChange`] with the code
    /// `cuts_tracked_change`. That change keeps the paragraph's properties as they were
    /// before it, the style among them: rejecting it would undo this edit too, and
    /// accepting it would credit this edit to the reviewer. docxee does not track its own
    /// edits, and changing or dropping the recorded properties would alter a review it took
    /// no part in, so it refuses instead, as [`Document::format_text`] refuses a run whose
    /// formatting is a tracked change.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::ParagraphStyle;
    /// document.set_paragraph_style(&"p1".parse()?, ParagraphStyle::Title)?;
    /// let heading = ParagraphStyle::heading(1).ok_or("levels run from 1 to 9")?;
    /// document.set_paragraph_style(&"p2".parse()?, heading)?;
    /// # Ok(()) }
    /// ```
    pub fn set_paragraph_style(
        &mut self,
        address: &Address,
        style: ParagraphStyle,
    ) -> Result<(), EditError> {
        self.run_alone(|document, journal| {
            document.set_paragraph_style_recorded(address, style, journal)
        })
    }

    /// Sets a paragraph style as [`Document::set_paragraph_style`] does, recording in
    /// `journal` what the edit overwrote so that a batch can undo it.
    pub(super) fn set_paragraph_style_recorded(
        &mut self,
        address: &Address,
        style: ParagraphStyle,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        self.refuse_while_tracking()?;
        let paragraphs = self
            .block_paragraphs(address)
            .ok_or_else(|| EditError::NoSuchBlock {
                address: address.clone(),
            })?;
        if self.holds_table(address) {
            return Err(EditError::TableBlock {
                address: address.clone(),
            });
        }
        // A content control can be empty: it is refused as any other block would be, but a
        // style it would not use is not added.
        let add = (!paragraphs.is_empty()).then_some(&mut *journal);
        let Some(id) = self.style_id(address, style, add)? else {
            return Ok(());
        };
        for paragraph in paragraphs {
            self.edit_paragraph(address, paragraph, journal, |tree, before, visibility| {
                if tree.has_tracked_properties() {
                    return Err(EditError::CutsBoundary {
                        address: address.clone(),
                        boundary: Boundary::TrackedChange,
                    });
                }
                tree.set_style(&id)
                    .map_err(|message| EditError::MalformedBlock {
                        address: address.clone(),
                        message,
                    })?;
                let after = tree.text(visibility);
                if after.text != before.text || after.hidden != before.hidden {
                    return Err(EditError::ChangesHiddenText {
                        address: address.clone(),
                    });
                }
                Ok(before.text.clone())
            })?;
        }
        Ok(())
    }

    /// The id of the style to set: that of the document's paragraph style of the built-in
    /// name, or of a definition added to the styles part and recorded in `journal`. Without
    /// a journal a missing style is not added and the id is `None`, once every check an
    /// addition makes has passed.
    ///
    /// The index read every paragraph through the styles as they were on open, so the
    /// styles part may change only in ways that hide nothing differently (ADR 0004). A
    /// style that hides text is refused. A new definition takes an id that no style has
    /// or names, and that no part refers to, so no existing style or reference resolves
    /// differently, and it must hide what an unknown id hid while indexing: what the
    /// default paragraph style hides. The outline learns the name of the style found or
    /// added, which it may not have read on open (ADR 0014).
    pub(super) fn style_id(
        &mut self,
        address: &Address,
        style: ParagraphStyle,
        journal: Option<&mut Journal>,
    ) -> Result<Option<String>, EditError> {
        let part = self.styles.clone().ok_or(EditError::NoStylesPart)?;
        let bytes = self.part(&part)?.into_owned();
        let styles =
            StylesPart::read(&bytes, &self.limits).map_err(|message| EditError::UnusablePart {
                name: part.clone(),
                message,
            })?;
        let find = |name: &'static str| {
            styles
                .find(name)
                .map_err(|message| EditError::StyleConflict {
                    part: part.clone(),
                    name: name.to_owned(),
                    message,
                })
        };
        let changes_hidden_text = || EditError::ChangesHiddenText {
            address: address.clone(),
        };
        if let Some((id, name)) = find(style.name())? {
            if self.hiding.paragraph_style(Some(id)) == Some(true) {
                return Err(changes_hidden_text());
            }
            self.style_names.learn(id, name);
            return Ok(Some(id.to_owned()));
        }
        let normal = match style {
            ParagraphStyle::Normal => None,
            _ => find(ParagraphStyle::Normal.name())?.map(|(id, _)| id),
        };
        let hides = normal.and_then(|normal| self.hiding.paragraph_style(Some(normal)));
        if hides == Some(true) || hides != self.hiding.paragraph_style(None) {
            return Err(changes_hidden_text());
        }
        let Some(journal) = journal else {
            return Ok(None);
        };
        let normal = normal.map(str::to_owned);
        let mut taken = styles.taken.clone();
        taken.extend(self.referenced_styles(&part).iter().cloned());
        let id = free_id(&taken, style.usual_id());
        let definition = style.definition(&id, normal.as_deref(), styles.space, !styles.binds_w);
        let bytes = styles.insert(bytes, &definition);
        self.set_part(&part, bytes, journal)?;
        self.style_names.learn(&id, style.name());
        Ok(Some(id))
    }

    /// Style ids, in lower case, that any XML part of the package but the styles part
    /// `styles` names in a `w:pStyle`, `w:rStyle`, `w:tblStyle`, `w:styleLink` or
    /// `w:numStyleLink`, read on the first call. The parts are read as they were opened:
    /// edits write only ids that the styles part defines, so the answer holds for the
    /// document's life. A part that does not scan is passed over: no reader takes styles
    /// from it.
    fn referenced_styles(&self, styles: &str) -> &HashSet<String> {
        self.referenced_styles
            .get_or_init(|| self.read_referenced_styles(styles))
    }

    /// Reads what [`Document::referenced_styles`] keeps.
    fn read_referenced_styles(&self, styles: &str) -> HashSet<String> {
        let mut found = HashSet::new();
        let xml = |name: &str| {
            name.len() >= 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(b".xml")
        };
        let names: Vec<String> = self
            .package
            .part_names()
            .filter(|&name| xml(name) && !name.eq_ignore_ascii_case(styles))
            .map(str::to_owned)
            .collect();
        for name in names {
            if name == self.main {
                let _ = self.package.stream_part(&name, |input| {
                    let input = BufReader::with_capacity(64 * 1024, input);
                    scan_references(input, &self.limits, &mut found);
                    Ok(())
                });
            } else if let Ok(bytes) = self.package.read_part(&name)
                && bytes
                    .windows(5)
                    .any(|window| window == b"Style" || window == b"yleLi")
            {
                scan_references(bytes.as_slice(), &self.limits, &mut found);
            }
        }
        found
    }
}

/// Adds to `found` the ids, in lower case, that the style references of a part name; see
/// [`Document::referenced_styles`]. Stops at the first error.
fn scan_references(mut input: impl BufRead, limits: &Limits, found: &mut HashSet<String>) {
    if skip_byte_order_mark(&mut input).is_err() {
        return;
    }
    let mut scanner = Scanner::new(input, limits);
    while let Ok(Scanned {
        space,
        event,
        namespaces,
        ..
    }) = scanner.next()
    {
        let element = match &event {
            Event::Start(element) | Event::Empty(element) => element,
            Event::Eof => break,
            _ => continue,
        };
        if space.word_uri().is_none() {
            continue;
        }
        let local = element.local_name();
        if matches!(
            local.as_ref(),
            "pStyle" | "rStyle" | "tblStyle" | "styleLink" | "numStyleLink"
        ) && let Some(id) = namespaces.attribute(element, space, "val")
        {
            found.insert(id.to_ascii_lowercase());
        }
    }
}

/// `usual` if `taken`, which holds ids in lower case, lacks it ignoring ASCII case, or else
/// the first of `usual_1`, `usual_2`, ... that it lacks.
fn free_id(taken: &HashSet<String>, usual: &str) -> String {
    let free = |id: &str| !taken.contains(&id.to_ascii_lowercase());
    if free(usual) {
        return usual.to_owned();
    }
    (1..)
        .map(|number| format!("{usual}_{number}"))
        .find(|id| free(id))
        .expect("only finitely many ids are taken")
}

impl ParagraphTree {
    /// Whether the paragraph's properties, a `w:pPr` that is its first child, hold a
    /// tracked change of their own (`w:pPrChange`). Such a change keeps the properties as
    /// they were before it, the style among them, and rejecting it puts them back.
    fn has_tracked_properties(&self) -> bool {
        let (p_pr, change) = (self.names.p_pr, self.names.p_pr_change);
        self.xot
            .children(self.paragraph)
            .find(|&child| self.xot.is_element(child))
            .filter(|&first| self.name(first) == Some(p_pr))
            .is_some_and(|properties| {
                self.xot
                    .children(properties)
                    .any(|child| self.name(child) == Some(change))
            })
    }

    /// Gives the paragraph the style `id`. Every `w:pStyle` of the paragraph's properties
    /// takes it in place; without one, a `w:pStyle` becomes the first child of the
    /// properties, which become the paragraph's first child if it has none. Properties
    /// that are not the first child are refused: readers ignore them, and a second set
    /// would leave them disagreeing.
    fn set_style(&mut self, id: &str) -> Result<(), String> {
        let (p_pr, p_style, val) = (self.names.p_pr, self.names.p_style, self.names.val);
        let first = self
            .xot
            .children(self.paragraph)
            .find(|&child| self.xot.is_element(child));
        let properties = match first {
            Some(first) if self.name(first) == Some(p_pr) => first,
            _ if self
                .xot
                .children(self.paragraph)
                .any(|child| self.name(child) == Some(p_pr)) =>
            {
                return Err("its properties (w:pPr) are not its first child".to_owned());
            }
            _ => {
                let properties = self.xot.new_element(p_pr);
                self.xot
                    .prepend(self.paragraph, properties)
                    .expect("a paragraph accepts a child");
                properties
            }
        };
        let mut styles: Vec<Node> = self
            .xot
            .children(properties)
            .filter(|&child| self.name(child) == Some(p_style))
            .collect();
        if styles.is_empty() {
            let style = self.xot.new_element(p_style);
            self.xot
                .prepend(properties, style)
                .expect("paragraph properties accept a child");
            styles.push(style);
        }
        for style in styles {
            self.xot.set_attribute(style, val, id);
            self.declare_word_prefix(style);
        }
        Ok(())
    }
}

/// What an edit needs of a styles part: its styles by name and id, and where a new
/// definition goes.
struct StylesPart {
    /// The WordprocessingML namespace of the root, which a new definition is written in.
    space: Space,
    /// Whether the root binds the prefix `w` to that namespace.
    binds_w: bool,
    /// The styles, the root's `w:style` children, in document order.
    styles: Vec<Style>,
    /// Ids that styles have or name in `w:basedOn`, `w:next` or `w:link`, in lower case.
    taken: HashSet<String>,
    end: RootEnd,
}

/// One `w:style` of a styles part.
struct Style {
    /// `w:type`; a style without one is a paragraph style.
    kind: Option<String>,
    id: Option<String>,
    /// Every `w:name`; there should be one.
    names: Vec<String>,
}

/// Where the root of a styles part ends.
enum RootEnd {
    /// Offset of the root's end tag.
    Tag(usize),
    /// The root is an empty tag: offset of its closing `/>`, and its qualified name.
    Empty { at: usize, name: String },
}

/// What an element of a styles part is to [`StylesPart::read`].
#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    Root,
    Style,
    Other,
}

impl StylesPart {
    /// Reads a styles part, refusing one that does not scan within `limits`, or whose root
    /// is not one `w:styles` element.
    fn read(bytes: &[u8], limits: &Limits) -> Result<Self, String> {
        let unreadable = |error: ScanError| match error {
            ScanError::Xml(error) => format!("it does not parse: {error}"),
            ScanError::Io(error) => format!("it does not parse: {error}"),
        };
        let mut input = bytes;
        let offset = skip_byte_order_mark(&mut input).map_err(unreadable)? as usize;
        let mut scanner = Scanner::new(input, limits);
        let mut root: Option<(Space, bool)> = None;
        let mut styles: Vec<Style> = Vec::new();
        let mut taken = HashSet::new();
        let mut end = None;
        let mut path: Vec<Role> = Vec::new();
        loop {
            let before = offset + scanner.position() as usize;
            let mut empty_root = None;
            {
                let Scanned {
                    space,
                    event,
                    declared,
                    namespaces,
                } = scanner.next().map_err(unreadable)?;
                let (element, empty) = match &event {
                    Event::Start(element) => (element, false),
                    Event::Empty(element) => (element, true),
                    Event::End(_) => {
                        path.pop();
                        if path.is_empty() {
                            end = Some(RootEnd::Tag(before));
                        }
                        continue;
                    }
                    Event::Eof => break,
                    _ => continue,
                };
                let word = space.word_uri().is_some();
                let local = element.local_name();
                let value = |name: &str| {
                    namespaces
                        .attribute(element, space, name)
                        .map(|value| value.into_owned())
                };
                let role = match (path.last(), local.as_ref()) {
                    (None, _) if root.is_some() => {
                        return Err("it has more than one root element".to_owned());
                    }
                    (None, "styles") if word => {
                        let binds_w = declared.iter().any(|binding| {
                            &*binding.prefix == "w" && Some(&*binding.uri) == space.word_uri()
                        });
                        root = Some((space, binds_w));
                        if empty {
                            empty_root = Some(element.name().into_inner().to_owned());
                        }
                        Role::Root
                    }
                    (None, _) => {
                        return Err(
                            "its root is not a WordprocessingML w:styles element".to_owned()
                        );
                    }
                    (Some(Role::Root), "style") if word => {
                        let id = value("styleId");
                        if let Some(id) = &id {
                            taken.insert(id.to_ascii_lowercase());
                        }
                        styles.push(Style {
                            kind: value("type"),
                            id,
                            names: Vec::new(),
                        });
                        Role::Style
                    }
                    (Some(Role::Style), local) if word => {
                        match local {
                            "name" => {
                                if let Some(style) = styles.last_mut() {
                                    style.names.push(value("val").unwrap_or_default());
                                }
                            }
                            "basedOn" | "next" | "link" => {
                                if let Some(id) = value("val") {
                                    taken.insert(id.to_ascii_lowercase());
                                }
                            }
                            _ => {}
                        }
                        Role::Other
                    }
                    _ => Role::Other,
                };
                if !empty {
                    path.push(role);
                }
            }
            if let Some(name) = empty_root {
                let at = offset + scanner.position() as usize - "/>".len();
                end = Some(RootEnd::Empty { at, name });
            }
        }
        let (Some((space, binds_w)), Some(end)) = (root, end) else {
            return Err("it has no root element".to_owned());
        };
        let (at, tag): (usize, &[u8]) = match &end {
            RootEnd::Tag(at) => (*at, b"</"),
            RootEnd::Empty { at, .. } => (*at, b"/>"),
        };
        if bytes.get(at..at + tag.len()) != Some(tag) {
            return Err("the end of its root element could not be located".to_owned());
        }
        Ok(Self {
            space,
            binds_w,
            styles,
            taken,
            end,
        })
    }

    /// The id of the paragraph style named `name`, ignoring ASCII case, with its name as
    /// the part writes it; `None` when no style carries the name.
    ///
    /// The name must identify one style for every reader, or the reason it does not is
    /// returned: several styles carry it, ignoring spaces around it and aliases after a
    /// comma; the one that does is not a paragraph style, carries it only with spaces or
    /// aliases around it or beside a second name, or has no id or one another style
    /// shares.
    fn find(&self, name: &str) -> Result<Option<(&str, &str)>, String> {
        let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        // Word 2003 wrote aliases into the name after a comma (`heading 1,H1`).
        let matches = |candidate: &str| {
            candidate
                .split(',')
                .next()
                .is_some_and(|first| first.trim_matches(space).eq_ignore_ascii_case(name))
        };
        let mut carriers = self
            .styles
            .iter()
            .filter(|style| style.names.iter().any(|candidate| matches(candidate)));
        let Some(style) = carriers.next() else {
            return Ok(None);
        };
        let others = carriers.count();
        if others > 0 {
            return Err(format!("{} styles carry that name", others + 1));
        }
        if let Some(kind) = style.kind.as_deref().filter(|&kind| kind != "paragraph") {
            return Err(format!("the style that carries it is of type {kind:?}"));
        }
        if style.names.len() > 1 {
            return Err("the style that carries it has more than one name".to_owned());
        }
        if !style.names.iter().any(|own| own.eq_ignore_ascii_case(name)) {
            return Err("the style carries it only with spaces or aliases around it".to_owned());
        }
        let Some(id) = style.id.as_deref().filter(|id| !id.is_empty()) else {
            return Err("the style that carries it has no id".to_owned());
        };
        let sharing = self
            .styles
            .iter()
            .filter(|other| {
                other
                    .id
                    .as_deref()
                    .is_some_and(|other| other.eq_ignore_ascii_case(id))
            })
            .count();
        if sharing > 1 {
            return Err(format!("{sharing} styles share its id {id:?}"));
        }
        Ok(Some((id, &style.names[0])))
    }

    /// `bytes`, the part this was read from, with `definition` as the root's last child.
    fn insert(&self, mut bytes: Vec<u8>, definition: &str) -> Vec<u8> {
        match &self.end {
            RootEnd::Tag(at) => {
                bytes.splice(*at..*at, definition.bytes());
            }
            RootEnd::Empty { at, name } => {
                let content = format!(">{definition}</{name}>");
                bytes.splice(*at..*at + "/>".len(), content.bytes());
            }
        }
        bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::document::builtin_styles;
    use crate::document::styles::{self, Hiding};

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    /// A definition the catalogue writes is found again by its built-in name, under the
    /// id it was given and with that name as written, hides nothing, and is read back with
    /// the name the outline learned when it was added: a misspelt name would make every
    /// later edit add another copy, a hiding definition would hide text the index shows,
    /// and another name would change what the outline reports once the document is saved
    /// and opened again.
    #[test]
    fn every_definition_is_found_by_its_name_and_hides_nothing() {
        let all = builtin_styles::tests::all();
        let mut xml = format!(r#"<w:styles xmlns:w="{W}">"#);
        for (index, style) in all.iter().enumerate() {
            let normal = (*style != ParagraphStyle::Normal).then_some("Normal");
            xml.push_str(&style.definition(
                &format!("S{index}"),
                normal,
                Space::WordTransitional,
                index % 2 == 0,
            ));
        }
        xml.push_str("</w:styles>");
        let styles = StylesPart::read(xml.as_bytes(), &Limits::default()).expect("reads");
        let hiding = Hiding::read_bytes(xml.as_bytes(), &Limits::default()).expect("reads");
        let names =
            styles::read_names(xml.as_bytes(), &Limits::default(), |_| true).expect("reads");
        for (index, style) in all.iter().enumerate() {
            let id = format!("S{index}");
            assert_eq!(
                styles.find(style.name()),
                Ok(Some((id.as_str(), style.name()))),
                "{style:?}"
            );
            assert_eq!(hiding.paragraph_style(Some(&id)), None, "{style:?}");
            let read = names.applied(Some(&id)).expect("a paragraph style");
            assert_eq!(
                (read.id(), read.name(), read.builtin()),
                (id.as_str(), Some(style.name()), Some(*style)),
            );
        }
    }

    #[test]
    fn a_definition_goes_before_the_end_of_the_root_or_opens_an_empty_one() {
        let limits = Limits::default();
        let cases = [
            (
                "\u{feff}<w:styles xmlns:w=\"urn:w\">\n</w:styles><!-- after -->",
                "\u{feff}<w:styles xmlns:w=\"urn:w\">\n<new/></w:styles><!-- after -->",
            ),
            (
                r#"<ns:styles xmlns:ns="urn:w" />"#,
                r#"<ns:styles xmlns:ns="urn:w" ><new/></ns:styles>"#,
            ),
        ];
        for (before, after) in cases {
            let xml = before.replace("urn:w", W);
            let styles = StylesPart::read(xml.as_bytes(), &limits).expect("reads");
            let inserted = styles.insert(xml.clone().into_bytes(), "<new/>");
            assert_eq!(
                String::from_utf8(inserted).expect("UTF-8"),
                after.replace("urn:w", W)
            );
        }
        assert!(
            !StylesPart::read(format!(r#"<s:styles xmlns:s="{W}"/>"#).as_bytes(), &limits)
                .expect("reads")
                .binds_w
        );
        for refused in [
            format!(r#"<w:styles xmlns:w="{W}"/><w:styles xmlns:w="{W}"/>"#),
            format!(r#"<w:document xmlns:w="{W}"/>"#),
            r#"<styles xmlns="urn:other"/>"#.to_owned(),
            String::new(),
        ] {
            assert!(
                StylesPart::read(refused.as_bytes(), &limits).is_err(),
                "{refused}"
            );
        }
    }
}
