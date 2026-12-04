//! One paragraph as a mutable tree: what an edit parses, changes and writes back.

use std::ops::Range;

use xot::{NameId, NamespaceId, Node, PrefixId, Xot};

use super::changes::ChangeFlags;
use super::names::{FieldState, NO_BREAK_HYPHEN, Names};
use super::styles::{Hiding, RunFormat};
use crate::xml::{escape_attribute, write_node};

/// A paragraph parsed from its XML, with the namespace bindings of its ancestors in scope.
pub(super) struct ParagraphTree {
    pub(super) xot: Xot,
    pub(super) paragraph: Node,
    pub(super) names: Names,
    /// Bindings the paragraph inherits; in scope when writing, never written.
    inherited: Vec<(PrefixId, NamespaceId)>,
    /// The document's WordprocessingML namespace.
    w: NamespaceId,
}

/// What decides whether text of the paragraph shows, besides the paragraph itself.
#[derive(Clone, Copy)]
pub(super) struct Visibility<'h> {
    pub(super) hiding: &'h Hiding,
    /// What the style of the surrounding table sets.
    pub(super) table: Option<bool>,
    /// Complex fields open where the paragraph starts.
    pub(super) fields: FieldState<'h>,
}

/// Text of the paragraph and the elements it comes from.
pub(super) struct ParagraphText {
    pub(super) text: String,
    /// Whether hidden text was left out.
    pub(super) hidden: bool,
    /// Elements that contribute text, in document order. Their ranges tile `text`.
    pub(super) items: Vec<Item>,
}

impl ParagraphText {
    /// The items that the bytes `range` of the text touch, in document order.
    pub(super) fn touched(&self, range: &Range<usize>) -> Vec<Item> {
        self.items
            .iter()
            .filter(|item| item.range.start < range.end && item.range.end > range.start)
            .cloned()
            .collect()
    }
}

/// One element of a run that contributes to the paragraph text.
#[derive(Debug, Clone)]
pub(super) struct Item {
    pub(super) node: Node,
    pub(super) kind: ItemKind,
    /// Byte range of the element's text in [`ParagraphText::text`].
    pub(super) range: Range<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ItemKind {
    /// `w:t`: its text content.
    Text,
    /// `w:tab`: a tab character.
    Tab,
    /// `w:br` or `w:cr`: a line feed.
    Break,
    /// `w:noBreakHyphen`: a non-breaking hyphen, [`NO_BREAK_HYPHEN`].
    NoBreakHyphen,
}

impl ParagraphTree {
    /// Parses the XML of one `w:p` element. `scope` holds the bindings of its ancestors
    /// and `word` the WordprocessingML namespace of the document.
    pub(super) fn parse(xml: &str, scope: &[(String, String)], word: &str) -> Result<Self, String> {
        let mut wrapped = String::with_capacity(xml.len() + 64 * scope.len() + 32);
        wrapped.push_str("<docxee-fragment");
        for (prefix, uri) in scope {
            wrapped.push_str(" xmlns");
            if !prefix.is_empty() {
                wrapped.push(':');
                wrapped.push_str(prefix);
            }
            wrapped.push_str("=\"");
            escape_attribute(uri, &mut wrapped);
            wrapped.push('"');
        }
        wrapped.push('>');
        wrapped.push_str(xml);
        wrapped.push_str("</docxee-fragment>");

        let mut xot = Xot::new();
        let root = xot.parse(&wrapped).map_err(|error| error.to_string())?;
        let wrapper = xot
            .document_element(root)
            .map_err(|error| error.to_string())?;
        let paragraph = xot
            .children(wrapper)
            .find(|&child| xot.is_element(child))
            .ok_or("the fragment holds no element")?;
        let inherited = xot.namespace_declarations(wrapper);
        let w = xot.add_namespace(word);
        let names = Names::new(&mut xot, w);
        if xot.element(paragraph).map(|element| element.name()) != Some(names.p) {
            return Err("the fragment is not a paragraph".to_owned());
        }
        Ok(Self {
            xot,
            paragraph,
            names,
            inherited,
            w,
        })
    }

    /// Writes the paragraph element back as XML.
    pub(super) fn to_xml(&self) -> Result<String, String> {
        let mut out = String::new();
        write_node(&self.xot, self.paragraph, &self.inherited, &mut out)?;
        Ok(out)
    }

