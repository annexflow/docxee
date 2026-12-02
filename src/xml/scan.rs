//! Streaming reader over a part: namespace resolution, the depth limit, refusal of DTDs and
//! checks of references and attributes, in one pass that builds no tree and reads its input
//! through a buffer, so a part never has to be in memory whole.

use std::borrow::Cow;
use std::collections::HashSet;
use std::io::{self, BufRead};

use quick_xml::events::attributes::Attributes;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::XmlError;

/// WordprocessingML main namespace, transitional conformance.
pub(crate) const W_TRANSITIONAL: &str =
    "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
/// WordprocessingML main namespace, strict conformance.
pub(crate) const W_STRICT: &str = "http://purl.oclc.org/ooxml/wordprocessingml/main";
/// Markup compatibility namespace (`mc:AlternateContent`).
pub(crate) const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
/// Namespace of relationship parts.
pub(crate) const RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/package/2006/relationships";

/// The namespace of an element, as far as this crate tells namespaces apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    WordTransitional,
    WordStrict,
    Compatibility,
    Relationships,
    Other,
}

impl Space {
    fn of(uri: &str) -> Self {
        match uri {
            W_TRANSITIONAL => Self::WordTransitional,
            W_STRICT => Self::WordStrict,
            MC => Self::Compatibility,
            RELATIONSHIPS => Self::Relationships,
            _ => Self::Other,
        }
    }

    /// The URI of a WordprocessingML namespace.
    pub(crate) fn word_uri(self) -> Option<&'static str> {
        match self {
            Self::WordTransitional => Some(W_TRANSITIONAL),
            Self::WordStrict => Some(W_STRICT),
            _ => None,
        }
    }
}

/// A namespace binding: prefix (empty for the default namespace) and URI.
#[derive(Debug, Clone)]
pub(crate) struct Binding {
    pub(crate) prefix: Box<str>,
    pub(crate) uri: Box<str>,
    space: Space,
}

/// One event, with the namespace of the element for start and empty tags and the bindings
/// the element declares.
pub(crate) struct Scanned<'s> {
    pub(crate) space: Space,
    pub(crate) event: Event<'s>,
    pub(crate) declared: &'s [Binding],
    /// Bindings in scope for the event, to resolve the attributes of a tag.
    pub(crate) namespaces: &'s Namespaces,
}

/// Why a scan stopped.
#[derive(Debug)]
pub(crate) enum ScanError {
    /// The XML is refused.
    Xml(XmlError),
    /// The input failed, for example a decompressor reporting a bad checksum.
    Io(io::Error),
}

impl From<XmlError> for ScanError {
    fn from(error: XmlError) -> Self {
        Self::Xml(error)
    }
}

/// Events of a part with the namespace of each element.
///
/// Every element counts toward the depth limit, a DTD ends the scan with
/// [`XmlError::Dtd`], and malformed attributes, undeclared prefixes, unknown entities and
/// invalid UTF-8 end it as well, so that a part the scanner accepts also parses as a tree.
pub(crate) struct Scanner<R> {
    reader: Reader<R>,
    buf: Vec<u8>,
    depth: usize,
    max_depth: usize,
    namespaces: Namespaces,
    /// The last event was an empty tag whose bindings leave scope before the next event.
    leave_pending: bool,
}

impl<R: BufRead> Scanner<R> {
    /// A scanner over `input`, which must not start with a byte order mark.
    pub(crate) fn new(input: R, max_depth: usize) -> Self {
        Self {
            reader: Reader::from_reader(input),
            buf: Vec::with_capacity(1024),
            depth: 0,
            max_depth,
            namespaces: Namespaces::default(),
            leave_pending: false,
        }
    }

    /// Bytes of input consumed so far: the offset just past the last event.
    pub(crate) fn position(&self) -> u64 {
        self.reader.buffer_position()
    }

