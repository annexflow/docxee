//! A small XML part held whole, read for the children of its root: the relationships and
//! content types parts. An edit adds a child by splicing its markup before the root's end
//! tag, removes one by cutting out its bytes and changes an attribute by splicing its
//! value, so every other byte stays as it was.

use std::ops::Range;

use quick_xml::XmlVersion;
use quick_xml::events::{BytesStart, Event};

use crate::Limits;
use crate::xml::{Binding, ScanError, Scanned, Scanner, skip_byte_order_mark};

/// The root of an XML part, its children in its namespace, and where a new child goes.
pub(super) struct PartXml {
    /// Qualified name of the root, as written.
    root: String,
    pub(super) children: Vec<Child>,
    end: End,
}

/// A child element of the root, in the root's namespace.
pub(super) struct Child {
    pub(super) local: String,
    /// The bytes of the part the element takes, from its `<` to the end of its last tag.
    pub(super) range: Range<usize>,
    /// Unprefixed attributes: name, value as a parser reads it, and the bytes of the part
    /// where the value is written.
    attributes: Vec<(String, String, Range<usize>)>,
}

impl Child {
    /// The value of an unprefixed attribute.
    pub(super) fn attribute(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _, _)| key == name)
            .map(|(_, value, _)| value.as_str())
    }

    /// Where the value of an unprefixed attribute is written in the part.
    pub(super) fn value_range(&self, name: &str) -> Option<Range<usize>> {
        self.attributes
            .iter()
            .find(|(key, _, _)| key == name)
            .map(|(_, _, range)| range.clone())
    }
}

/// Where a new child of the root goes.
enum End {
    /// Before the root's end tag, which starts here.
    Tag(usize),
    /// The root is an empty-element tag whose `/>` starts here.
    Empty(usize),
}

