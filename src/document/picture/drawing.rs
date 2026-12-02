//! A picture inserted into a paragraph's tree: the run that holds the insertion point is
//! split there, and a run holding the drawing goes between its halves.

use std::collections::HashMap;
use std::ops::Range;

use xot::{NameId, NamespaceId, Node, PrefixId, Xot};

use super::Vocabulary;
use crate::Boundary;
use crate::document::names;
use crate::document::paragraph::{ItemKind, ParagraphText, ParagraphTree, Visibility};

/// What a new inline drawing shows and how it is named.
pub(super) struct Drawing<'a> {
    pub(super) vocabulary: &'static Vocabulary,
    /// The id of `wp:docPr` and `pic:cNvPr`.
    pub(super) id: u64,
    /// The name of the picture's file.
    pub(super) name: &'a str,
    pub(super) description: &'a str,
    /// The id of the relationship that names the picture's file.
    pub(super) relationship: &'a str,
    /// Width and height in EMU.
    pub(super) extent: (u64, u64),
}

impl ParagraphTree {
    /// What lies between the ends of the fragment at `range` of `text`, this paragraph's
    /// text, that an edit may not span: the start of a field, whose code follows it, or
    /// text in a hidden run. Nothing in the fragment changes, but an edit spans what it
    /// names. The end of a field may lie there: its result is text like any other.
    pub(super) fn hidden_between(
        &self,
        text: &ParagraphText,
        range: Range<usize>,
        visibility: Visibility<'_>,
    ) -> Option<Boundary> {
        let mut touched = text
            .items
            .iter()
            .filter(|item| item.range.start < range.end && item.range.end > range.start);
        let (first, last) = (touched.next()?.node, touched.next_back()?.node);
        let names = &self.names;
        let paragraph_style = self.paragraph_style(visibility.hiding);
        self.walk(|name| names.hides_structure(name))
            .into_iter()
            .skip_while(|&node| node != first)
            .skip(1)
            .take_while(|&node| node != last)
            .find_map(|node| {
                if self.name(node) == Some(names.fld_char)
                    && self.xot.get_attribute(node, names.fld_char_type) == Some("begin")
                {
                    return Some(Boundary::Field);
                }
                let run = self.text_run(node)?;
                (self.has_text(node) && self.run_hidden(run, visibility, paragraph_style))
                    .then_some(Boundary::HiddenText)
            })
    }

    /// Puts a run holding `drawing` right after byte `end` of `text`, this paragraph's
    /// text, which must end a fragment. The run that holds the fragment's last character
    /// is split after it when its content goes on; both halves and the new run take its
    /// properties. Returns the boundary the insertion point lies inside, and changes
    /// nothing, when a new run there would join a wrapper or a field's result.
    pub(super) fn insert_drawing(
        &mut self,
        text: &ParagraphText,
        end: usize,
        visibility: Visibility<'_>,
        drawing: &Drawing<'_>,
    ) -> Result<(), Boundary> {
        let item = text
            .items
            .iter()
            .rev()
            .find(|item| item.range.start < end)
            .expect("a fragment ending at `end` ends inside an item");
        let run = self
            .xot
            .parent(item.node)
            .expect("a text item sits in a run");
        if let Some(boundary) = self.enclosing(run, item.node, visibility) {
            return Err(boundary);
        }
        let cut = end - item.range.start;
        let rest = if item.kind == ItemKind::Text && cut < item.range.len() {
            Some(self.split_text_at(item.node, cut))
        } else {
            self.xot
                .following_siblings(item.node)
                .skip(1)
                .find(|&node| self.xot.is_element(node))
        };
        let properties = self
            .xot
            .children(run)
            .find(|&child| self.xot.is_element(child))
            .filter(|&first| self.name(first) == Some(self.names.r_pr));
        if let Some(rest) = rest {
            let second = self.element_like(run, true);
            let moved: Vec<Node> = self.xot.following_siblings(rest).collect();
            self.move_to_front(moved, second);
            if let Some(properties) = properties {
                let copy = self.xot.clone_node(properties);
                self.xot
                    .prepend(second, copy)
                    .expect("a run accepts its properties");
            }
            self.xot
                .insert_after(run, second)
                .expect("a run accepts a sibling");
        }
        let picture = self.element_like(run, false);
        if let Some(properties) = properties {
            let copy = self.xot.clone_node(properties);
            self.xot
                .append(picture, copy)
                .expect("a run accepts its properties");
        }
        let element = self.drawing(run, drawing);
        self.xot
            .append(picture, element)
            .expect("a run accepts a drawing");
        self.xot
            .insert_after(run, picture)
            .expect("a run accepts a sibling");
        Ok(())
    }