    /// The next event.
    pub(crate) fn next(&mut self) -> Result<Scanned<'_>, ScanError> {
        if std::mem::take(&mut self.leave_pending) {
            self.namespaces.leave();
        }
        self.buf.clear();
        let event = self
            .reader
            .read_event_into(&mut self.buf)
            .map_err(scan_error)?;
        let mut space = Space::Other;
        let mut declared_from = None;
        match &event {
            Event::Start(element) | Event::Empty(element) => {
                let empty = matches!(event, Event::Empty(_));
                let depth = self.depth + 1;
                if depth > self.max_depth {
                    return Err(XmlError::TooDeep {
                        limit: self.max_depth,
                    }
                    .into());
                }
                if !empty {
                    self.depth = depth;
                }
                declared_from = Some(self.namespaces.enter());
                space = self.namespaces.check_element(element)?;
                self.leave_pending = empty;
            }
            Event::End(_) => {
                self.depth = self.depth.saturating_sub(1);
                self.namespaces.leave();
            }
            Event::GeneralRef(reference) => {
                reference_char(reference)?;
            }
            Event::DocType(_) => return Err(XmlError::Dtd.into()),
            Event::Eof if self.depth > 0 => {
                return Err(XmlError::Malformed {
                    message: "the part ends inside an element".to_owned(),
                }
                .into());
            }
            _ => {}
        }
        let declared = match declared_from {
            Some(from) => &self.namespaces.bindings[from..],
            None => &[],
        };
        Ok(Scanned {
            space,
            event,
            declared,
            namespaces: &self.namespaces,
        })
    }
}

/// Namespace bindings in scope, with a cache of the prefixes in use.
#[derive(Default)]
pub(crate) struct Namespaces {
    /// Bindings in scope, innermost last.
    bindings: Vec<Binding>,
    /// Length of `bindings` outside each open element.
    frames: Vec<usize>,
    /// Prefixes resolved since `bindings` last changed, in order of first use. Word uses a
    /// handful of prefixes against dozens of declarations, so a hit comes within a few
    /// comparisons.
    cache: Vec<(Box<str>, Space)>,
}

impl Namespaces {
    /// The value of the attribute of `element` whose local name is `local` and whose
    /// namespace is `space`. The prefix decides the namespace, never the local name alone:
    /// `x:val` with `x` bound elsewhere, or a declaration `xmlns:val`, is not `w:val`.
    pub(crate) fn attribute<'a>(
        &self,
        element: &'a BytesStart<'_>,
        space: Space,
        local: &str,
    ) -> Option<Cow<'a, str>> {
        element.attributes().flatten().find_map(|attribute| {
            let (prefix, name) = attribute.key.into_inner().split_once(':')?;
            if name != local || prefix == "xmlns" || self.space_of_prefix(prefix) != Some(space) {
                return None;
            }
            Some(
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .unwrap_or_default(),
            )
        })
    }

    /// The namespace a prefix is bound to in the current scope.
    fn space_of_prefix(&self, prefix: &str) -> Option<Space> {
        if prefix == "xml" {
            return Some(Space::Other);
        }
        self.bindings
            .iter()
            .rev()
            .find(|binding| same(&binding.prefix, prefix))
            .map(|binding| binding.space)
    }

    /// Opens an element's scope and returns where its own bindings will start.
    fn enter(&mut self) -> usize {
        self.frames.push(self.bindings.len());
        self.bindings.len()
    }

    fn leave(&mut self) {
        if let Some(length) = self.frames.pop()
            && length != self.bindings.len()
        {
            self.bindings.truncate(length);
            self.cache.clear();
        }
    }

    /// Takes the element's namespace declarations, then checks every attribute: syntax,
    /// repetition, prefixes and references. Returns the element's namespace.
    fn check_element(&mut self, element: &BytesStart<'_>) -> Result<Space, XmlError> {
        let mut keys = Keys::default();
        for attribute in unchecked_attributes(element) {
            let attribute = attribute.map_err(malformed)?;
            let key = attribute.key.into_inner();
            keys.insert(key)?;
            if let Some(prefix) = binding_prefix(key) {
                let uri = attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(malformed)?;
                self.bindings.push(Binding {
                    prefix: prefix.into(),
                    space: Space::of(&uri),
                    uri: uri.into(),
                });
                self.cache.clear();
            } else if attribute.value.contains('&') {
                attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(malformed)?;
            }
        }
        // Prefixes resolve once the element's own declarations are in scope.
        let space = self.resolve(element.name().into_inner(), false)?;
        for key in keys.names() {
            if binding_prefix(key).is_none() {
                self.resolve(key, true)?;
            }
        }
        Ok(space)
    }

    /// The namespace of a qualified name. An unprefixed attribute is in no namespace; an
    /// unprefixed element is in the default namespace, if one is declared.
    fn resolve(&mut self, name: &str, attribute: bool) -> Result<Space, XmlError> {
        let prefix = match name.split_once(':') {
            Some(("xml", _)) => return Ok(Space::Other),
            Some((prefix, _)) => prefix,
            None if attribute => return Ok(Space::Other),
            None => "",
        };
        if let Some((_, space)) = self.cache.iter().find(|(cached, _)| same(cached, prefix)) {
            return Ok(*space);
        }
        let space = match self
            .bindings
            .iter()
            .rev()
            .find(|binding| &*binding.prefix == prefix)
        {
            Some(binding) => binding.space,
            None if prefix.is_empty() => Space::Other,
            None => {
                return Err(XmlError::Malformed {
                    message: format!("undeclared namespace prefix {prefix:?}"),
                });
            }
        };
        self.cache.push((prefix.into(), space));
        Ok(space)
    }
}