impl PartXml {
    /// Reads `bytes` as XML whose root is `root` in the namespace `namespace`, refusing it
    /// as the scanner does under `limits`. The error says what is wrong.
    pub(super) fn read(
        bytes: &[u8],
        namespace: &str,
        root: &str,
        limits: &Limits,
    ) -> Result<Self, String> {
        let mut input = bytes;
        let offset = skip_byte_order_mark(&mut input).map_err(scan_message)? as usize;
        let mut scanner = Scanner::new(input, limits);
        let mut depth = 0usize;
        // The root's qualified name and the bindings it declares.
        let mut opened: Option<(String, Vec<Binding>)> = None;
        let mut children: Vec<Child> = Vec::new();
        let mut end = None;
        // The child whose start tag is open, and the one whose last tag was the last event,
        // whose range ends where the next event starts.
        let mut open_child = None;
        let mut closed_child: Option<usize> = None;
        loop {
            let start = offset + scanner.position() as usize;
            if let Some(index) = closed_child.take() {
                children[index].range.end = start;
            }
            let Scanned {
                event, declared, ..
            } = scanner.next().map_err(scan_message)?;
            match event {
                Event::Start(ref element) | Event::Empty(ref element) => {
                    let empty = matches!(event, Event::Empty(_));
                    if depth == 0 {
                        if opened.is_some() {
                            return Err("it has more than one root element".to_owned());
                        }
                        let name = element.name().as_ref().to_owned();
                        let (prefix, local) = split(&name);
                        if local != root || resolve(prefix, declared, &[]) != Some(namespace) {
                            return Err(format!("its root is not {root} in {namespace}"));
                        }
                        if empty {
                            // The tag's content runs from after its `<` to its `/>`.
                            let at = start + 1 + element.len();
                            if bytes.get(at..at + 2) != Some(b"/>") {
                                return Err("its root element cannot be located".to_owned());
                            }
                            end = Some(End::Empty(at));
                        }
                        opened = Some((name, declared.to_vec()));
                    } else if depth == 1
                        && let Some((_, root_bindings)) = &opened
                    {
                        let name = element.name();
                        let (prefix, local) = split(name.as_ref());
                        if resolve(prefix, declared, root_bindings) == Some(namespace) {
                            children.push(Child {
                                local: local.to_owned(),
                                range: start..start,
                                attributes: attributes(element, bytes, start)?,
                            });
                            let index = Some(children.len() - 1);
                            if empty {
                                closed_child = index;
                            } else {
                                open_child = index;
                            }
                        }
                    }
                    if !empty {
                        depth += 1;
                    }
                }
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(End::Tag(start));
                    } else if depth == 1 {
                        closed_child = open_child.take();
                    }
                }
                Event::Text(ref text) if depth == 0 && !text.trim_ascii().is_empty() => {
                    return Err("it has text outside the root element".to_owned());
                }
                Event::CData(_) | Event::GeneralRef(_) if depth == 0 => {
                    return Err("it has text outside the root element".to_owned());
                }
                Event::Eof => break,
                _ => {}
            }
        }
        match (opened, end) {
            (Some((root, _)), Some(end)) => Ok(Self {
                root,
                children,
                end,
            }),
            _ => Err("it has no root element".to_owned()),
        }
    }

    /// The qualified name of a child named `local`, with the root's prefix.
    pub(super) fn qualified(&self, local: &str) -> String {
        match self.root.split_once(':') {
            Some((prefix, _)) => format!("{prefix}:{local}"),
            None => local.to_owned(),
        }
    }

    /// `bytes`, the part this was read from, without the bytes of the children at `ranges`,
    /// which do not overlap.
    pub(super) fn without(bytes: &[u8], ranges: &[Range<usize>]) -> Vec<u8> {
        let mut ranges = ranges.to_vec();
        ranges.sort_by_key(|range| range.start);
        let mut out = Vec::with_capacity(bytes.len());
        let mut from = 0;
        for range in ranges {
            out.extend_from_slice(&bytes[from..range.start]);
            from = range.end;
        }
        out.extend_from_slice(&bytes[from..]);
        out
    }

    /// Adds `markup` after the last child of the root in `bytes`, the part this was read
    /// from as earlier additions left it, writing the root's end tag when it had none, and
    /// returns where the markup starts. The bytes after it move, the root's end tag and
    /// whatever follows it. The next addition goes after this one; `children` keeps only
    /// the children read.
    pub(super) fn append(&mut self, bytes: &mut Vec<u8>, markup: &str) -> usize {
        let at = match self.end {
            End::Tag(at) => {
                bytes.splice(at..at, markup.bytes());
                at
            }
            End::Empty(at) => {
                let closed = format!(">{markup}</{}>", self.root);
                bytes.splice(at..at + 2, closed.bytes());
                at + 1
            }
        };
        self.end = End::Tag(at + markup.len());
        at
    }

    /// What [`PartXml::read`] would refuse the part with under `limits` once `markup` is
    /// added to it, `namespace` being the root's. This read the part as it is, root and
    /// children included, so only the markup can make it refused: it is read alone inside
    /// a root of the same name, which declares the namespace with its one attribute.
    pub(super) fn refusal(&self, namespace: &str, markup: &str, limits: &Limits) -> Option<String> {
        let (declaration, local) = match self.root.split_once(':') {
            Some((prefix, local)) => (format!("xmlns:{prefix}"), local),
            None => ("xmlns".to_owned(), self.root.as_str()),
        };
        let part = format!(
            r#"<{root} {declaration}="{namespace}">{markup}</{root}>"#,
            root = self.root
        );
        Self::read(part.as_bytes(), namespace, local, limits).err()
    }

    /// How many bytes appending `markup` adds to the part.
    pub(super) fn growth(&self, markup: &str) -> usize {
        match self.end {
            End::Tag(_) => markup.len(),
            // `/>` becomes `>`, the markup, `</`, the root's name and `>`.
            End::Empty(_) => markup.len() + self.root.len() + 2,
        }
    }

    /// `bytes`, the part this was read from, with `markup` added after the last child of
    /// the root.
    #[cfg(test)]
    pub(super) fn appended(&self, bytes: &[u8], markup: &str) -> Vec<u8> {
        match self.end {
            End::Tag(at) => [&bytes[..at], markup.as_bytes(), &bytes[at..]].concat(),
            End::Empty(at) => [
                &bytes[..at],
                b">",
                markup.as_bytes(),
                b"</",
                self.root.as_bytes(),
                b">",
                &bytes[at + 2..],
            ]
            .concat(),
        }
    }
}

/// Prefix and local part of a qualified name; the prefix is empty when there is none.
fn split(name: &str) -> (&str, &str) {
    name.split_once(':').unwrap_or(("", name))
}

/// The namespace `prefix` names on an element that declares `own` inside a root that
/// declares `root`; the root itself has nothing around it.
fn resolve<'b>(prefix: &str, own: &'b [Binding], root: &'b [Binding]) -> Option<&'b str> {
    own.iter()
        .chain(root)
        .find(|binding| &*binding.prefix == prefix)
        .map(|binding| &*binding.uri)
        .filter(|uri| !uri.is_empty())
}

