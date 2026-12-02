//! Which styles hide text: `w:vanish` in `styles.xml`, resolved through `w:basedOn`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::io::BufRead;

use quick_xml::events::{BytesStart, Event};

use crate::xml::{ScanError, Scanned, Scanner};

/// The styles of a document that decide whether text is hidden.
///
/// A run is hidden by the first of these that says anything: its own `w:vanish`, its
/// character style, its paragraph's style (or the default paragraph style), the document
/// defaults. `w:vanish` is a toggle property in OOXML; docxee reads it as a plain switch,
/// which is how Word writes it in practice.
#[derive(Debug, Default)]
pub(super) struct Hiding {
    paragraph_styles: HashMap<Box<str>, bool>,
    character_styles: HashMap<Box<str>, bool>,
    default_paragraph_style: Option<Box<str>>,
    document_default: Option<bool>,
}

impl Hiding {
    /// Reads a styles part.
    pub(super) fn read(input: impl BufRead, max_depth: usize) -> Result<Self, ScanError> {
        let mut scanner = Scanner::new(input, max_depth);
        let mut styles: Vec<RawStyle> = Vec::new();
        let mut document_default = None;
        // Path of WordprocessingML local names from the root, for the elements that matter.
        let mut path: Vec<Local> = Vec::new();
        loop {
            let Scanned { space, event, .. } = scanner.next()?;
            let (element, empty) = match &event {
                Event::Start(element) => (element, false),
                Event::Empty(element) => (element, true),
                Event::End(_) => {
                    path.pop();
                    continue;
                }
                Event::Eof => break,
                _ => continue,
            };
            let word = space.word_uri().is_some();
            let local = if word {
                Local::of(element.local_name().as_ref())
            } else {
                Local::Other
            };
            match (path.as_slice(), local) {
                ([Local::Styles], Local::Style) => styles.push(RawStyle::from(element)),
                ([Local::Styles, Local::Style], Local::BasedOn) => {
                    if let Some(style) = styles.last_mut() {
                        style.based_on = attribute(element, "val").map(Cow::into_owned);
                    }
                }
                ([Local::Styles, Local::Style, Local::RPr], Local::Vanish) => {
                    if let Some(style) = styles.last_mut() {
                        style.vanish = Some(on_off(element));
                    }
                }
                (
                    [
                        Local::Styles,
                        Local::DocDefaults,
                        Local::RPrDefault,
                        Local::RPr,
                    ],
                    Local::Vanish,
                ) => document_default = Some(on_off(element)),
                _ => {}
            }
            if !empty {
                path.push(local);
            }
        }
        Ok(Self::resolve(styles, document_default))
    }

    /// Whether text is hidden, given what the run sets directly, what its character style
    /// sets, and what its paragraph's style sets; `None` where nothing is set.
    pub(super) fn hidden(
        &self,
        direct: Option<bool>,
        character_style: Option<bool>,
        paragraph_style: Option<bool>,
    ) -> bool {
        direct
            .or(character_style)
            .or(paragraph_style)
            .or(self.document_default)
            .unwrap_or(false)
    }

    /// What a character style sets, through its `w:basedOn` chain.
    pub(super) fn character_style(&self, id: &str) -> Option<bool> {
        self.character_styles.get(id).copied()
    }

    /// What a paragraph style sets, through its `w:basedOn` chain; `None` for the id
    /// means the default paragraph style.
    pub(super) fn paragraph_style(&self, id: Option<&str>) -> Option<bool> {
        let id = id.or(self.default_paragraph_style.as_deref())?;
        self.paragraph_styles.get(id).copied()
    }

