//! Serializer over a `xot` tree.
//!
//! It differs from `xot`'s own serializer in one respect that matters for lossless
//! editing: tab, line feed and carriage return in attribute values, and carriage return
//! in text, are written as character references. Written literally, a parser would
//! normalize them to spaces and line feeds, and Word keeps line breaks in attributes such
//! as the alternative text of a picture (`wp:docPr/@descr`).
//!
//! Namespace declarations are written where the source declared them, in source order;
//! a name takes the prefix in scope for its namespace, preferring the default namespace
//! for elements and the most recent declaration otherwise. Bindings inherited from
//! outside the written element are in scope but not written.

use std::collections::HashMap;

use xot::{NameId, NamespaceId, Node, NodeEdge, PrefixId, Value, Xot};

/// Appends the serialization of `node` and its descendants to `out`, with `inherited`
/// namespace bindings in scope.
pub(crate) fn write_node(
    xot: &Xot,
    node: Node,
    inherited: &[(PrefixId, NamespaceId)],
    out: &mut String,
) -> Result<(), String> {
    let mut scope = Scope::new(xot);
    scope.enter(xot, inherited);
    for edge in xot.traverse(node) {
        match edge {
            NodeEdge::Start(node) => match xot.value(node) {
                Value::Element(element) => {
                    let declarations = xot.namespace_declarations(node);
                    scope.enter(xot, &declarations);
                    out.push('<');
                    scope.write_element_name(xot, element.name(), out)?;
                    for (prefix, namespace) in &declarations {
                        out.push_str(" xmlns");
                        if *prefix != xot.empty_prefix() {
                            out.push(':');
                            out.push_str(xot.prefix_str(*prefix));
                        }
                        out.push_str("=\"");
                        escape_attribute(xot.namespace_str(*namespace), out);
                        out.push('"');
                    }
                    for (name, value) in xot.attributes(node).iter() {
                        out.push(' ');
                        scope.write_attribute_name(xot, name, out)?;
                        out.push_str("=\"");
                        escape_attribute(value, out);
                        out.push('"');
                    }
                    out.push_str(if xot.first_child(node).is_none() {
                        "/>"
                    } else {
                        ">"
                    });
                }
                Value::Text(text) => escape_text(text.get(), out),
                Value::Comment(comment) => {
                    out.push_str("<!--");
                    out.push_str(comment.get());
                    out.push_str("-->");
                }
                Value::ProcessingInstruction(instruction) => {
                    out.push_str("<?");
                    out.push_str(xot.local_name_str(instruction.target()));
                    if let Some(data) = instruction.data() {
                        out.push(' ');
                        out.push_str(data);
                    }
                    out.push_str("?>");
                }
                Value::Document | Value::Attribute(_) | Value::Namespace(_) => {}
            },
            NodeEdge::End(node) => {
                if let Value::Element(element) = xot.value(node) {
                    if xot.first_child(node).is_some() {
                        out.push_str("</");
                        scope.write_element_name(xot, element.name(), out)?;
                        out.push('>');
                    }
                    scope.leave();
                }
            }
        }
    }
    Ok(())
}

/// Namespace bindings in scope, with the prefix choice cached per element that declares
/// namespaces. Word declares its namespaces once on the root element, so the cache is
/// rebuilt rarely.
struct Scope {
    bindings: Vec<(PrefixId, NamespaceId)>,
    frames: Vec<Frame>,
}

struct Frame {
    /// Length of `bindings` before the element was entered.
    bindings_before: usize,
    /// Prefix choice for this element and its descendants, when the element declared
    /// namespaces; otherwise the enclosing choice applies.
    choice: Option<Choice>,
}

#[derive(Clone)]
struct Choice {
    element: HashMap<NamespaceId, PrefixId>,
    attribute: HashMap<NamespaceId, PrefixId>,
}

impl Scope {
    fn new(xot: &Xot) -> Self {
        let bindings = vec![
            (xot.empty_prefix(), xot.no_namespace()),
            (xot.xml_prefix(), xot.xml_namespace()),
        ];
        let choice = Choice::from_bindings(xot, &bindings);
        Self {
            bindings,
            frames: vec![Frame {
                bindings_before: 0,
                choice: Some(choice),
            }],
        }
    }

    fn enter(&mut self, xot: &Xot, declarations: &[(PrefixId, NamespaceId)]) {
        let bindings_before = self.bindings.len();
        let choice = (!declarations.is_empty()).then(|| {
            self.bindings.extend_from_slice(declarations);
            Choice::from_bindings(xot, &self.bindings)
        });
        self.frames.push(Frame {
            bindings_before,
            choice,
        });
    }

    fn leave(&mut self) {
        if let Some(frame) = self.frames.pop() {
            self.bindings.truncate(frame.bindings_before);
        }
    }

    fn choice(&self) -> &Choice {
        self.frames
            .iter()
            .rev()
            .find_map(|frame| frame.choice.as_ref())
            .expect("the outermost frame always has a choice")
    }

    fn write_element_name(&self, xot: &Xot, name: NameId, out: &mut String) -> Result<(), String> {
        let namespace = xot.namespace_for_name(name);
        let prefix = self.choice().element.get(&namespace).copied();
        write_prefixed(xot, prefix, name, out)
    }

    fn write_attribute_name(
        &self,
        xot: &Xot,
        name: NameId,
        out: &mut String,
    ) -> Result<(), String> {
        let namespace = xot.namespace_for_name(name);
        if namespace == xot.no_namespace() {
            out.push_str(xot.local_name_str(name));
            return Ok(());
        }
        let prefix = self.choice().attribute.get(&namespace).copied();
        write_prefixed(xot, prefix, name, out)
    }
}