    /// Reads the text: `w:t`, `w:tab`, `w:br`, `w:cr` and `w:noBreakHyphen` children of
    /// runs that belong to the paragraph, are not hidden and are not field code, skipping
    /// subtrees that [`Names::hides_text`] names — the same text the index reads while
    /// streaming.
    pub(super) fn text(&self, visibility: Visibility<'_>) -> ParagraphText {
        let names = &self.names;
        let paragraph_style = self.paragraph_style(visibility.hiding);
        let mut text = String::new();
        let mut items = Vec::new();
        let mut hidden_text = false;
        let mut run_hidden: Option<(Node, bool)> = None;
        let mut fields = visibility.fields.open();
        for node in self.walk(|name| names.hides_text(name)) {
            if let Some(kind) = self.field_char(node) {
                fields.step(kind);
                continue;
            }
            let Some(run) = self.text_run(node) else {
                continue;
            };
            let name = self.name(node).expect("a text item is an element");
            let hidden = match run_hidden {
                Some((cached, hidden)) if cached == run => hidden,
                _ => {
                    let hidden = self.run_hidden(run, visibility, paragraph_style);
                    run_hidden = Some((run, hidden));
                    hidden
                }
            };
            if hidden || fields.in_code() {
                hidden_text |= self.has_text(node);
                continue;
            }
            let start = text.len();
            let kind = if name == names.t {
                for child in self.xot.children(node) {
                    if let Some(chunk) = self.xot.text_str(child) {
                        text.push_str(chunk);
                    }
                }
                ItemKind::Text
            } else if name == names.tab {
                text.push('\t');
                ItemKind::Tab
            } else if name == names.no_break_hyphen {
                text.push(NO_BREAK_HYPHEN);
                ItemKind::NoBreakHyphen
            } else {
                text.push('\n');
                ItemKind::Break
            };
            items.push(Item {
                node,
                kind,
                range: start..text.len(),
            });
        }
        ParagraphText {
            text,
            hidden: hidden_text,
            items,
        }
    }

    /// The run of an element that may carry text: a `w:t`, `w:tab`, `w:br`, `w:cr` or
    /// `w:noBreakHyphen` whose parent is a run.
    pub(super) fn text_run(&self, node: Node) -> Option<Node> {
        let names = &self.names;
        let name = self.name(node)?;
        let items = [
            names.t,
            names.tab,
            names.br,
            names.cr,
            names.no_break_hyphen,
        ];
        if !items.contains(&name) {
            return None;
        }
        self.xot
            .parent(node)
            .filter(|&parent| self.name(parent) == Some(names.r))
    }

    /// The `w:fldCharType` of a `w:fldChar` whose parent is a run, `Some(None)` when it
    /// has none; `None` for any other node.
    fn field_char(&self, node: Node) -> Option<Option<&str>> {
        let names = &self.names;
        if self.name(node) != Some(names.fld_char) {
            return None;
        }
        self.xot
            .parent(node)
            .filter(|&parent| self.name(parent) == Some(names.r))?;
        Some(self.xot.get_attribute(node, names.fld_char_type))
    }

    /// Whether a text element carries anything: a tab or break always does, a `w:t` when it
    /// is not empty.
    pub(super) fn has_text(&self, node: Node) -> bool {
        self.name(node) != Some(self.names.t)
            || self.xot.children(node).any(|child| {
                self.xot
                    .text_str(child)
                    .is_some_and(|text| !text.is_empty())
            })
    }

    /// Whether a text item holds nothing but text: no element, comment or processing
    /// instruction, which writing its text anew would drop.
    pub(super) fn holds_only_text(&self, node: Node) -> bool {
        self.xot
            .children(node)
            .all(|child| self.xot.text_str(child).is_some())
    }

    /// What the paragraph's style sets: that of [`ParagraphTree::style_id`], or else the
    /// default paragraph style.
    pub(super) fn paragraph_style(&self, hiding: &Hiding) -> Option<bool> {
        hiding.paragraph_style(self.style_id())
    }