/// Attributes of an element with their syntax checked but not their uniqueness, which
/// [`Keys`] checks without allocating.
fn unchecked_attributes<'a>(element: &'a BytesStart<'_>) -> Attributes<'a> {
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    attributes
}

/// Attribute names seen on one element. Word writes a handful per element, so names are
/// compared pairwise on the stack; past that, a set takes over.
#[derive(Default)]
struct Keys<'a> {
    inline: [&'a str; 16],
    count: usize,
    /// Names past the inline ones, and a set of all names once there are any.
    extra: Vec<&'a str>,
    set: Option<HashSet<&'a str>>,
}

impl<'a> Keys<'a> {
    fn insert(&mut self, key: &'a str) -> Result<(), XmlError> {
        let repeated = if self.count < self.inline.len() {
            let repeated = self.inline[..self.count].iter().any(|seen| same(seen, key));
            self.inline[self.count] = key;
            self.count += 1;
            repeated
        } else {
            let set = self
                .set
                .get_or_insert_with(|| self.inline.iter().copied().collect());
            self.extra.push(key);
            !set.insert(key)
        };
        if repeated {
            return Err(XmlError::Malformed {
                message: format!("attribute {key} is repeated"),
            });
        }
        Ok(())
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.inline[..self.count].iter().chain(&self.extra).copied()
    }
}

/// The prefix an attribute named `key` binds, if it is a namespace declaration: empty for
/// `xmlns`, `p` for `xmlns:p`.
fn binding_prefix(key: &str) -> Option<&str> {
    let rest = key.strip_prefix("xmlns")?;
    if rest.is_empty() {
        return Some("");
    }
    rest.strip_prefix(':')
}

/// String equality for the short names of prefixes and attributes, compared in place rather
/// than through a call to `memcmp`.
#[inline]
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| x == y)
}

/// The character a reference stands for: a character reference or one of the five
/// predefined entities. Any other entity is an error, as no DTD can declare it.
pub(crate) fn reference_char(reference: &BytesRef<'_>) -> Result<char, XmlError> {
    if let Some(character) = reference.resolve_char_ref().map_err(malformed)? {
        return Ok(character);
    }
    match &**reference {
        "amp" => Ok('&'),
        "lt" => Ok('<'),
        "gt" => Ok('>'),
        "quot" => Ok('"'),
        "apos" => Ok('\''),
        name => Err(XmlError::Malformed {
            message: format!("unknown entity &{name};"),
        }),
    }
}