impl Choice {
    fn from_bindings(xot: &Xot, bindings: &[(PrefixId, NamespaceId)]) -> Self {
        let mut live = HashMap::new();
        for (prefix, namespace) in bindings {
            live.insert(*prefix, *namespace);
        }
        let mut element = HashMap::new();
        let mut attribute = HashMap::new();
        for (prefix, namespace) in bindings {
            if live.get(prefix) != Some(namespace) {
                continue;
            }
            if *prefix != xot.empty_prefix() {
                attribute.insert(*namespace, *prefix);
            }
            element.insert(*namespace, *prefix);
        }
        if let Some(default) = live.get(&xot.empty_prefix()) {
            element.insert(*default, xot.empty_prefix());
        }
        Self { element, attribute }
    }
}

fn write_prefixed(
    xot: &Xot,
    prefix: Option<PrefixId>,
    name: NameId,
    out: &mut String,
) -> Result<(), String> {
    let prefix = prefix.ok_or_else(|| {
        format!(
            "no prefix is declared for namespace {:?} of {}",
            xot.uri_str(name),
            xot.local_name_str(name)
        )
    })?;
    if prefix != xot.empty_prefix() {
        out.push_str(xot.prefix_str(prefix));
        out.push(':');
    }
    out.push_str(xot.local_name_str(name));
    Ok(())
}

fn escape_text(text: &str, out: &mut String) {
    escape(text, out, |c| match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '>' => Some("&gt;"),
        '\r' => Some("&#13;"),
        _ => None,
    });
}

/// Escapes an attribute value for a double-quoted attribute.
pub(crate) fn escape_attribute(value: &str, out: &mut String) {
    escape(value, out, attribute_escape);
}

/// How many bytes [`escape_attribute`] writes for `value`.
pub(crate) fn escaped_attribute_len(value: &str) -> usize {
    value
        .chars()
        .map(|c| attribute_escape(c).map_or(c.len_utf8(), str::len))
        .sum()
}

fn attribute_escape(c: char) -> Option<&'static str> {
    match c {
        '&' => Some("&amp;"),
        '<' => Some("&lt;"),
        '"' => Some("&quot;"),
        '\t' => Some("&#9;"),
        '\n' => Some("&#10;"),
        '\r' => Some("&#13;"),
        _ => None,
    }
}

/// Copies `text` to `out` in runs, replacing the characters `escaped` maps.
fn escape(text: &str, out: &mut String, escaped: impl Fn(char) -> Option<&'static str>) {
    let mut rest = text;
    while let Some((at, replacement)) = rest
        .char_indices()
        .find_map(|(at, c)| escaped(c).map(|replacement| (at, replacement)))
    {
        out.push_str(&rest[..at]);
        out.push_str(replacement);
        rest = &rest[at + 1..];
    }
    out.push_str(rest);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Serializes the document element of `xml`, or its first child when `inner` is set,
    /// with the bindings of its parent inherited.
    fn serialize(xml: &str, inner: bool) -> String {
        let mut xot = Xot::new();
        let root = xot.parse(xml).expect("test XML parses");
        let mut node = xot.document_element(root).expect("an element");
        let mut inherited = Vec::new();
        if inner {
            inherited = xot.namespace_declarations(node);
            node = xot.first_child(node).expect("a child");
        }
        let mut out = String::new();
        write_node(&xot, node, &inherited, &mut out).expect("serializes");
        out
    }

    fn roundtrip(xml: &str) -> String {
        serialize(xml, false)
    }

    #[test]
    fn whitespace_references_in_attributes_and_carriage_return_in_text_survive() {
        let xml = r#"<a d="one&#10;two&#9;three&#13;">x&#13;y</a>"#;
        let once = roundtrip(xml);
        assert_eq!(once, xml);
        assert_eq!(roundtrip(&once), xml);
    }

    #[test]
    fn unused_namespace_declarations_stay_where_they_were() {
        let xml = concat!(
            r#"<w:document xmlns:mc="urn:mc" xmlns:w14="urn:w14" xmlns:w="urn:w" mc:Ignorable="w14">"#,
            r#"<w:body><w:p/></w:body></w:document>"#
        );
        assert_eq!(roundtrip(xml), xml);
    }

    #[test]
    fn default_namespace_and_redeclared_prefix_resolve_by_scope() {
        let xml = r#"<r xmlns="urn:a" xmlns:p="urn:b"><p:x p:k="1"><y xmlns:p="urn:c" p:k="2"/></p:x></r>"#;
        assert_eq!(roundtrip(xml), xml);
    }

    #[test]
    fn comments_processing_instructions_and_xml_space_are_kept() {
        let xml = r#"<a><?mso-application progid="Word.Document"?><!-- note --><b xml:space="preserve"> x </b></a>"#;
        assert_eq!(roundtrip(xml), xml);
    }

    #[test]
    fn inherited_bindings_are_used_but_not_written() {
        let xml = r#"<wrap xmlns:w="urn:w" xmlns:x="urn:x"><w:p x:id="1"><w:r xmlns:y="urn:y" y:k="2"/></w:p></wrap>"#;
        assert_eq!(
            serialize(xml, true),
            r#"<w:p x:id="1"><w:r xmlns:y="urn:y" y:k="2"/></w:p>"#
        );
    }
}
