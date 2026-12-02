//! Which styles hide text: `w:vanish` in `styles.xml`, resolved through `w:basedOn`, and the
//! rule both readers of a paragraph apply to a run.

use std::collections::{HashMap, HashSet};
use std::io::BufRead;

use quick_xml::events::Event;

use crate::xml::{ScanError, Scanned, Scanner};

/// The styles of a document that decide whether text is hidden.
///
/// A run is hidden when it has `w:specVanish`, or else by the first of these that says
/// anything: its own `w:vanish`, its character style, its paragraph's style, its table's
/// style, the document defaults. `w:vanish` is a toggle property in OOXML; docxee reads it as
/// a plain switch, which is how Word writes it in practice.
#[derive(Debug, Default)]
pub(super) struct Hiding {
    /// Every paragraph style, with what it sets.
    paragraph_styles: HashMap<Box<str>, Option<bool>>,
    /// Character styles that set something.
    character_styles: HashMap<Box<str>, bool>,
    /// Every table style, with what it sets.
    table_styles: HashMap<Box<str>, Option<bool>>,
    default_paragraph_style: Option<Box<str>>,
    default_table_style: Option<Box<str>>,
    document_default: Option<bool>,
}

/// What a run's own properties say about hiding it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RunFormat {
    /// `w:vanish` on the run.
    direct: Option<bool>,
    /// `w:specVanish` on the run, which hides it whatever else says.
    special: bool,
    /// What the run's character style sets.
    style: Option<bool>,
}

impl RunFormat {
    /// Takes one child of a run's `w:rPr`, by local name and `w:val`.
    pub(super) fn apply(&mut self, local: &str, value: Option<&str>, hiding: &Hiding) {
        match local {
            "vanish" => self.direct = Some(value.is_none_or(on)),
            "specVanish" => self.special = value.is_none_or(on),
            "rStyle" => self.style = value.and_then(|id| hiding.character_style(id)),
            _ => {}
        }
    }
}