    /// What a run put next to `run` would land inside: the closest wrapper between `run`
    /// and the paragraph, or the result of a complex field open at `item`.
    fn enclosing(&self, run: Node, item: Node, visibility: Visibility<'_>) -> Option<Boundary> {
        let names = &self.names;
        let parent = self.xot.parent(run)?;
        if parent != self.paragraph {
            let kinds: [(Boundary, &[NameId]); 7] = [
                (Boundary::Hyperlink, &[names.hyperlink]),
                (
                    Boundary::TrackedChange,
                    &[names.ins, names.del, names.move_from, names.move_to],
                ),
                (Boundary::ContentControl, &[names.sdt]),
                (Boundary::Field, &[names.fld_simple]),
                (
                    Boundary::Markup,
                    &[names.smart_tag, names.custom_xml, names.dir, names.bdo],
                ),
                (Boundary::Ruby, &[names.ruby, names.rt, names.ruby_base]),
                (Boundary::AlternateContent, &[names.alternate_content]),
            ];
            let known = std::iter::successors(Some(parent), |&node| self.xot.parent(node))
                .take_while(|&node| node != self.paragraph)
                .find_map(|ancestor| {
                    let name = self.name(ancestor)?;
                    kinds
                        .iter()
                        .find(|(_, names)| names.contains(&name))
                        .map(|&(boundary, _)| boundary)
                });
            return Some(known.unwrap_or(Boundary::InlineContent));
        }
        let mut fields = visibility.fields.to_vec();
        for node in self.walk(|name| names.hides_text(name)) {
            if node == item {
                break;
            }
            let in_run = self
                .xot
                .parent(node)
                .is_some_and(|parent| self.name(parent) == Some(names.r));
            if self.name(node) == Some(names.fld_char) && in_run {
                names::step_field(
                    &mut fields,
                    self.xot.get_attribute(node, names.fld_char_type),
                );
            }
        }
        (!fields.is_empty()).then_some(Boundary::Field)
    }

    /// Splits the `w:t` `element` after byte `cut` of its text, which lies inside it, and
    /// returns the new `w:t` after it that holds the rest. Both keep their attributes and
    /// preserve spaces that Word would otherwise trim.
    fn split_text_at(&mut self, element: Node, cut: usize) -> Node {
        let xot = &self.xot;
        let mut before = 0;
        let (child, at) = xot
            .children(element)
            .filter_map(|child| Some((child, xot.text_str(child)?.len())))
            .find_map(|(child, length)| {
                if cut <= before + length {
                    return Some((child, cut - before));
                }
                before += length;
                None
            })
            .expect("the cut lies inside the element's text");
        let whole = xot.text_str(child).expect("a text node");
        let (head, tail) = (whole[..at].to_owned(), whole[at..].to_owned());
        let second = self.element_like(element, true);
        let moved: Vec<Node> = self.xot.following_siblings(child).skip(1).collect();
        self.move_to_front(moved, second);
        if !tail.is_empty() {
            let node = self.xot.new_text(&tail);
            self.xot.prepend(second, node).expect("a w:t accepts text");
        }
        self.xot.text_mut(child).expect("a text node").set(head);
        self.xot
            .insert_after(element, second)
            .expect("a run child accepts a sibling");
        self.preserve_spaces(element);
        self.preserve_spaces(second);
        second
    }

