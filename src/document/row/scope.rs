//! The namespaces of a new row: those in scope where it is written, those its own `w:tr`
//! binds, and those a copied property declares on itself.
//!
//! A prefix the place binds keeps its binding inside the row, but `w`, which the row binds
//! to the document's WordprocessingML namespace; the default namespace counts as bound at
//! the place, to none where nothing declares it. A prefix the place does not bind is
//! pinned, for the whole row, by the first copied property that uses it bound outside the
//! template's cell, or for a row's properties outside them, to the namespace it found
//! there; the row declares its pins once on its `w:tr`, so they are held to the limit on
//! an element's attributes as they are made. A property that finds a prefix bound to
//! another namespace than the row binds declares it on its own start tag. A binding
//! declared inside the template's cell is never pinned, so that it cannot take the pin
//! from a binding that every other cell would then have to declare again.
//!
//! Every declaration a copy writes, on its `w:tr` but for `w` or on a property, counts
//! against the template row's own bytes, and the copy is refused past them: a new row is
//! then at most twice the bytes of its template and a few dozen bytes a cell, however its
//! cells declare and use namespaces. See ADR 0012.

use std::collections::HashMap;

use quick_xml::events::BytesStart;

use crate::xml::{MC, Namespaces, escape_attribute, escaped_attribute_len};

/// Why a copy of a row is refused.
pub(super) enum Refused {
    /// The row cannot be copied as it is written.
    Row(String),
    /// The new row would break a limit the document was opened with.
    Limits(String),
}

/// The bindings in scope where a new row is written.
pub(super) struct Place<'a> {
    /// Prefix and URI, each prefix once, and where each prefix is among them.
    bindings: &'a [(String, String)],
    index: HashMap<&'a str, usize>,
}

impl<'a> Place<'a> {
    /// The place whose bindings are `bindings`, prefix and URI, each prefix once.
    pub(super) fn new(bindings: &'a [(String, String)]) -> Self {
        let index = bindings
            .iter()
            .enumerate()
            .map(|(at, (prefix, _))| (prefix.as_str(), at))
            .collect();
        Self { bindings, index }
    }

    pub(super) fn bindings(&self) -> &'a [(String, String)] {
        self.bindings
    }

    fn get(&self, prefix: &str) -> Option<&'a str> {
        self.index
            .get(prefix)
            .map(|&at| self.bindings[at].1.as_str())
    }

    /// The namespace `prefix` means at the place: the one it is bound to, or none for the
    /// default namespace that nothing declares, which a prefix bound later must not take.
    fn means(&self, prefix: &str) -> Option<&'a str> {
        self.get(prefix).or(prefix.is_empty().then_some(""))
    }

    /// Whether `prefix` is declared at the place.
    pub(super) fn binds(&self, prefix: &str) -> bool {
        self.index.contains_key(prefix)
    }
}

/// The prefixes a new row binds on its `w:tr` for its copied properties, each to the
/// namespace the first property that used it found, and `w` to the document's
/// WordprocessingML namespace.
#[derive(Clone)]
pub(super) struct Pins {
    /// Prefix and URI, in the order they were pinned.
    order: Vec<(String, String)>,
    index: HashMap<String, usize>,
}

impl Pins {
    fn new(word: &str) -> Self {
        Self {
            order: vec![("w".to_owned(), word.to_owned())],
            index: HashMap::from([("w".to_owned(), 0)]),
        }
    }

    fn get(&self, prefix: &str) -> Option<&str> {
        self.index.get(prefix).map(|&at| self.order[at].1.as_str())
    }

    /// The declarations the row's `w:tr` takes: its pins but `w` where the place binds it
    /// so already.
    pub(super) fn declared<'a>(
        &'a self,
        place: &'a Place<'_>,
    ) -> impl Iterator<Item = (&'a str, &'a str)> {
        self.order
            .iter()
            .filter(|(prefix, uri)| place.means(prefix) != Some(uri))
            .map(|(prefix, uri)| (prefix.as_str(), uri.as_str()))
    }

    /// Whether the row pins `prefix`.
    pub(super) fn holds(&self, prefix: &str) -> bool {
        self.index.contains_key(prefix)
    }
}

/// What a new row's copy has decided about namespaces so far: what the row pins, and the
/// bytes of the declarations it writes, which the template row's own bytes bound.
#[derive(Clone)]
pub(super) struct Scope {
    /// The document's WordprocessingML namespace, which the row's own markup is in.
    pub(super) word: &'static str,
    pub(super) pins: Pins,
    /// The most attributes an element may carry, and how many pins the row may make for
    /// its `w:tr` to stay within them.
    attributes: usize,
    room: usize,
    written: usize,
    budget: usize,
}