impl Hiding {
    /// Reads a styles part and returns what it says with the number of bytes read, byte
    /// order mark included.
    pub(super) fn read(
        mut input: impl BufRead,
        max_depth: usize,
    ) -> Result<(Self, u64), ScanError> {
        const BOM: &[u8] = b"\xef\xbb\xbf";
        let offset = if input.fill_buf().map_err(ScanError::Io)?.starts_with(BOM) {
            input.consume(BOM.len());
            BOM.len() as u64
        } else {
            0
        };
        let mut scanner = Scanner::new(input, max_depth);
        let mut styles: Vec<RawStyle> = Vec::new();
        let mut document_default = None;
        // Local names from the root down, for the WordprocessingML elements that matter.
        let mut path: Vec<Local> = Vec::new();
        loop {
            let Scanned {
                space,
                event,
                namespaces,
                ..
            } = scanner.next()?;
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
            let local = if space.word_uri().is_some() {
                Local::of(element.local_name().as_ref())
            } else {
                Local::Other
            };
            let value = |name: &str| namespaces.attribute(element, space, name);
            match (path.as_slice(), local) {
                ([Local::Styles], Local::Style) => styles.push(RawStyle {
                    kind: match value("type").as_deref() {
                        None | Some("paragraph") => Some(Kind::Paragraph),
                        Some("character") => Some(Kind::Character),
                        Some("table") => Some(Kind::Table),
                        Some(_) => None,
                    },
                    id: value("styleId").map(|id| id.into_owned().into()),
                    default: value("default").is_some_and(|value| on(&value)),
                    based_on: None,
                    vanish: None,
                    conditional_vanish: false,
                }),
                ([Local::Styles, Local::Style], Local::BasedOn) => {
                    if let Some(style) = styles.last_mut() {
                        style.based_on = value("val").map(|id| id.into_owned().into());
                    }
                }
                ([Local::Styles, Local::Style, Local::RPr], Local::Vanish) => {
                    if let Some(style) = styles.last_mut() {
                        style.vanish = Some(value("val").as_deref().is_none_or(on));
                    }
                }
                ([Local::Styles, Local::Style, Local::TblStylePr, Local::RPr], Local::Vanish) => {
                    if let Some(style) = styles.last_mut() {
                        style.conditional_vanish |= value("val").as_deref().is_none_or(on);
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
                ) => document_default = Some(value("val").as_deref().is_none_or(on)),
                _ => {}
            }
            if !empty {
                path.push(local);
            }
        }
        let length = offset + scanner.position();
        Ok((Self::resolve(styles, document_default), length))
    }

    /// Whether a run is hidden, given its own properties and what its paragraph's style and
    /// its table's style set.
    pub(super) fn hidden(
        &self,
        run: RunFormat,
        paragraph: Option<bool>,
        table: Option<bool>,
    ) -> bool {
        run.special
            || run
                .direct
                .or(run.style)
                .or(paragraph)
                .or(table)
                .or(self.document_default)
                .unwrap_or(false)
    }

    /// What a character style sets, through its `w:basedOn` chain.
    pub(super) fn character_style(&self, id: &str) -> Option<bool> {
        self.character_styles.get(id).copied()
    }

    /// What a paragraph style sets, through its `w:basedOn` chain. A paragraph without a
    /// style, or naming one that does not exist, has the default paragraph style.
    pub(super) fn paragraph_style(&self, id: Option<&str>) -> Option<bool> {
        Self::styled(
            &self.paragraph_styles,
            id,
            self.default_paragraph_style.as_deref(),
        )
    }

    /// What a table style sets, the same way as [`Hiding::paragraph_style`]. A table style
    /// that hides text in any of its conditional parts (first row, banded columns and so on)
    /// counts as hiding all of the table's text: docxee does not work out which cells those
    /// parts cover, and errs toward hiding.
    pub(super) fn table_style(&self, id: Option<&str>) -> Option<bool> {
        Self::styled(&self.table_styles, id, self.default_table_style.as_deref())
    }

    fn styled(
        styles: &HashMap<Box<str>, Option<bool>>,
        id: Option<&str>,
        default: Option<&str>,
    ) -> Option<bool> {
        match id.and_then(|id| styles.get(id)) {
            Some(set) => *set,
            None => default.and_then(|id| styles.get(id)).copied().flatten(),
        }
    }

    fn resolve(styles: Vec<RawStyle>, document_default: Option<bool>) -> Self {
        let mut hiding = Self {
            document_default,
            ..Self::default()
        };
        for kind in [Kind::Paragraph, Kind::Character, Kind::Table] {
            let resolved = resolve_chains(&styles, kind);
            let default = styles
                .iter()
                .find(|style| style.kind == Some(kind) && style.default)
                .and_then(|style| style.id.clone());
            match kind {
                Kind::Paragraph => {
                    hiding.paragraph_styles = resolved;
                    hiding.default_paragraph_style = default;
                }
                Kind::Character => {
                    hiding.character_styles = resolved
                        .into_iter()
                        .filter_map(|(id, set)| Some((id, set?)))
                        .collect();
                }
                Kind::Table => {
                    hiding.table_styles = resolved;
                    hiding.default_table_style = default;
                }
            }
        }
        hiding
    }
}

/// What every style of one kind sets, following `w:basedOn` to the nearest style that sets
/// something. Each style is resolved once and remembered, so a long chain costs its length,
/// not its length squared; a cycle sets nothing.
fn resolve_chains(styles: &[RawStyle], kind: Kind) -> HashMap<Box<str>, Option<bool>> {
    let by_id: HashMap<&str, &RawStyle> = styles
        .iter()
        .filter(|style| style.kind == Some(kind))
        .filter_map(|style| Some((style.id.as_deref()?, style)))
        .collect();
    let mut resolved: HashMap<&str, Option<bool>> = HashMap::with_capacity(by_id.len());
    for &start in by_id.keys() {
        let mut path = Vec::new();
        let mut seen = HashSet::new();
        let mut current = start;
        let set = loop {
            if let Some(set) = resolved.get(current) {
                break *set;
            }
            let Some(style) = by_id.get(current) else {
                break None;
            };
            if !seen.insert(current) {
                break None;
            }
            path.push(current);
            let own = if style.conditional_vanish {
                Some(true)
            } else {
                style.vanish
            };
            if own.is_some() {
                break own;
            }
            match style.based_on.as_deref() {
                Some(next) => current = next,
                None => break None,
            }
        };
        for id in path {
            resolved.insert(id, set);
        }
    }
    resolved
        .into_iter()
        .map(|(id, set)| (id.into(), set))
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Paragraph,
    Character,
    Table,
}

struct RawStyle {
    /// `None` for numbering styles and unknown types; a style without a type is a
    /// paragraph style.
    kind: Option<Kind>,
    id: Option<Box<str>>,
    default: bool,
    based_on: Option<Box<str>>,
    vanish: Option<bool>,
    /// A conditional part of a table style (`w:tblStylePr`) turns hiding on.
    conditional_vanish: bool,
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
    TblStylePr,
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
            "tblStylePr" => Self::TblStylePr,
            _ => Self::Other,
        }
    }
}