    /// Moves `nodes`, siblings in document order, to the front of `parent`, keeping their
    /// order. The last goes first, so that no two text nodes meet on the way and merge.
    fn move_to_front(&mut self, nodes: Vec<Node>, parent: Node) {
        for node in nodes.into_iter().rev() {
            self.xot.detach(node).expect("a child can be detached");
            self.xot
                .prepend(parent, node)
                .expect("an element accepts children");
        }
    }

    /// A new element named as `element`, with its namespace declarations, so that what
    /// moves into it keeps its prefixes, and with its attributes when `attributes` holds.
    fn element_like(&mut self, element: Node, attributes: bool) -> Node {
        let xot = &mut self.xot;
        let name = xot.element(element).expect("an element").name();
        let copy = xot.new_element(name);
        for (prefix, namespace) in xot.namespace_declarations(element) {
            xot.set_namespace(copy, prefix, namespace);
        }
        if attributes {
            let values: Vec<(NameId, String)> = xot
                .attributes(element)
                .iter()
                .map(|(name, value)| (name, value.clone()))
                .collect();
            for (name, value) in values {
                xot.set_attribute(copy, name, value);
            }
        }
        copy
    }

    /// Marks a `w:t` to preserve spaces when Word would otherwise trim or collapse them:
    /// white space at either end, or two spaces in a row.
    fn preserve_spaces(&mut self, element: Node) {
        let text: String = self
            .xot
            .children(element)
            .filter_map(|child| self.xot.text_str(child))
            .collect();
        let space = |c: char| matches!(c, ' ' | '\t' | '\n' | '\r');
        let needed = text.starts_with(space) || text.ends_with(space) || text.contains("  ");
        if needed && self.xot.get_attribute(element, self.names.xml_space) != Some("preserve") {
            self.xot
                .set_attribute(element, self.names.xml_space, "preserve");
        }
    }