/// Unprefixed attributes of a child whose tag starts at `start` in `bytes`, with where
/// each value is written. The scanner has checked their syntax.
fn attributes(
    element: &BytesStart<'_>,
    bytes: &[u8],
    start: usize,
) -> Result<Vec<(String, String, Range<usize>)>, String> {
    // The tag's content starts after its `<`; a raw value is a slice of that content.
    let content = &**element;
    let base = content.as_ptr() as usize;
    let mut found = Vec::new();
    for attribute in element.attributes().with_checks(false) {
        let attribute = attribute.map_err(|error| error.to_string())?;
        let key = attribute.key.as_ref();
        if key.contains(':') || key == "xmlns" {
            continue;
        }
        let raw: &str = &attribute.value;
        let at = (raw.as_ptr() as usize)
            .checked_sub(base)
            .map(|offset| start + 1 + offset);
        let range = at
            .map(|at| at..at + raw.len())
            .filter(|range| bytes.get(range.clone()) == Some(raw.as_bytes()))
            .ok_or_else(|| format!("the value of attribute {key} cannot be located"))?;
        let value = attribute
            .normalized_value(XmlVersion::Implicit1_0)
            .map_err(|error| error.to_string())?;
        found.push((key.to_owned(), value.into_owned(), range));
    }
    Ok(found)
}

fn scan_message(error: ScanError) -> String {
    match error {
        ScanError::Xml(error) => error.to_string(),
        ScanError::Io(error) => error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMESPACE: &str = "urn:types";

    fn read(xml: &str) -> Result<PartXml, String> {
        PartXml::read(xml.as_bytes(), NAMESPACE, "Types", &Limits::default())
    }

    /// A child is spliced in before the end tag, with the root's prefix, and the rest of
    /// the part keeps its bytes: the declaration, comments, quoting and whitespace.
    #[test]
    fn a_child_is_added_without_touching_the_rest() {
        let xml = "\u{feff}<?xml version='1.0'?>\n<t:Types xmlns:t='urn:types'><!-- c --><t:Default Extension='png'/>\n</t:Types>\n";
        let part = read(xml).expect("reads");
        assert_eq!(part.children.len(), 1);
        assert_eq!(part.children[0].attribute("Extension"), Some("png"));
        let added = part.appended(
            xml.as_bytes(),
            &format!("<{}/>", part.qualified("Override")),
        );
        assert_eq!(
            String::from_utf8(added).expect("UTF-8"),
            xml.replace("\n</t:Types>", "\n<t:Override/></t:Types>")
        );

        let empty = r#"<Types xmlns="urn:types" />"#;
        let part = read(empty).expect("reads");
        assert_eq!(
            part.appended(empty.as_bytes(), "<Default/>"),
            br#"<Types xmlns="urn:types" ><Default/></Types>"#
        );

        // Appended in place, an empty root first gains its end tag, and the next child
        // goes after the one before; each time as `appended` writes it and `growth` says.
        let mut part = read(empty).expect("reads");
        let mut bytes = empty.as_bytes().to_vec();
        for markup in ["<Default/>", "<Override/>"] {
            let expected = part.appended(&bytes, markup);
            let grown = bytes.len() + part.growth(markup);
            part.append(&mut bytes, markup);
            assert_eq!(bytes, expected);
            assert_eq!(bytes.len(), grown);
        }
        assert_eq!(
            bytes,
            br#"<Types xmlns="urn:types" ><Default/><Override/></Types>"#
        );
    }

    /// Values are read as a parser reads them, and located where they are written so that
    /// one can be replaced in place.
    #[test]
    fn values_are_read_normalized_and_located_as_written() {
        let xml = r#"<Types xmlns="urn:types"><Override  PartName = "/a&amp;b.xml" x:k="1" xmlns:x="urn:x"/></Types>"#;
        let part = read(xml).expect("reads");
        let child = &part.children[0];
        assert_eq!(child.attribute("PartName"), Some("/a&b.xml"));
        assert_eq!(child.attribute("k"), None);
        let range = child.value_range("PartName").expect("located");
        assert_eq!(&xml[range], "/a&amp;b.xml");
    }

    /// Children in another namespace are not the part's children, and a root that is not
    /// the one asked for refuses the part, whatever its prefix says.
    #[test]
    fn names_count_by_namespace() {
        let xml = r#"<Types xmlns="urn:types" xmlns:o="urn:other"><o:Default/><Default xmlns="urn:other"/><Default/></Types>"#;
        assert_eq!(read(xml).expect("reads").children.len(), 1);
        for xml in [
            r#"<Types xmlns="urn:other"/>"#,
            r#"<t:Types xmlns:t="urn:other" xmlns="urn:types"/>"#,
            r#"<Other xmlns="urn:types"/>"#,
            r#"<Types xmlns="urn:types"/><Types xmlns="urn:types"/>"#,
            r#"<Types xmlns="urn:types"/>text"#,
            "",
        ] {
            assert!(read(xml).is_err(), "{xml}");
        }
    }
}