/// Whether an `ST_OnOff` value is on. Anything but the three spellings of off is on, so an
/// unexpected value errs toward hiding.
pub(super) fn on(value: &str) -> bool {
    !matches!(value, "0" | "false" | "off")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(styles: &str) -> Hiding {
        let xml = format!(
            r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:x">{styles}</w:styles>"#
        );
        Hiding::read(xml.as_bytes(), 32).expect("reads").0
    }

    const PLAIN: RunFormat = RunFormat {
        direct: None,
        special: false,
        style: None,
    };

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
    fn precedence_runs_from_the_run_to_the_document_defaults() {
        let hiding = read(concat!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish w:val="false"/></w:rPr></w:style>"#
        ));
        assert!(!hiding.hidden(PLAIN, hiding.paragraph_style(None), None));
        assert!(
            hiding.hidden(PLAIN, None, None),
            "the document default applies last"
        );
        let direct = RunFormat {
            direct: Some(true),
            style: Some(false),
            ..PLAIN
        };
        assert!(hiding.hidden(direct, Some(false), Some(false)));
        let styled = RunFormat {
            style: Some(false),
            ..PLAIN
        };
        assert!(!hiding.hidden(styled, Some(true), Some(true)));
        let special = RunFormat {
            direct: Some(false),
            special: true,
            ..PLAIN
        };
        assert!(
            hiding.hidden(special, None, None),
            "specVanish hides whatever else says"
        );
    }

    #[test]
    fn missing_type_and_unknown_style_ids_fall_back_as_word_does() {
        let hiding = read(concat!(
            r#"<w:style w:styleId="Untyped"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.paragraph_style(Some("Untyped")), Some(true));
        assert_eq!(
            hiding.paragraph_style(Some("Missing")),
            Some(true),
            "falls back to Normal"
        );
        assert_eq!(hiding.paragraph_style(None), Some(true));
    }

    #[test]
    fn table_styles_hide_through_their_own_and_their_conditional_properties() {
        let hiding = read(concat!(
            r#"<w:style w:type="table" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="table" w:styleId="HiddenHeader"><w:tblStylePr w:type="firstRow"><w:rPr><w:vanish/></w:rPr></w:tblStylePr></w:style>"#,
            r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"/>"#
        ));
        assert_eq!(hiding.table_style(Some("Hidden")), Some(true));
        assert_eq!(hiding.table_style(Some("HiddenHeader")), Some(true));
        assert_eq!(hiding.table_style(None), None);
    }

    #[test]
    fn only_attributes_in_the_wordprocessingml_namespace_count() {
        let hiding = read(concat!(
            r#"<w:style xmlns:type="urn:q" w:type="character" w:styleId="H"><w:rPr><w:vanish x:val="0"/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="J"><w:rPr><w:vanish xmlns:val="0"/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.character_style("H"), Some(true));
        assert_eq!(hiding.character_style("J"), Some(true));
    }
}