    fn resolve(styles: Vec<RawStyle>, document_default: Option<bool>) -> Self {
        let by_id: HashMap<(Kind, &str), &RawStyle> = styles
            .iter()
            .filter_map(|style| Some(((style.kind?, style.id.as_deref()?), style)))
            .collect();
        let effective = |style: &RawStyle, kind: Kind| -> Option<bool> {
            let mut current = style;
            // A chain longer than the number of styles has a cycle.
            for _ in 0..=styles.len() {
                if current.vanish.is_some() {
                    return current.vanish;
                }
                current = by_id.get(&(kind, current.based_on.as_deref()?))?;
            }
            None
        };
        let mut hiding = Self {
            document_default,
            ..Self::default()
        };
        for style in &styles {
            let (Some(kind), Some(id)) = (style.kind, style.id.as_deref()) else {
                continue;
            };
            if kind == Kind::Paragraph && style.default && hiding.default_paragraph_style.is_none()
            {
                hiding.default_paragraph_style = Some(id.into());
            }
            if let Some(vanish) = effective(style, kind) {
                let map = match kind {
                    Kind::Paragraph => &mut hiding.paragraph_styles,
                    Kind::Character => &mut hiding.character_styles,
                };
                map.insert(id.into(), vanish);
            }
        }
        hiding
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Paragraph,
    Character,
}

struct RawStyle {
    kind: Option<Kind>,
    id: Option<String>,
    default: bool,
    based_on: Option<String>,
    vanish: Option<bool>,
}

impl From<&BytesStart<'_>> for RawStyle {
    fn from(element: &BytesStart<'_>) -> Self {
        Self {
            kind: match attribute(element, "type").as_deref() {
                Some("paragraph") => Some(Kind::Paragraph),
                Some("character") => Some(Kind::Character),
                _ => None,
            },
            id: attribute(element, "styleId").map(Cow::into_owned),
            default: attribute(element, "default").is_some_and(|value| on(&value)),
            based_on: None,
            vanish: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Local {
    Styles,
    Style,
    BasedOn,
    RPr,
    Vanish,
    DocDefaults,
    RPrDefault,
    Other,
}

impl Local {
    fn of(local: &str) -> Self {
        match local {
            "styles" => Self::Styles,
            "style" => Self::Style,
            "basedOn" => Self::BasedOn,
            "rPr" => Self::RPr,
            "vanish" => Self::Vanish,
            "docDefaults" => Self::DocDefaults,
            "rPrDefault" => Self::RPrDefault,
            _ => Self::Other,
        }
    }
}

/// The value of an attribute by local name. WordprocessingML puts its attributes in its own
/// namespace, which the scanner has already checked is declared.
pub(super) fn attribute<'a>(element: &'a BytesStart<'_>, local: &str) -> Option<Cow<'a, str>> {
    element.attributes().flatten().find_map(|attribute| {
        let key = attribute.key.into_inner();
        let name = key.rsplit_once(':').map_or(key, |(_, name)| name);
        (name == local).then(|| {
            attribute
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .unwrap_or_default()
        })
    })
}

/// The state an on-off element such as `w:vanish` sets: on unless `w:val` turns it off.
pub(super) fn on_off(element: &BytesStart<'_>) -> bool {
    attribute(element, "val").is_none_or(|value| on(&value))
}

/// Whether an `ST_OnOff` value is on.
pub(super) fn on(value: &str) -> bool {
    !matches!(value, "0" | "false" | "off")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(styles: &str) -> Hiding {
        let xml = format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">{styles}</w:styles>"#
        );
        Hiding::read(xml.as_bytes(), 32).expect("reads")
    }

    #[test]
    fn styles_inherit_vanish_through_based_on_and_cycles_end() {
        let hiding = read(concat!(
            r#"<w:style w:type="character" w:styleId="Secret"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="SecretChild"><w:basedOn w:val="Secret"/></w:style>"#,
            r#"<w:style w:type="character" w:styleId="Shown"><w:basedOn w:val="Secret"/><w:rPr><w:vanish w:val="0"/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="A"><w:basedOn w:val="B"/></w:style>"#,
            r#"<w:style w:type="character" w:styleId="B"><w:basedOn w:val="A"/></w:style>"#,
            r#"<w:style w:type="paragraph" w:styleId="Secret"><w:rPr><w:b/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.character_style("Secret"), Some(true));
        assert_eq!(hiding.character_style("SecretChild"), Some(true));
        assert_eq!(hiding.character_style("Shown"), Some(false));
        assert_eq!(hiding.character_style("A"), None);
        assert_eq!(
            hiding.paragraph_style(Some("Secret")),
            None,
            "types do not mix"
        );
    }

    #[test]
    fn direct_formatting_wins_then_character_then_paragraph_then_defaults() {
        let hiding = read(concat!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish w:val="false"/></w:rPr></w:style>"#
        ));
        assert!(!hiding.hidden(None, None, hiding.paragraph_style(None)));
        assert!(hiding.hidden(None, None, hiding.paragraph_style(Some("Missing"))));
        assert!(hiding.hidden(Some(true), Some(false), Some(false)));
        assert!(!hiding.hidden(None, Some(false), Some(true)));
    }
}