    /// A `w:drawing` holding `drawing` inline, for a run with the bindings in scope at
    /// `scope`. The namespaces it uses that no binding there gives a prefix are declared on
    /// it.
    fn drawing(&mut self, scope: Node, drawing: &Drawing<'_>) -> Node {
        let w = self.xot.namespace_for_name(self.names.r);
        let bound = in_scope(&self.xot, scope);
        let xot = &mut self.xot;
        let name = xot.add_name_ns("drawing", w);
        let root = xot.new_element(name);
        let vocabulary = drawing.vocabulary;
        let wp = declare(xot, root, &bound, vocabulary.wp, "wp", false);
        let a = declare(xot, root, &bound, vocabulary.a, "a", false);
        let pic = declare(xot, root, &bound, vocabulary.pic, "pic", false);
        let r = declare(xot, root, &bound, vocabulary.r, "r", true);

        let id = drawing.id.to_string();
        let (cx, cy) = (drawing.extent.0.to_string(), drawing.extent.1.to_string());
        let zero = |keys: &[&'static str]| keys.iter().map(|&key| (key, "0")).collect::<Vec<_>>();
        let inline = append(
            xot,
            root,
            wp,
            "inline",
            &zero(&["distT", "distB", "distL", "distR"]),
        );
        append(
            xot,
            inline,
            wp,
            "extent",
            &[("cx", cx.as_str()), ("cy", cy.as_str())],
        );
        append(
            xot,
            inline,
            wp,
            "effectExtent",
            &zero(&["l", "t", "r", "b"]),
        );
        let title = format!("Picture {id}");
        let mut properties = vec![("id", id.as_str()), ("name", title.as_str())];
        if !drawing.description.is_empty() {
            properties.push(("descr", drawing.description));
        }
        append(xot, inline, wp, "docPr", &properties);
        let frame = append(xot, inline, wp, "cNvGraphicFramePr", &[]);
        append(
            xot,
            frame,
            a,
            "graphicFrameLocks",
            &[("noChangeAspect", "1")],
        );
        let graphic = append(xot, inline, a, "graphic", &[]);
        let data = append(xot, graphic, a, "graphicData", &[("uri", vocabulary.pic)]);
        let picture = append(xot, data, pic, "pic", &[]);
        let non_visual = append(xot, picture, pic, "nvPicPr", &[]);
        append(
            xot,
            non_visual,
            pic,
            "cNvPr",
            &[("id", id.as_str()), ("name", drawing.name)],
        );
        append(xot, non_visual, pic, "cNvPicPr", &[]);
        let fill = append(xot, picture, pic, "blipFill", &[]);
        let blip = append(xot, fill, a, "blip", &[]);
        let embed = xot.add_name_ns("embed", r);
        xot.set_attribute(blip, embed, drawing.relationship);
        let stretch = append(xot, fill, a, "stretch", &[]);
        append(xot, stretch, a, "fillRect", &[]);
        let shape = append(xot, picture, pic, "spPr", &[]);
        let transform = append(xot, shape, a, "xfrm", &[]);
        append(xot, transform, a, "off", &[("x", "0"), ("y", "0")]);
        append(
            xot,
            transform,
            a,
            "ext",
            &[("cx", cx.as_str()), ("cy", cy.as_str())],
        );
        let geometry = append(xot, shape, a, "prstGeom", &[("prst", "rect")]);
        append(xot, geometry, a, "avLst", &[]);
        root
    }
}

/// The bindings in scope at `node`: each prefix with its innermost namespace.
fn in_scope(xot: &Xot, node: Node) -> HashMap<PrefixId, NamespaceId> {
    let mut scope = HashMap::new();
    for ancestor in xot.ancestors(node) {
        if !xot.is_element(ancestor) {
            continue;
        }
        for (prefix, namespace) in xot.namespaces(ancestor).iter() {
            scope.entry(prefix).or_insert(*namespace);
        }
    }
    scope
}

/// The namespace `uri`, declared on `element` unless a binding in `scope` gives it a
/// prefix (a non-empty one when `attribute`, since only a prefix puts an attribute in a
/// namespace). A declaration takes `preferred`, or `preferred` and a number, whichever no
/// binding in scope uses, so that it hides none of them.
fn declare(
    xot: &mut Xot,
    element: Node,
    scope: &HashMap<PrefixId, NamespaceId>,
    uri: &str,
    preferred: &str,
    attribute: bool,
) -> NamespaceId {
    let namespace = xot.add_namespace(uri);
    let empty = xot.empty_prefix();
    let bound = scope
        .iter()
        .any(|(&prefix, &bound)| bound == namespace && !(attribute && prefix == empty));
    if bound {
        return namespace;
    }
    let declared = xot.namespace_declarations(element);
    let prefix = (0u32..)
        .map(|number| match number {
            0 => xot.add_prefix(preferred),
            number => xot.add_prefix(&format!("{preferred}{number}")),
        })
        .find(|prefix| {
            !scope.contains_key(prefix) && !declared.iter().any(|(taken, _)| taken == prefix)
        })
        .expect("some prefix is unused");
    xot.set_namespace(element, prefix, namespace);
    namespace
}

/// Appends to `parent` an element `local` in `namespace` with unprefixed `attributes`, and
/// returns it.
fn append(
    xot: &mut Xot,
    parent: Node,
    namespace: NamespaceId,
    local: &str,
    attributes: &[(&str, &str)],
) -> Node {
    let name = xot.add_name_ns(local, namespace);
    let element = xot.new_element(name);
    for &(key, value) in attributes {
        let key = xot.add_name(key);
        xot.set_attribute(element, key, value);
    }
    xot.append(parent, element)
        .expect("a new element accepts children");
    element
}
