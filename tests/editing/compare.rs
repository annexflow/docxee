//! Part-by-part comparison of two DOCX packages: what stayed byte for byte, what stayed
//! the same XML, and what was lost.
//!
//! XML is read with `quick-xml`, a parser independent of the tree that `docxee` edits, so
//! a loss in parsing or serialization shows up here instead of cancelling out.

use std::collections::BTreeMap;
use std::io::{Cursor, Read};

use quick_xml::events::Event;
use quick_xml::name::{PrefixDeclaration, ResolveResult};
use quick_xml::{NsReader, XmlVersion};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

/// Decompressed bytes of every entry, by name.
pub fn parts(docx: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(docx)).expect("a ZIP archive");
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index(index).expect("an entry");
            let name = entry.name().expect("a name").into_owned();
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).expect("entry bytes");
            (name, bytes)
        })
        .collect()
}

/// An entry as the archive stores it. Equal entries mean the entry was copied, not
/// recompressed.
#[derive(Debug, PartialEq, Eq)]
pub struct RawEntry {
    pub name: String,
    pub method: String,
    pub crc: u32,
    /// Modification time as the archive records it.
    pub modified: String,
    /// Extra fields, as one block.
    pub extra: Option<Vec<u8>>,
    pub compressed: Vec<u8>,
}

/// Every entry as the archive stores it, in archive order.
pub fn raw_entries(docx: &[u8]) -> Vec<RawEntry> {
    let mut archive = zip::ZipArchive::new(Cursor::new(docx)).expect("a ZIP archive");
    (0..archive.len())
        .map(|index| {
            let mut entry = archive.by_index_raw(index).expect("an entry");
            let mut compressed = Vec::new();
            entry.read_to_end(&mut compressed).expect("raw entry bytes");
            RawEntry {
                name: entry.name().expect("a name").into_owned(),
                method: format!("{:?}", entry.compression()),
                crc: entry.crc32(),
                modified: format!("{:?}", entry.last_modified()),
                extra: entry.extra_data(),
                compressed,
            }
        })
        .collect()
}

/// How a part of the second package relates to the same part of the first.
#[derive(Debug, PartialEq, Eq)]
pub enum Status {
    /// Byte for byte the same.
    Same,
    /// Different bytes, same XML: elements, attributes, namespace declarations, text,
    /// comments and processing instructions in the same order.
    XmlEqual,
    /// Different XML.
    Changed(Box<Diff>),
    /// A binary part with different bytes.
    BinaryChanged,
    /// Absent from the second package.
    Missing,
    /// Absent from the first package.
    Added,
}

/// What changed in an XML part, as multisets.
#[derive(Debug, PartialEq, Eq, Default)]
pub struct Diff {
    pub lost_elements: Counter,
    pub added_elements: Counter,
    pub lost_attributes: Counter,
    pub added_attributes: Counter,
    pub lost_namespaces: Counter,
    pub added_namespaces: Counter,
    /// Concatenated `w:t` text before and after.
    pub text: (String, String),
    /// Position and the two events where the canonical streams first differ.
    pub first_difference: (usize, Option<String>, Option<String>),
}

impl Diff {
    /// Elements, attributes and namespace declarations that the second part lacks.
    pub fn lost(&self) -> usize {
        [
            &self.lost_elements,
            &self.lost_attributes,
            &self.lost_namespaces,
        ]
        .iter()
        .flat_map(|counter| counter.values())
        .sum()
    }
}

pub type Counter = BTreeMap<String, usize>;

/// Compares every part of two packages.
pub fn compare(before: &[u8], after: &[u8]) -> BTreeMap<String, Status> {
    let (before, after) = (parts(before), parts(after));
    let mut names: Vec<&String> = before.keys().chain(after.keys()).collect();
    names.sort();
    names.dedup();
    names
        .into_iter()
        .map(|name| {
            let status = match (before.get(name), after.get(name)) {
                (Some(_), None) => Status::Missing,
                (None, Some(_)) => Status::Added,
                (Some(old), Some(new)) if old == new => Status::Same,
                (Some(_), Some(_)) if !is_xml(name) => Status::BinaryChanged,
                (Some(old), Some(new)) => {
                    let (old, new) = (profile(old), profile(new));
                    if old.events == new.events {
                        Status::XmlEqual
                    } else {
                        Status::Changed(Box::new(Diff {
                            lost_elements: minus(&old.elements, &new.elements),
                            added_elements: minus(&new.elements, &old.elements),
                            lost_attributes: minus(&old.attributes, &new.attributes),
                            added_attributes: minus(&new.attributes, &old.attributes),
                            lost_namespaces: minus(&old.namespaces, &new.namespaces),
                            added_namespaces: minus(&new.namespaces, &old.namespaces),
                            first_difference: first_difference(&old.events, &new.events),
                            text: (old.text, new.text),
                        }))
                    }
                }
                (None, None) => unreachable!("the name comes from one of the packages"),
            };
            (name.clone(), status)
        })
        .collect()
}

fn first_difference(old: &[String], new: &[String]) -> (usize, Option<String>, Option<String>) {
    let index = old
        .iter()
        .zip(new)
        .position(|(old, new)| old != new)
        .unwrap_or(old.len().min(new.len()));
    (index, old.get(index).cloned(), new.get(index).cloned())
}