    /// The id the paragraph's style is named by: the `w:val` of the first `w:pStyle` of a
    /// `w:pPr` that is the paragraph's first child. `None` without one, or when that
    /// `w:pStyle` has no `w:val`.
    pub(super) fn style_id(&self) -> Option<&str> {
        let names = &self.names;
        let style = self
            .first_child(self.paragraph)
            .filter(|&first| self.name(first) == Some(names.p_pr))
            .and_then(|properties| self.child(properties, names.p_style))?;
        self.xot.get_attribute(style, names.val)
    }

    /// The tracked changes the paragraph holds, read as the index reads them while
    /// streaming: every element of the document's WordprocessingML namespace under the
    /// paragraph, in subtrees its text skips too, with the children of its mark (the first
    /// `w:rPr` of a `w:pPr` that is the paragraph's first child) as the mark's changes.
    pub(super) fn changes(&self) -> ChangeFlags {
        let names = &self.names;
        let mark = self
            .first_child(self.paragraph)
            .filter(|&first| self.name(first) == Some(names.p_pr))
            .and_then(|properties| self.child(properties, names.r_pr));
        let mut changes = ChangeFlags::default();
        for node in self.walk(|_| false) {
            let name = self.name(node).expect("the walk lists elements");
            if self.xot.namespace_for_name(name) == self.w {
                let in_mark = mark.is_some() && self.xot.parent(node) == mark;
                changes.note(self.xot.local_name_str(name), in_mark);
            }
        }
        changes
    }

    /// Whether a run is hidden: by the properties of a `w:rPr` that is its first child, its
    /// paragraph's style or its table's style, as [`Hiding::hidden`] orders them.
    pub(super) fn run_hidden(
        &self,
        run: Node,
        visibility: Visibility<'_>,
        paragraph_style: Option<bool>,
    ) -> bool {
        let names = &self.names;
        let mut format = RunFormat::default();
        let properties = self
            .first_child(run)
            .filter(|&first| self.name(first) == Some(names.r_pr));
        if let Some(properties) = properties {
            for property in self.xot.children(properties) {
                let Some(name) = self.name(property) else {
                    continue;
                };
                if self.xot.namespace_for_name(name) == self.w {
                    let value = self.xot.get_attribute(property, names.val);
                    format.apply(self.xot.local_name_str(name), value, visibility.hiding);
                }
            }
        }
        visibility
            .hiding
            .hidden(format, paragraph_style, visibility.table)
    }

    /// The first child element of `node`.
    pub(super) fn first_child(&self, node: Node) -> Option<Node> {
        self.xot
            .children(node)
            .find(|&child| self.xot.is_element(child))
    }

    /// The first child element of `node` named `name`.
    pub(super) fn child(&self, node: Node, name: NameId) -> Option<Node> {
        self.xot
            .children(node)
            .find(|&child| self.name(child) == Some(name))
    }

    /// Elements under the paragraph in document order, without the paragraph itself. An
    /// element for which `prune` holds is listed, but not what it contains.
    pub(super) fn walk(&self, prune: impl Fn(NameId) -> bool) -> Vec<Node> {
        let mut found = Vec::new();
        let mut stack: Vec<Node> = self.xot.reverse_children(self.paragraph).collect();
        while let Some(node) = stack.pop() {
            let Some(name) = self.name(node) else {
                continue;
            };
            found.push(node);
            if !prune(name) {
                stack.extend(self.xot.reverse_children(node));
            }
        }
        found
    }

    /// Name of an element node, `None` for other nodes.
    pub(super) fn name(&self, node: Node) -> Option<NameId> {
        self.xot.element(node).map(|element| element.name())
    }

    /// Declares the prefix `w` for the WordprocessingML namespace on `element`, which an
    /// edit gave a `w:val`, when no prefix is in scope for that namespace. A paragraph that
    /// binds it only as the default namespace has none, and an attribute without a prefix
    /// is in no namespace, which Word ignores.
    pub(super) fn declare_word_prefix(&mut self, element: Node) {
        let word = self.xot.namespace_for_name(self.names.val);
        let empty = self.xot.empty_prefix();
        let bound = self
            .xot
            .namespaces_in_scope(element)
            .any(|(prefix, namespace)| prefix != empty && namespace == word);
        if !bound {
            let prefix = self.xot.add_prefix("w");
            self.xot.set_namespace(element, prefix, word);
        }
    }
}
