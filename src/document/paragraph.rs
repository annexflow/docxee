//! One paragraph as a mutable tree: what an edit parses, changes and writes back.

use std::ops::Range;

use xot::{NameId, NamespaceId, Node, PrefixId, Xot};

use super::index::Scope;
use super::names::Names;
use super::styles::{Hiding, on};
use crate::xml::{escape_attribute, write_node};

/// A paragraph parsed from its XML, with the namespace bindings of its ancestors in scope.
pub(super) struct ParagraphTree {
    pub(super) xot: Xot,
    pub(super) paragraph: Node,
    pub(super) names: Names,
    /// Bindings the paragraph inherits; in scope when writing, never written.
    inherited: Vec<(PrefixId, NamespaceId)>,
}

/// Text of the paragraph and the elements it comes from.
pub(super) struct ParagraphText {
    pub(super) text: String,
    /// Whether hidden text was left out.
    pub(super) hidden: bool,
    /// Elements that contribute text, in document order. Their ranges tile `text`.
    pub(super) items: Vec<Item>,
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
}

impl ParagraphTree {
    /// Parses the XML of one `w:p` element. `scope` holds the bindings of its ancestors
    /// and `word` the WordprocessingML namespace of the document.
    pub(super) fn parse(xml: &str, scope: &Scope, word: &str) -> Result<Self, String> {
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
        })
    }

    /// Writes the paragraph element back as XML.
    pub(super) fn to_xml(&self) -> Result<String, String> {
        let mut out = String::new();
        write_node(&self.xot, self.paragraph, &self.inherited, &mut out)?;
        Ok(out)
    }

    /// Reads the text: `w:t`, `w:tab`, `w:br` and `w:cr` children of runs that belong to
    /// the paragraph and are not hidden, skipping subtrees that [`Names::hides_text`]
    /// names — the same text the index reads while streaming.
    pub(super) fn text(&self, hiding: &Hiding) -> ParagraphText {
        let names = &self.names;
        let paragraph_style = match self.child(self.paragraph, names.p_pr) {
            Some(properties) => match self.child(properties, names.p_style) {
                Some(style) => hiding.paragraph_style(self.xot.get_attribute(style, names.val)),
                None => hiding.paragraph_style(None),
            },
            None => hiding.paragraph_style(None),
        };
        let mut text = String::new();
        let mut items = Vec::new();
        let mut hidden_text = false;
        let mut run_hidden: Option<(Node, bool)> = None;
        for node in self.walk(|name| names.hides_text(name)) {
            let Some(name) = self.name(node) else {
                continue;
            };
            let Some(run) = self
                .xot
                .parent(node)
                .filter(|&parent| self.name(parent) == Some(names.r))
            else {
                continue;
            };
            if ![names.t, names.tab, names.br, names.cr].contains(&name) {
                continue;
            }
            let hidden = match run_hidden {
                Some((cached, hidden)) if cached == run => hidden,
                _ => {
                    let hidden = self.run_hidden(run, hiding, paragraph_style);
                    run_hidden = Some((run, hidden));
                    hidden
                }
            };
            if hidden {
                hidden_text |= name != names.t
                    || self.xot.children(node).any(|child| {
                        self.xot
                            .text_str(child)
                            .is_some_and(|text| !text.is_empty())
                    });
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
            } else if name == names.br || name == names.cr {
                text.push('\n');
                ItemKind::Break
            } else {
                continue;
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

    /// Whether a run is hidden: by its own `w:vanish` or `w:specVanish`, its character
    /// style, or its paragraph's style, as [`Hiding::hidden`] orders them.
    fn run_hidden(&self, run: Node, hiding: &Hiding, paragraph_style: Option<bool>) -> bool {
        let names = &self.names;
        let mut direct = None;
        let mut character_style = None;
        if let Some(properties) = self.child(run, names.r_pr) {
            for property in self.xot.children(properties) {
                let Some(name) = self.name(property) else {
                    continue;
                };
                let value = self.xot.get_attribute(property, names.val);
                if name == names.vanish {
                    direct = Some(value.is_none_or(on));
                } else if name == names.spec_vanish && value.is_none_or(on) {
                    direct = Some(true);
                } else if name == names.r_style {
                    character_style = value.and_then(|id| hiding.character_style(id));
                }
            }
        }
        hiding.hidden(direct, character_style, paragraph_style)
    }

    /// The first child element of `node` named `name`.
    fn child(&self, node: Node, name: NameId) -> Option<Node> {
        self.xot
            .children(node)
            .find(|&child| self.name(child) == Some(name))
    }

    /// Elements under the paragraph in document order, without the paragraph itself and
    /// without the subtrees of elements for which `prune` holds.
    pub(super) fn walk(&self, prune: impl Fn(NameId) -> bool) -> Vec<Node> {
        let mut found = Vec::new();
        let mut stack: Vec<Node> = self.xot.reverse_children(self.paragraph).collect();
        while let Some(node) = stack.pop() {
            let Some(name) = self.name(node) else {
                continue;
            };
            if prune(name) {
                continue;
            }
            found.push(node);
            stack.extend(self.xot.reverse_children(node));
        }
        found
    }

    /// Name of an element node, `None` for other nodes.
    pub(super) fn name(&self, node: Node) -> Option<NameId> {
        self.xot.element(node).map(|element| element.name())
    }
}