fn is_xml(name: &str) -> bool {
    name.ends_with(".xml") || name.ends_with(".rels")
}

fn minus(left: &Counter, right: &Counter) -> Counter {
    left.iter()
        .filter_map(|(key, &count)| {
            let rest = count.saturating_sub(right.get(key).copied().unwrap_or(0));
            (rest > 0).then(|| (key.clone(), rest))
        })
        .collect()
}

/// The XML of a part reduced to what a conforming parser sees.
#[derive(Debug, Default)]
pub struct Profile {
    /// Canonical event stream. An empty-element tag and a start-end pair read the same;
    /// adjacent text, CDATA and references merge into one text event.
    pub events: Vec<String>,
    /// Element counts by `{namespace}local`.
    pub elements: Counter,
    /// Attribute counts by `{element}@{namespace}local=value`.
    pub attributes: Counter,
    /// Namespace declaration counts by `{element} xmlns:prefix=uri`.
    pub namespaces: Counter,
    /// Text of `w:t` elements, concatenated.
    pub text: String,
}

/// Reads a part with `quick-xml`, resolving namespaces and references.
pub fn profile(xml: &[u8]) -> Profile {
    let text = std::str::from_utf8(xml).expect("UTF-8 XML");
    let mut reader = NsReader::from_str(text);
    let mut profile = Profile::default();
    let mut stack: Vec<String> = Vec::new();
    let mut pending = String::new();
    loop {
        let (namespace, event) = reader.read_resolved_event().expect("well-formed XML");
        let namespace = namespace_uri(&namespace);
        match event {
            Event::Start(ref element) | Event::Empty(ref element) => {
                flush(&mut pending, &stack, &mut profile);
                let name = format!("{{{namespace}}}{}", lossy(element.local_name().as_ref()));
                let mut attributes = Vec::new();
                let mut declarations = Vec::new();
                for attribute in element.attributes() {
                    let attribute = attribute.expect("a well-formed attribute");
                    if let Some(binding) = attribute.key.as_namespace_binding() {
                        let prefix = match binding {
                            PrefixDeclaration::Default => String::new(),
                            PrefixDeclaration::Named(prefix) => lossy(prefix),
                        };
                        declarations.push(format!("xmlns:{prefix}={}", lossy(&attribute.value)));
                        continue;
                    }
                    let (resolved, local) = reader.resolver().resolve_attribute(attribute.key);
                    let value = attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .expect("an attribute value");
                    attributes.push(format!(
                        "{{{}}}{}={value}",
                        namespace_uri(&resolved),
                        lossy(local.as_ref())
                    ));
                }
                attributes.sort();
                *profile.elements.entry(name.clone()).or_default() += 1;
                for attribute in &attributes {
                    *profile
                        .attributes
                        .entry(format!("{name}@{attribute}"))
                        .or_default() += 1;
                }
                for declaration in &declarations {
                    *profile
                        .namespaces
                        .entry(format!("{name} {declaration}"))
                        .or_default() += 1;
                }
                profile
                    .events
                    .push(format!("<{name} {attributes:?} {declarations:?}"));
                if matches!(event, Event::Empty(_)) {
                    profile.events.push(format!("</{name}"));
                } else {
                    stack.push(name);
                }
            }
            Event::End(_) => {
                flush(&mut pending, &stack, &mut profile);
                let name = stack.pop().expect("a matching start tag");
                profile.events.push(format!("</{name}"));
            }
            Event::Text(text) => pending.push_str(&text.xml10_content()),
            Event::CData(data) => pending.push_str(&lossy(&data.into_inner())),
            Event::GeneralRef(reference) => {
                match reference.resolve_char_ref().expect("a valid reference") {
                    Some(character) => pending.push(character),
                    None => pending.push(match lossy(&reference).as_str() {
                        "amp" => '&',
                        "lt" => '<',
                        "gt" => '>',
                        "quot" => '"',
                        "apos" => '\'',
                        other => panic!("unknown entity {other}"),
                    }),
                }
            }
            Event::Comment(comment) => {
                flush(&mut pending, &stack, &mut profile);
                profile.events.push(format!("<!--{}", lossy(&comment)));
            }
            Event::PI(instruction) => {
                flush(&mut pending, &stack, &mut profile);
                profile.events.push(format!("<?{}", lossy(&instruction)));
            }
            Event::Decl(declaration) => {
                profile.events.push(format!("<?xml{}", lossy(&declaration)));
            }
            Event::DocType(_) => panic!("unexpected DTD"),
            Event::Eof => {
                flush(&mut pending, &stack, &mut profile);
                return profile;
            }
        }
    }
}

fn flush(pending: &mut String, stack: &[String], profile: &mut Profile) {
    if pending.is_empty() {
        return;
    }
    if stack
        .last()
        .is_some_and(|name| *name == format!("{{{W}}}t"))
    {
        profile.text.push_str(pending);
    }
    profile.events.push(format!("text {pending:?}"));
    pending.clear();
}

fn namespace_uri(result: &ResolveResult<'_>) -> String {
    match result {
        ResolveResult::Bound(namespace) => lossy(namespace.0),
        ResolveResult::Unbound => String::new(),
        ResolveResult::Unknown(prefix) => panic!("undeclared prefix {prefix}"),
    }
}

fn lossy(text: &str) -> String {
    text.to_owned()
}