fn scan_error(error: quick_xml::Error) -> ScanError {
    match error {
        quick_xml::Error::Io(error) => ScanError::Io(
            std::sync::Arc::try_unwrap(error)
                .unwrap_or_else(|shared| io::Error::new(shared.kind(), shared.to_string())),
        ),
        quick_xml::Error::Encoding(_) => ScanError::Xml(XmlError::NotUtf8),
        error => ScanError::Xml(malformed(error)),
    }
}

fn malformed(error: impl std::fmt::Display) -> XmlError {
    XmlError::Malformed {
        message: error.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scan(text: &str, max_depth: usize) -> Result<(), XmlError> {
        let mut scanner = Scanner::new(text.as_bytes(), max_depth);
        loop {
            match scanner.next() {
                Ok(Scanned {
                    event: Event::Eof, ..
                }) => return Ok(()),
                Ok(_) => {}
                Err(ScanError::Xml(error)) => return Err(error),
                Err(ScanError::Io(error)) => panic!("{error}"),
            }
        }
    }

    #[test]
    fn depth_at_the_limit_passes_and_one_more_level_fails() {
        let nested = |depth: usize| format!("{}{}", "<a>".repeat(depth), "</a>".repeat(depth));
        assert_eq!(scan(&nested(4), 4), Ok(()));
        assert_eq!(scan(&nested(5), 4), Err(XmlError::TooDeep { limit: 4 }));
        assert_eq!(
            scan("<a><a><a><a><a/></a></a></a></a>", 4),
            Err(XmlError::TooDeep { limit: 4 })
        );
    }

    #[test]
    fn doctype_is_refused_even_without_entities() {
        assert_eq!(scan("<!DOCTYPE a><a/>", 8), Err(XmlError::Dtd));
    }

    #[test]
    fn what_a_tree_parser_would_refuse_is_refused_here_too() {
        for text in [
            "<a>&nbsp;</a>",
            "<a b='1' b='2'/>",
            "<x:a/>",
            "<a x:b='1'/>",
            "<a c='&unknown;'/>",
            "<a><b></a>",
            "<a>",
            "<a xmlns:x='urn:x'/><x:b/>",
            "<a k1='' k2='' k3='' k4='' k5='' k6='' k7='' k8='' k9='' k10='' k11='' k12='' k13='' k14='' k15='' k16='' k17='' k3=''/>",
        ] {
            assert!(
                matches!(scan(text, 8), Err(XmlError::Malformed { .. })),
                "{text}"
            );
        }
    }

    #[test]
    fn invalid_utf8_is_reported_as_such() {
        let mut scanner = Scanner::new(&b"<a>\xff</a>"[..], 8);
        let error = loop {
            match scanner.next() {
                Ok(Scanned {
                    event: Event::Eof, ..
                }) => panic!("scanned to the end"),
                Ok(_) => {}
                Err(error) => break error,
            }
        };
        assert!(
            matches!(error, ScanError::Xml(XmlError::NotUtf8)),
            "{error:?}"
        );
    }

    #[test]
    fn prefixes_resolve_by_scope_and_a_declaration_applies_to_its_own_element() {
        let text = concat!(
            r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
            r#"<m:x xmlns:m="http://schemas.openxmlformats.org/markup-compatibility/2006"/>"#,
            r#"<w:body xmlns:w="urn:other"/></w:document>"#
        );
        let mut scanner = Scanner::new(text.as_bytes(), 8);
        let mut spaces = Vec::new();
        loop {
            let scanned = scanner.next().expect("scans");
            match scanned.event {
                Event::Eof => break,
                Event::Start(_) | Event::Empty(_) => {
                    spaces.push((scanned.space, scanned.declared.len()))
                }
                _ => {}
            }
        }
        assert_eq!(
            spaces,
            [
                (Space::WordTransitional, 1),
                (Space::Compatibility, 1),
                (Space::Other, 1),
            ]
        );
    }
}