impl Scope {
    /// The scope of a copy of a row of `bytes` bytes, written at `place` in a document
    /// whose WordprocessingML namespace is `word` and whose elements may carry at most
    /// `attributes` attributes.
    pub(super) fn new(
        word: &'static str,
        place: &Place<'_>,
        attributes: usize,
        bytes: usize,
    ) -> Self {
        let pins = Pins::new(word);
        let room = attributes + pins.order.len() - pins.declared(place).count();
        Self {
            word,
            pins,
            attributes,
            room,
            written: 0,
            budget: bytes,
        }
    }

    /// Whether a property that uses `prefix`, found bound to `uri` outside itself, declares
    /// it on its start tag, pinning the prefix when the place does not bind it and this is
    /// the first use from `outside` the template's cell.
    pub(super) fn declares(
        &mut self,
        place: &Place<'_>,
        prefix: &str,
        uri: &str,
        outside: bool,
    ) -> Result<bool, Refused> {
        match self.pins.get(prefix).or_else(|| place.means(prefix)) {
            Some(bound) => Ok(bound != uri),
            None if outside => {
                if self.pins.order.len() == self.room {
                    return Err(Refused::Limits(format!(
                        "the new row would declare more namespaces on its row element than \
                         the limit of {} attributes on an element",
                        self.attributes
                    )));
                }
                self.write(declaration_len(prefix, uri))?;
                self.pins
                    .index
                    .insert(prefix.to_owned(), self.pins.order.len());
                self.pins.order.push((prefix.to_owned(), uri.to_owned()));
                Ok(false)
            }
            None => Ok(true),
        }
    }

    /// Counts `bytes` of a declaration the copy writes, and refuses the copy once its
    /// declarations take more than the row's bytes.
    pub(super) fn write(&mut self, bytes: usize) -> Result<(), Refused> {
        self.written += bytes;
        if self.written > self.budget {
            return Err(Refused::Row(format!(
                "its copy would declare {} bytes of namespaces on its row and properties, more \
                 than the row's {} bytes",
                self.written, self.budget
            )));
        }
        Ok(())
    }
}

/// Appends a declaration of `prefix`, empty for the default namespace, bound to `uri`.
pub(super) fn write_declaration(prefix: &str, uri: &str, out: &mut String) {
    out.push_str(" xmlns");
    if !prefix.is_empty() {
        out.push(':');
        out.push_str(prefix);
    }
    out.push_str("=\"");
    escape_attribute(uri, out);
    out.push('"');
}

/// How many bytes [`write_declaration`] appends.
pub(super) fn declaration_len(prefix: &str, uri: &str) -> usize {
    let prefix = if prefix.is_empty() {
        0
    } else {
        1 + prefix.len()
    };
    " xmlns=\"\"".len() + prefix + escaped_attribute_len(uri)
}

/// The prefixes that the attribute named `key`, with `value`, names when it is one of
/// markup compatibility's: `mc:Ignorable` and `mc:MustUnderstand` list prefixes, and
/// `mc:ProcessContent`, `mc:PreserveElements` and `mc:PreserveAttributes` qualified names.
/// A reader resolves them where the attribute stands, so a copy binds them as it binds the
/// names of its elements.
pub(super) fn compatibility_prefixes<'v>(
    key: &str,
    value: &'v str,
    namespaces: &Namespaces,
) -> impl Iterator<Item = &'v str> {
    let qualified = match key.split_once(':') {
        Some((prefix, local)) if is_compatibility(prefix, namespaces) => match local {
            "Ignorable" | "MustUnderstand" => Some(false),
            "ProcessContent" | "PreserveElements" | "PreserveAttributes" => Some(true),
            _ => None,
        },
        _ => None,
    };
    value
        .split_ascii_whitespace()
        .filter(move |_| qualified.is_some())
        .filter_map(move |token| {
            if qualified == Some(true) {
                token.split_once(':').map(|(prefix, _)| prefix)
            } else {
                Some(token)
            }
        })
}

/// Whether `element` carries an attribute of markup compatibility, which tells a reader
/// how to read the namespaces of what it holds: a copy that leaves the element out would
/// change how its properties read.
pub(super) fn carries_compatibility(element: &BytesStart<'_>, namespaces: &Namespaces) -> bool {
    let mut attributes = element.attributes();
    attributes.with_checks(false);
    attributes.flatten().any(|attribute| {
        attribute
            .key
            .into_inner()
            .split_once(':')
            .is_some_and(|(prefix, _)| is_compatibility(prefix, namespaces))
    })
}

fn is_compatibility(prefix: &str, namespaces: &Namespaces) -> bool {
    prefix != "xmlns" && namespaces.binding(prefix).is_some_and(|(_, uri)| uri == MC)
}
