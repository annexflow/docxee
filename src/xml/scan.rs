//! Streaming reader over a part: namespace resolution, the depth limit, refusal of DTDs and
//! checks of references and attributes, in one pass that builds no tree and reads its input
//! through a buffer, so a part never has to be in memory whole.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::io::{self, BufRead};

use quick_xml::events::attributes::Attributes;
use quick_xml::events::{BytesRef, BytesStart, Event};
use quick_xml::{Reader, XmlVersion};

use crate::{Limits, XmlError};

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
/// Namespace of the attributes that name a relationship (`r:id`, `r:embed`), transitional
/// conformance.
const OFFICE_RELATIONSHIPS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
/// Namespace of the attributes that name a relationship, strict conformance.
const OFFICE_RELATIONSHIPS_STRICT: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
/// The namespace the prefix `xml` is bound to by definition.
const XML: &str = "http://www.w3.org/XML/1998/namespace";

/// The namespace of an element, as far as this crate tells namespaces apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Space {
    WordTransitional,
    WordStrict,
    Compatibility,
    Relationships,
    /// The namespace of attributes that name a relationship, either conformance.
    OfficeRelationships,
    Other,
}

impl Space {
    fn of(uri: &str) -> Self {
        match uri {
            W_TRANSITIONAL => Self::WordTransitional,
            W_STRICT => Self::WordStrict,
            MC => Self::Compatibility,
            RELATIONSHIPS => Self::Relationships,
            OFFICE_RELATIONSHIPS | OFFICE_RELATIONSHIPS_STRICT => Self::OfficeRelationships,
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
/// Every element counts toward the depth and attribute limits, and a DTD, a declared
/// encoding other than UTF-8, invalid UTF-8, malformed attributes, an attribute repeated
/// under one prefix or under two bound to one namespace, undeclared prefixes and unknown
/// entities end the scan. These are the faults that would make a reader see something
/// other than what docxee sees. The scanner is not a validator: other malformations, such
/// as a character XML forbids, pass here and are caught when an edit parses the paragraph
/// as a tree, which refuses it with
/// [`EditError::MalformedBlock`](crate::EditError::MalformedBlock).
pub(crate) struct Scanner<R> {
    reader: Reader<R>,
    buf: Vec<u8>,
    depth: usize,
    max_depth: usize,
    max_attributes: usize,
    namespaces: Namespaces,
    /// The last event was an empty tag whose bindings leave scope before the next event.
    leave_pending: bool,
    /// The largest `<n>` of a value `rId<n>` of an attribute that names a relationship.
    relationship_ids: u64,
    /// The largest number of a `w:id` attribute.
    word_ids: u64,
}

impl<R: BufRead> Scanner<R> {
    /// A scanner over `input`, after [`skip_byte_order_mark`], within the depth and
    /// attribute limits of `limits`.
    pub(crate) fn new(input: R, limits: &Limits) -> Self {
        Self {
            reader: Reader::from_reader(input),
            buf: Vec::with_capacity(1024),
            depth: 0,
            max_depth: limits.max_xml_depth(),
            max_attributes: limits.max_attributes(),
            namespaces: Namespaces::default(),
            leave_pending: false,
            relationship_ids: 0,
            word_ids: 0,
        }
    }

    /// A scanner over one element cut out of a part, with `bindings` (prefix and URI) in
    /// scope around it as they were in the part.
    pub(crate) fn within(input: R, limits: &Limits, bindings: &[(String, String)]) -> Self {
        let mut scanner = Self::new(input, limits);
        for (prefix, uri) in bindings {
            scanner.namespaces.bind(Binding {
                prefix: prefix.as_str().into(),
                space: Space::of(uri),
                uri: uri.as_str().into(),
            });
        }
        scanner
    }

    /// The largest number `<n>` of an attribute value `rId<n>`, compared ignoring ASCII
    /// case, among the attributes that name a relationship in the elements scanned so far;
    /// zero when there is none. A new relationship takes a larger number, so that it never
    /// becomes the target of a reference that names no relationship.
    pub(crate) fn relationship_ids(&self) -> u64 {
        self.relationship_ids
    }

    /// The largest number that a `w:id` attribute, in either WordprocessingML namespace,
    /// holds in the elements scanned so far, read as a reader of an integer reads it: white
    /// space around it, a plus sign and leading zeros allowed; zero when there is none. A
    /// negative id, or one that is not a number, does not count, and one too large for
    /// `u64` counts as the largest there is. A new tracked change takes a larger id.
    pub(crate) fn word_ids(&self) -> u64 {
        self.word_ids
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
                let numbers;
                (space, numbers) = self
                    .namespaces
                    .check_element(element, self.max_attributes)?;
                self.relationship_ids = self.relationship_ids.max(numbers.relationship);
                self.word_ids = self.word_ids.max(numbers.word_id);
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
            // The bytes are read as UTF-8 whatever the declaration says, so a part that
            // declares another encoding would read differently here and in its reader.
            Event::Decl(declaration) => {
                if let Some(encoding) = declaration.encoding() {
                    let encoding = encoding.map_err(malformed)?;
                    if !matches!(encoding.to_ascii_lowercase().as_str(), "utf-8" | "utf8") {
                        return Err(XmlError::NotUtf8.into());
                    }
                }
            }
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

/// Namespace bindings in scope, found by prefix in constant time, with a small cache in
/// front for the few prefixes a document uses most.
#[derive(Default)]
pub(crate) struct Namespaces {
    /// Bindings in scope, innermost last.
    bindings: Vec<Binding>,
    /// Length of `bindings` outside each open element.
    frames: Vec<usize>,
    /// Positions in `bindings` of each prefix's declarations, innermost last.
    by_prefix: HashMap<Box<str>, Vec<usize>>,
    /// Prefixes resolved since `bindings` last changed, in order of first use, at most
    /// [`CACHED_PREFIXES`] of them: Word uses a handful of prefixes, so most lookups end
    /// here without hashing, and a document with thousands of prefixes cannot make the
    /// cache a linear search.
    cache: Vec<(Box<str>, Space)>,
}

/// How many prefixes [`Namespaces`] caches.
const CACHED_PREFIXES: usize = 8;

impl Namespaces {
    /// The value of the attribute of `element` whose local name is `local` and whose
    /// namespace is `space`. The prefix decides the namespace, never the local name alone:
    /// `x:val` with `x` bound elsewhere, or a declaration `xmlns:val`, is not `w:val`. The
    /// scanner refused an element that repeats an attribute, under one prefix or under two
    /// bound to one namespace, so repeats are not looked for again here: in a namespace of
    /// its own, such as WordprocessingML's, the attribute found is the only one. A `space`
    /// that stands for several namespaces, such as `Space::Other`, can match two, and the
    /// first is returned.
    pub(crate) fn attribute<'a>(
        &self,
        element: &'a BytesStart<'_>,
        space: Space,
        local: &str,
    ) -> Option<Cow<'a, str>> {
        unchecked_attributes(element)
            .flatten()
            .find_map(|attribute| {
                let (prefix, name) = attribute.key.into_inner().split_once(':')?;
                if name != local || prefix == "xmlns" || self.cached_space(prefix) != Some(space) {
                    return None;
                }
                Some(
                    attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .unwrap_or_default(),
                )
            })
    }

    /// The namespace a prefix is bound to in the current scope, from the cache when the
    /// prefix was resolved since the bindings last changed.
    fn cached_space(&self, prefix: &str) -> Option<Space> {
        match self.cache.iter().find(|(cached, _)| same(cached, prefix)) {
            Some((_, space)) => Some(*space),
            None => self.space_of_prefix(prefix),
        }
    }

    /// How many declarations are in scope, outer ones first: those an element declares
    /// come after the count taken before it.
    pub(crate) fn bound(&self) -> usize {
        self.bindings.len()
    }

    /// The URI a prefix is bound to in the current scope, and the position of its
    /// declaration among those in scope, compared with [`Namespaces::bound`].
    pub(crate) fn binding(&self, prefix: &str) -> Option<(usize, &str)> {
        let at = *self.by_prefix.get(prefix)?.last()?;
        Some((at, &self.bindings[at].uri))
    }

    /// The namespace a prefix is bound to in the current scope.
    fn space_of_prefix(&self, prefix: &str) -> Option<Space> {
        if prefix == "xml" {
            return Some(Space::Other);
        }
        let index = *self.by_prefix.get(prefix)?.last()?;
        Some(self.bindings[index].space)
    }

    fn bind(&mut self, binding: Binding) {
        self.by_prefix
            .entry(binding.prefix.clone())
            .or_default()
            .push(self.bindings.len());
        self.bindings.push(binding);
        self.cache.clear();
    }

    /// Opens an element's scope and returns where its own bindings will start.
    fn enter(&mut self) -> usize {
        self.frames.push(self.bindings.len());
        self.bindings.len()
    }

    fn leave(&mut self) {
        let Some(length) = self.frames.pop() else {
            return;
        };
        if length == self.bindings.len() {
            return;
        }
        for binding in self.bindings.drain(length..) {
            if let Some(positions) = self.by_prefix.get_mut(&binding.prefix) {
                positions.pop();
                if positions.is_empty() {
                    self.by_prefix.remove(&binding.prefix);
                }
            }
        }
        self.cache.clear();
    }

    /// Takes the element's namespace declarations, then checks every attribute: syntax,
    /// repetition, prefixes and references. Returns the element's namespace and the largest
    /// numbers its attributes hold: `<n>` of one that names a relationship `rId<n>`, and
    /// that of a `w:id`.
    fn check_element(
        &mut self,
        element: &BytesStart<'_>,
        max_attributes: usize,
    ) -> Result<(Space, Numbers), XmlError> {
        let mut keys = Keys::default();
        // Prefixed attributes whose value reads as `rId<n>`, and prefixed `id` attributes
        // whose value is a number, which are rare: their prefixes resolve once the
        // element's declarations are in scope.
        let mut numbered = Vec::new();
        let mut ids = Vec::new();
        for attribute in unchecked_attributes(element) {
            let attribute = attribute.map_err(malformed)?;
            let key = attribute.key.into_inner();
            if keys.count() == max_attributes {
                return Err(XmlError::TooManyAttributes {
                    limit: max_attributes,
                });
            }
            keys.insert(key)?;
            if let Some(prefix) = binding_prefix(key) {
                let uri = attribute
                    .normalized_value(XmlVersion::Implicit1_0)
                    .map_err(malformed)?;
                self.bind(Binding {
                    prefix: prefix.into(),
                    space: Space::of(&uri),
                    uri: uri.into(),
                });
            } else {
                let value = if attribute.value.contains('&') {
                    attribute
                        .normalized_value(XmlVersion::Implicit1_0)
                        .map_err(malformed)?
                } else {
                    Cow::Borrowed(&*attribute.value)
                };
                if let Some(number) = relationship_number(&value)
                    && key.contains(':')
                {
                    numbered.push((key, number));
                }
                if key.len() > 3
                    && key.ends_with(":id")
                    && let Some(number) = id_number(&value)
                {
                    ids.push((key, number));
                }
            }
        }
        // Prefixes resolve once the element's own declarations are in scope.
        let space = self.resolve(element.name().into_inner(), false)?;
        for key in keys.names() {
            if binding_prefix(key).is_none() {
                self.resolve(key, true)?;
            }
        }
        if keys.shared_local {
            self.check_expanded_names(&keys)?;
        }
        let mut numbers = Numbers::default();
        for (key, number) in numbered {
            if self.resolve(key, true)? == Space::OfficeRelationships {
                numbers.relationship = numbers.relationship.max(number);
            }
        }
        for (key, number) in ids {
            if self.resolve(key, true)?.word_uri().is_some() {
                numbers.word_id = numbers.word_id.max(number);
            }
        }
        Ok((space, numbers))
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
        let space = match self.space_of_prefix(prefix) {
            Some(space) => space,
            None if prefix.is_empty() => Space::Other,
            None => {
                return Err(XmlError::Malformed {
                    message: format!("undeclared namespace prefix {prefix:?}"),
                });
            }
        };
        if self.cache.len() < CACHED_PREFIXES {
            self.cache.push((prefix.into(), space));
        }
        Ok(space)
    }

    /// Refuses an element whose attributes, `keys`, include two with one namespace and
    /// local name under different prefixes, which Namespaces in XML forbids: readers differ
    /// on which value counts. The element's declarations are in scope and its prefixes
    /// resolve. Declarations are left out: they are in a namespace no prefix may be bound
    /// to.
    #[cold]
    #[inline(never)]
    fn check_expanded_names(&self, keys: &Keys<'_>) -> Result<(), XmlError> {
        // Local name and namespace first, so that the two names of one attribute meet; then
        // the position, so that the message names them in document order.
        let mut expanded: Vec<(&str, &str, usize, &str)> = Vec::with_capacity(keys.count());
        for (position, key) in keys.names().enumerate() {
            let Some((prefix, local)) = key.split_once(':') else {
                continue;
            };
            if prefix == "xmlns" {
                continue;
            }
            if let Some(uri) = self.uri_of_prefix(prefix) {
                expanded.push((local, uri, position, key));
            }
        }
        expanded.sort_unstable();
        for pair in expanded.windows(2) {
            let [(local, uri, _, first), (next_local, next_uri, _, second)] = *pair else {
                unreachable!("windows of two");
            };
            if local == next_local && uri == next_uri {
                return Err(XmlError::Malformed {
                    message: format!(
                        "attribute {first} is repeated as {second}: both prefixes are bound to {uri:?}"
                    ),
                });
            }
        }
        Ok(())
    }

    /// The URI a prefix is bound to in the current scope; `xml` is bound by definition.
    fn uri_of_prefix(&self, prefix: &str) -> Option<&str> {
        if prefix == "xml" {
            return Some(XML);
        }
        let index = *self.by_prefix.get(prefix)?.last()?;
        Some(&self.bindings[index].uri)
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
///
/// Two prefixed names that share a local name, such as `w:val` and `v:val`, may be one
/// attribute under two prefixes bound to one namespace. They are only noted here, since a
/// prefix may be declared on the element after the attribute that uses it:
/// [`Namespaces::check_expanded_names`] compares their namespaces once the element's
/// declarations are read. A name past the inline ones is noted whenever it has a prefix.
/// Such pairs are rare, so most elements pay only for comparing names from their ends.
#[derive(Default)]
struct Keys<'a> {
    inline: [&'a str; 16],
    count: usize,
    /// Names past the inline ones, and a set of all names once there are any.
    extra: Vec<&'a str>,
    set: Option<HashSet<&'a str>>,
    /// Whether two prefixed names may share a local name.
    shared_local: bool,
}

impl<'a> Keys<'a> {
    fn insert(&mut self, key: &'a str) -> Result<(), XmlError> {
        let repeated = if self.count < self.inline.len() {
            // Names that are equal, or share a local name, end alike: most pairs differ in
            // their last byte.
            let mut repeated = false;
            for seen in &self.inline[..self.count] {
                if seen.as_bytes().last() != key.as_bytes().last() {
                    continue;
                }
                match common_end(seen, key) {
                    End::Equal => {
                        repeated = true;
                        break;
                    }
                    End::Local => self.shared_local = true,
                    End::Other => {}
                }
            }
            self.inline[self.count] = key;
            self.count += 1;
            repeated
        } else {
            let set = self
                .set
                .get_or_insert_with(|| self.inline.iter().copied().collect());
            self.extra.push(key);
            self.shared_local |= key.contains(':');
            !set.insert(key)
        };
        if repeated {
            return Err(XmlError::Malformed {
                message: format!("attribute {key} is repeated"),
            });
        }
        Ok(())
    }

    fn count(&self) -> usize {
        self.count + self.extra.len()
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.inline[..self.count].iter().chain(&self.extra).copied()
    }
}

/// The largest numbers that attributes of one element hold, zero for none; see
/// [`Scanner::relationship_ids`] and [`Scanner::word_ids`].
#[derive(Default)]
struct Numbers {
    relationship: u64,
    word_id: u64,
}

/// The number an id attribute holds when a reader of an integer reads one from `value`:
/// decimal digits, with white space around them, a plus sign and leading zeros allowed;
/// `None` for anything else, a negative number included. One too large for `u64` reads as
/// `u64::MAX`.
#[inline]
fn id_number(value: &str) -> Option<u64> {
    let value = value.trim_ascii();
    decimal(value.strip_prefix('+').unwrap_or(value).as_bytes())
}

/// The number `<n>` of a relationship id `rId<n>`, its `rId` compared ignoring ASCII case;
/// one too large for `u64` reads as `u64::MAX`.
#[inline]
fn relationship_number(value: &str) -> Option<u64> {
    let bytes = value.as_bytes();
    if bytes.len() < 4 || !bytes[..3].eq_ignore_ascii_case(b"rid") {
        return None;
    }
    decimal(&bytes[3..])
}

/// The number that `digits` writes in decimal, `u64::MAX` when it is too large; `None`
/// when it is empty or holds anything but digits.
#[inline]
fn decimal(digits: &[u8]) -> Option<u64> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        digits
            .iter()
            .try_fold(0u64, |number, &digit| {
                number.checked_mul(10)?.checked_add(u64::from(digit - b'0'))
            })
            .unwrap_or(u64::MAX),
    )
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

/// What the bytes two names end with tell of them.
enum End {
    /// They are equal.
    Equal,
    /// The bytes they end with hold a colon, as two prefixed names with one local name do.
    Local,
    Other,
}

/// Compares two names from their ends, where names that are equal or share a local name
/// agree.
#[inline]
fn common_end(a: &str, b: &str) -> End {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut common = 0;
    let mut colon = false;
    while common < a.len() && common < b.len() {
        let byte = a[a.len() - 1 - common];
        if byte != b[b.len() - 1 - common] {
            break;
        }
        colon |= byte == b':';
        common += 1;
    }
    if common == a.len() && common == b.len() {
        End::Equal
    } else if colon {
        End::Local
    } else {
        End::Other
    }
}

/// String equality for the short names of prefixes and attributes, compared in place rather
/// than through a call to `memcmp`.
#[inline]
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| x == y)
}

/// Consumes a UTF-8 byte order mark at the start of `input` and returns its length. A
/// second mark is refused: the XML reader would drop it without counting it, and byte
/// offsets into the part would be off.
pub(crate) fn skip_byte_order_mark(input: &mut impl BufRead) -> Result<u64, ScanError> {
    const MARK: &[u8] = b"\xef\xbb\xbf";
    if !input.fill_buf().map_err(ScanError::Io)?.starts_with(MARK) {
        return Ok(0);
    }
    input.consume(MARK.len());
    if input.fill_buf().map_err(ScanError::Io)?.starts_with(MARK) {
        return Err(XmlError::Malformed {
            message: "the part starts with two byte order marks".to_owned(),
        }
        .into());
    }
    Ok(MARK.len() as u64)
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
        let limits = Limits::default().with_max_xml_depth(max_depth);
        let mut scanner = Scanner::new(text.as_bytes(), &limits);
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

    /// The largest `rId<n>` an attribute in the relationships namespace names, under any
    /// prefix, with a character reference or in another case; an id of another form or an
    /// attribute of another namespace does not count, and a number too large for `u64`
    /// counts as the largest there is.
    #[test]
    fn relationship_ids_are_read_from_relationship_attributes_only() {
        let largest = |text: &str| {
            let mut scanner = Scanner::new(text.as_bytes(), &Limits::default());
            loop {
                if matches!(scanner.next().expect("scans").event, Event::Eof) {
                    return scanner.relationship_ids();
                }
            }
        };
        let r = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        assert_eq!(
            largest(&format!(
                "<a xmlns:r='{r}' xmlns:q='{r}' r:id='rId3'><b q:embed='RID7' c='rId90' r:x='rIdx'/>\
                 <b xmlns:z='urn:z' z:id='rId80'/></a>"
            )),
            7
        );
        assert_eq!(largest(&format!("<a xmlns:r='{r}' r:id='&#114;Id5'/>")), 5);
        assert_eq!(
            largest(&format!(
                "<a xmlns:r='{r}' r:id='rId99999999999999999999'/>"
            )),
            u64::MAX
        );
        assert_eq!(largest("<a id='rId4'/>"), 0);
    }

    /// The largest number a `w:id` holds, in either WordprocessingML namespace and under
    /// any prefix, read as a reader of an integer reads it; an id that is negative or not
    /// a number, an `id` of another namespace or without a prefix does not count, and a
    /// number too large for `u64` counts as the largest there is.
    #[test]
    fn word_ids_are_read_from_word_id_attributes_only() {
        let largest = |text: &str| {
            let mut scanner = Scanner::new(text.as_bytes(), &Limits::default());
            loop {
                if matches!(scanner.next().expect("scans").event, Event::Eof) {
                    return scanner.word_ids();
                }
            }
        };
        let r = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        assert_eq!(
            largest(&format!(
                "<w:a xmlns:w='{W_TRANSITIONAL}' xmlns:v='{W_TRANSITIONAL}' xmlns:r='{r}' \
                 w:id='3'><w:b v:id=' +0012 '/><w:b w:id='-40' r:id='50' id='60' w:x='70'/>\
                 <w:b w:id='8x'/><w:b w:id='&#49;3'/></w:a>"
            )),
            13
        );
        assert_eq!(largest(&format!("<s:a xmlns:s='{W_STRICT}' s:id='9'/>")), 9);
        assert_eq!(
            largest(&format!(
                "<w:a xmlns:w='{W_TRANSITIONAL}' w:id='99999999999999999999'/>"
            )),
            u64::MAX
        );
        assert_eq!(largest("<a xmlns:z='urn:z' z:id='4'/>"), 0);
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

    /// Namespaces in XML names an attribute by its namespace and local name, so two prefixes
    /// bound to one namespace repeat it: declared around the element, on it after the
    /// attributes, in the scope an edit reads a block in, or `xml` and a second prefix for
    /// its namespace, among the first sixteen names or past them. The message names both.
    /// One local name in two namespaces, or in a namespace and in none, is two attributes.
    #[test]
    fn an_attribute_repeated_under_another_prefix_is_refused() {
        let filler: String = (0..20).map(|index| format!(" k{index}=''")).collect();
        let repeated = [
            (
                "<a xmlns:p='urn:z' xmlns:q='urn:z' p:x='1' q:x='2'/>".to_owned(),
                "attribute p:x is repeated as q:x",
            ),
            (
                "<a p:x='1' q:x='2' xmlns:q='urn:z' xmlns:p='urn:z'/>".to_owned(),
                "attribute p:x is repeated as q:x",
            ),
            (
                "<a xmlns:p='urn:z'><b xmlns:q='urn:z' q:x='1' p:x='2'/></a>".to_owned(),
                "attribute q:x is repeated as p:x",
            ),
            (
                "<a xmlns:p='http://www.w3.org/XML/1998/namespace' xml:space='preserve' p:space=''/>"
                    .to_owned(),
                "attribute xml:space is repeated as p:space",
            ),
            (
                format!("<a xmlns:p='urn:z' xmlns:q='urn:z' p:x='1'{filler} q:x='2'/>"),
                "attribute p:x is repeated as q:x",
            ),
            (
                format!("<a xmlns:p='urn:z' xmlns:q='urn:z'{filler} p:x='1' q:x='2'/>"),
                "attribute p:x is repeated as q:x",
            ),
        ];
        for (text, expected) in &repeated {
            match scan(text, 8) {
                Err(XmlError::Malformed { message }) => {
                    assert!(message.starts_with(expected), "{text}: {message}");
                }
                other => panic!("{text}: {other:?}"),
            }
        }
        let many: String = (0..40)
            .map(|index| format!(" xmlns:p{index}='urn:{index}' p{index}:x=''"))
            .collect();
        for text in [
            "<a xmlns:p='urn:y' xmlns:q='urn:z' p:x='1' q:x='2'/>".to_owned(),
            "<a xmlns:p='urn:z' x='1' p:x='2'/>".to_owned(),
            "<a xmlns:x='urn:z' xmlns:p='urn:z' p:x='1'/>".to_owned(),
            format!("<a{many}/>"),
        ] {
            assert_eq!(scan(&text, 8), Ok(()), "{text}");
        }

        let bindings = ["p", "q"].map(|prefix| (prefix.to_owned(), "urn:z".to_owned()));
        let mut scanner =
            Scanner::within(&b"<b p:x='1' q:x='2'/>"[..], &Limits::default(), &bindings);
        assert!(
            matches!(
                scanner.next(),
                Err(ScanError::Xml(XmlError::Malformed { .. }))
            ),
            "inherited bindings"
        );
    }

    #[test]
    fn invalid_utf8_is_reported_as_such() {
        let mut scanner = Scanner::new(&b"<a>\xff</a>"[..], &Limits::default());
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
        let mut scanner = Scanner::new(text.as_bytes(), &Limits::default());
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
