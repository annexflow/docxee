//! Word's built-in paragraph styles: their names, and the definitions docxee writes when a
//! document lacks one.
//!
//! A built-in style is known by its name (`w:name`), which Word does not translate; its id
//! (`w:styleId`) differs between documents and languages (`Heading1`, `Überschrift1`). The
//! definitions are docxee's own, written from the WordprocessingML schema: plain, and never
//! hiding text.

use crate::xml::{Space, escape_attribute};

/// One of Word's built-in paragraph styles, which
/// [`Document::set_paragraph_style`](crate::Document::set_paragraph_style) sets on a block.
///
/// The style is found in the document by its built-in [name](ParagraphStyle::name), never by
/// its id, since ids are translated in documents made in other languages. A document that
/// lacks the style gets a plain definition of it.
///
/// ```
/// use docxee::ParagraphStyle;
/// let heading = ParagraphStyle::heading(2).expect("levels run from 1 to 9");
/// assert_eq!(heading.name(), "heading 2");
/// assert!(matches!(heading, ParagraphStyle::Heading { level: 2, .. }));
/// assert_eq!(ParagraphStyle::heading(10), None);
/// assert_eq!(ParagraphStyle::ListParagraph.name(), "List Paragraph");
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum ParagraphStyle {
    /// `Normal`, the style of body text, on which the others are based.
    Normal,
    /// `Title`, the title of the document.
    Title,
    /// `Subtitle`, the line under the title.
    Subtitle,
    /// `heading 1` to `heading 9`, made with [`ParagraphStyle::heading`]. The level is also
    /// the outline level, which Word's navigation pane and tables of contents follow.
    #[non_exhaustive]
    Heading {
        /// The level, from 1 to 9.
        level: u8,
    },
    /// `Quote`, a quotation set off from the text.
    Quote,
    /// `Intense Quote`, a quotation set off more strongly.
    IntenseQuote,
    /// `List Paragraph`, an indented paragraph of a list.
    ListParagraph,
    /// `List Bullet`, an item of a bulleted list. A definition docxee adds indents the
    /// paragraph but adds no bullet: bullets come from a numbering definition.
    ListBullet,
    /// `List Number`, an item of a numbered list. As with [`ParagraphStyle::ListBullet`], a
    /// definition docxee adds brings no numbers of its own.
    ListNumber,
    /// `caption`, the caption of a table or figure.
    Caption,
    /// `No Spacing`, body text without space after the paragraph.
    NoSpacing,
}

/// The styles of the catalogue but the headings, which [`ParagraphStyle::from_name`] looks
/// through before [`HEADING_NAMES`].
const NAMED: [ParagraphStyle; 10] = [
    ParagraphStyle::Normal,
    ParagraphStyle::Title,
    ParagraphStyle::Subtitle,
    ParagraphStyle::Quote,
    ParagraphStyle::IntenseQuote,
    ParagraphStyle::ListParagraph,
    ParagraphStyle::ListBullet,
    ParagraphStyle::ListNumber,
    ParagraphStyle::Caption,
    ParagraphStyle::NoSpacing,
];

/// Names of `heading 1` to `heading 9`.
const HEADING_NAMES: [&str; 9] = [
    "heading 1",
    "heading 2",
    "heading 3",
    "heading 4",
    "heading 5",
    "heading 6",
    "heading 7",
    "heading 8",
    "heading 9",
];

/// Ids Word gives `heading 1` to `heading 9` in an English document.
const HEADING_IDS: [&str; 9] = [
    "Heading1", "Heading2", "Heading3", "Heading4", "Heading5", "Heading6", "Heading7", "Heading8",
    "Heading9",
];

/// Space before and after a heading, in twentieths of a point, and its font size, in half
/// points, by level: sizes shrink with depth and never grow.
const HEADING_FORMATS: [(u16, u16, u16); 9] = [
    (360, 120, 32),
    (240, 120, 28),
    (200, 80, 26),
    (200, 80, 24),
    (200, 80, 22),
    (200, 80, 22),
    (200, 80, 20),
    (200, 80, 20),
    (200, 80, 20),
];

impl ParagraphStyle {
    /// `heading 1` to `heading 9`, or `None` for a level outside 1 to 9.
    pub fn heading(level: u8) -> Option<Self> {
        (1..=9).contains(&level).then_some(Self::Heading { level })
    }

    /// The style whose built-in [name](ParagraphStyle::name) is `name`, ignoring ASCII
    /// case, or `None` when no style of the catalogue has it. Spaces around the name and
    /// aliases after a comma (`heading 1,H1`) are part of it, as they are when
    /// [`Document::set_paragraph_style`](crate::Document::set_paragraph_style) looks for
    /// the style, so such a name is none of these.
    ///
    /// A name read from a document, such as [`BlockStyle::name`](crate::BlockStyle::name),
    /// or written by a language model, becomes the style to set:
    ///
    /// ```
    /// use docxee::ParagraphStyle;
    /// assert_eq!(ParagraphStyle::from_name("Heading 2"), ParagraphStyle::heading(2));
    /// assert_eq!(ParagraphStyle::from_name("list paragraph"), Some(ParagraphStyle::ListParagraph));
    /// assert_eq!(ParagraphStyle::from_name("Body Text"), None);
    /// ```
    pub fn from_name(name: &str) -> Option<Self> {
        if let Some(style) = NAMED
            .into_iter()
            .find(|style| style.name().eq_ignore_ascii_case(name))
        {
            return Some(style);
        }
        let index = HEADING_NAMES
            .iter()
            .position(|heading| heading.eq_ignore_ascii_case(name))?;
        let level = u8::try_from(index + 1).expect("there are nine heading levels");
        Self::heading(level)
    }

    /// The style's built-in name, as Word writes it in `w:name`: `Normal`, `Title`,
    /// `heading 1`, `List Paragraph`, `caption`. A document's style of this name, ignoring
    /// ASCII case, is the style.
    pub fn name(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Title => "Title",
            Self::Subtitle => "Subtitle",
            Self::Heading { level } => HEADING_NAMES[heading_index(level)],
            Self::Quote => "Quote",
            Self::IntenseQuote => "Intense Quote",
            Self::ListParagraph => "List Paragraph",
            Self::ListBullet => "List Bullet",
            Self::ListNumber => "List Number",
            Self::Caption => "caption",
            Self::NoSpacing => "No Spacing",
        }
    }

    /// The id Word gives the style in an English document, which a definition docxee adds
    /// takes unless the document has a style of that id already.
    pub(crate) fn usual_id(self) -> &'static str {
        match self {
            Self::Normal => "Normal",
            Self::Title => "Title",
            Self::Subtitle => "Subtitle",
            Self::Heading { level } => HEADING_IDS[heading_index(level)],
            Self::Quote => "Quote",
            Self::IntenseQuote => "IntenseQuote",
            Self::ListParagraph => "ListParagraph",
            Self::ListBullet => "ListBullet",
            Self::ListNumber => "ListNumber",
            Self::Caption => "Caption",
            Self::NoSpacing => "NoSpacing",
        }
    }

    /// The `w:style` element that defines the style under `id`, written with the prefix
    /// `w` in the WordprocessingML namespace `word`, transitional or strict.
    ///
    /// Every style but `Normal` is based on `normal`, the id of the document's `Normal`
    /// style, and a title, heading, quote or caption is followed by it; without one, both
    /// are left out. When `declare` is set, the element declares `w` itself, for a part
    /// where `w` is not bound to `word`. The definition sets no `w:default`, so the
    /// document's default paragraph style stays what it was, and never hides text.
    pub(crate) fn definition(
        self,
        id: &str,
        normal: Option<&str>,
        word: Space,
        declare: bool,
    ) -> String {
        let mut out = String::with_capacity(512);
        out.push_str("<w:style");
        if declare {
            out.push_str(r#" xmlns:w=""#);
            let uri = word
                .word_uri()
                .expect("a definition is written in a WordprocessingML namespace");
            escape_attribute(uri, &mut out);
            out.push('"');
        }
        out.push_str(r#" w:type="paragraph" w:styleId=""#);
        escape_attribute(id, &mut out);
        out.push_str(r#""><w:name w:val=""#);
        out.push_str(self.name());
        out.push_str(r#""/>"#);
        if self != Self::Normal
            && let Some(normal) = normal
        {
            value_element(&mut out, "basedOn", normal);
            if self.followed_by_normal() {
                value_element(&mut out, "next", normal);
            }
        }
        if !matches!(self, Self::ListBullet | Self::ListNumber) {
            out.push_str("<w:qFormat/>");
        }
        let (paragraph, run) = self.properties(word == Space::WordStrict);
        if !paragraph.is_empty() {
            out.push_str("<w:pPr>");
            out.push_str(&paragraph);
            out.push_str("</w:pPr>");
        }
        if !run.is_empty() {
            out.push_str("<w:rPr>");
            out.push_str(&run);
            out.push_str("</w:rPr>");
        }
        out.push_str("</w:style>");
        out
    }

    /// Whether the paragraph after one of this style goes back to `Normal`, rather than
    /// continuing in this style as list items and plain text do.
    fn followed_by_normal(self) -> bool {
        matches!(
            self,
            Self::Title
                | Self::Subtitle
                | Self::Heading { .. }
                | Self::Quote
                | Self::IntenseQuote
                | Self::Caption
        )
    }

    /// Children of the definition's `w:pPr` and `w:rPr`, in schema order. Strict
    /// conformance names the sides of an indent `start` and `end` where transitional names
    /// them `left` and `right`.
    fn properties(self, strict: bool) -> (String, String) {
        let (start, end) = if strict {
            ("start", "end")
        } else {
            ("left", "right")
        };
        let size = |half_points: u16| {
            format!(r#"<w:sz w:val="{half_points}"/><w:szCs w:val="{half_points}"/>"#)
        };
        match self {
            Self::Normal => (String::new(), String::new()),
            Self::Title => (
                r#"<w:spacing w:after="120"/><w:contextualSpacing/>"#.to_owned(),
                size(56),
            ),
            Self::Subtitle => (
                r#"<w:spacing w:after="160"/>"#.to_owned(),
                format!(r#"<w:color w:val="595959"/>{}"#, size(28)),
            ),
            Self::Heading { level } => {
                let (before, after, half_points) = HEADING_FORMATS[heading_index(level)];
                (
                    format!(
                        concat!(
                            r#"<w:keepNext/><w:keepLines/><w:spacing w:before="{}" w:after="{}"/>"#,
                            r#"<w:outlineLvl w:val="{}"/>"#
                        ),
                        before,
                        after,
                        level - 1
                    ),
                    format!("<w:b/><w:bCs/>{}", size(half_points)),
                )
            }
            Self::Quote => (
                format!(
                    r#"<w:spacing w:before="160" w:after="160"/><w:ind w:{start}="720" w:{end}="720"/>"#
                ),
                r#"<w:i/><w:iCs/><w:color w:val="404040"/>"#.to_owned(),
            ),
            Self::IntenseQuote => (
                format!(
                    concat!(
                        r#"<w:pBdr><w:top w:val="single" w:sz="4" w:space="10" w:color="auto"/>"#,
                        r#"<w:bottom w:val="single" w:sz="4" w:space="10" w:color="auto"/></w:pBdr>"#,
                        r#"<w:spacing w:before="360" w:after="360"/>"#,
                        r#"<w:ind w:{start}="864" w:{end}="864"/><w:jc w:val="center"/>"#
                    ),
                    start = start,
                    end = end
                ),
                "<w:i/><w:iCs/>".to_owned(),
            ),
            Self::ListParagraph => (
                format!(r#"<w:ind w:{start}="720"/><w:contextualSpacing/>"#),
                String::new(),
            ),
            Self::ListBullet | Self::ListNumber => (
                format!(r#"<w:ind w:{start}="360" w:hanging="360"/><w:contextualSpacing/>"#),
                String::new(),
            ),
            Self::Caption => (
                r#"<w:spacing w:after="200"/>"#.to_owned(),
                format!("<w:i/><w:iCs/>{}", size(18)),
            ),
            Self::NoSpacing => (
                r#"<w:spacing w:after="0" w:line="240" w:lineRule="auto"/>"#.to_owned(),
                String::new(),
            ),
        }
    }
}

/// Position of a heading level in the tables above. Levels outside 1 to 9 cannot be made
/// outside the crate, and [`ParagraphStyle::heading`] refuses them inside it.
fn heading_index(level: u8) -> usize {
    assert!(
        (1..=9).contains(&level),
        "a heading level runs from 1 to 9, as ParagraphStyle::heading checks"
    );
    usize::from(level) - 1
}

/// Appends `<w:{local} w:val="{value}"/>`.
fn value_element(out: &mut String, local: &str, value: &str) {
    out.push_str("<w:");
    out.push_str(local);
    out.push_str(r#" w:val=""#);
    escape_attribute(value, out);
    out.push_str(r#""/>"#);
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    /// Every style of the catalogue.
    pub(in crate::document) fn all() -> Vec<ParagraphStyle> {
        let mut all = NAMED.to_vec();
        all.extend((1..=9).filter_map(ParagraphStyle::heading));
        // A new style stops this match compiling: add it to `NAMED`, then here.
        for style in &all {
            match style {
                ParagraphStyle::Normal
                | ParagraphStyle::Title
                | ParagraphStyle::Subtitle
                | ParagraphStyle::Heading { .. }
                | ParagraphStyle::Quote
                | ParagraphStyle::IntenseQuote
                | ParagraphStyle::ListParagraph
                | ParagraphStyle::ListBullet
                | ParagraphStyle::ListNumber
                | ParagraphStyle::Caption
                | ParagraphStyle::NoSpacing => {}
            }
        }
        all
    }

    /// The names are Word's, which documents made in any language carry: a style found
    /// or written under another name is not the built-in one.
    #[test]
    fn names_are_words_built_in_names_and_heading_levels_run_from_one_to_nine() {
        let names: Vec<&str> = all().into_iter().map(ParagraphStyle::name).collect();
        assert_eq!(
            names,
            [
                "Normal",
                "Title",
                "Subtitle",
                "Quote",
                "Intense Quote",
                "List Paragraph",
                "List Bullet",
                "List Number",
                "caption",
                "No Spacing",
                "heading 1",
                "heading 2",
                "heading 3",
                "heading 4",
                "heading 5",
                "heading 6",
                "heading 7",
                "heading 8",
                "heading 9",
            ]
        );
        assert_eq!(ParagraphStyle::heading(0), None);
        assert_eq!(ParagraphStyle::heading(10), None);
        assert_eq!(ParagraphStyle::heading(255), None);
    }

    /// A style read from a document is set back by its name: a style missing from the
    /// lookup could be read but not set, and a name matched loosely would name a style
    /// that setting it does not find.
    #[test]
    fn every_style_is_found_by_its_name_in_any_case_and_nothing_else_is() {
        for style in all() {
            for name in [
                style.name().to_owned(),
                style.name().to_ascii_uppercase(),
                style.name().to_ascii_lowercase(),
            ] {
                assert_eq!(ParagraphStyle::from_name(&name), Some(style), "{name}");
            }
        }
        for name in [
            "heading 1,H1",
            " heading 1",
            "heading1",
            "heading 10",
            "heading 0",
            "Body Text",
            "Überschrift 1",
            "",
        ] {
            assert_eq!(ParagraphStyle::from_name(name), None, "{name:?}");
        }
    }

    /// Word's navigation pane and tables of contents go by the outline level, which
    /// counts from zero: a heading written with its own level would sit one level too
    /// deep, and one without `w:keepNext` could end a page.
    #[test]
    fn headings_keep_with_the_next_paragraph_and_carry_their_outline_level() {
        let mut previous_size = u16::MAX;
        for level in 1..=9 {
            let heading = ParagraphStyle::heading(level).expect("a heading");
            let xml = heading.definition("H", Some("N"), Space::WordTransitional, false);
            assert!(xml.contains("<w:keepNext/>"), "{xml}");
            assert!(
                xml.contains(&format!(r#"<w:outlineLvl w:val="{}"/>"#, level - 1)),
                "{xml}"
            );
            assert!(xml.contains("<w:b/>"), "{xml}");
            let size: u16 = xml
                .split(r#"<w:sz w:val=""#)
                .nth(1)
                .and_then(|rest| rest.split('"').next())
                .and_then(|size| size.parse().ok())
                .expect("a font size");
            assert!(size <= previous_size, "heading {level} grows to {size}");
            previous_size = size;
        }
    }

    #[test]
    fn a_definition_names_normal_only_when_there_is_one_and_never_for_normal_itself() {
        let quote = ParagraphStyle::Quote.definition("Q", Some("Std"), Space::WordStrict, false);
        assert!(quote.contains(r#"<w:basedOn w:val="Std"/><w:next w:val="Std"/>"#));
        assert!(
            quote.contains(r#"w:start="720""#),
            "strict names the sides start and end"
        );
        let quote = ParagraphStyle::Quote.definition("Q", None, Space::WordTransitional, false);
        assert!(!quote.contains("basedOn") && !quote.contains("w:next"));
        assert!(quote.contains(r#"w:left="720""#));
        let list =
            ParagraphStyle::ListBullet.definition("L", Some("N"), Space::WordTransitional, false);
        assert!(list.contains("basedOn") && !list.contains("w:next"));
        let normal =
            ParagraphStyle::Normal.definition("N", Some("N"), Space::WordTransitional, false);
        assert!(!normal.contains("basedOn"));
    }

    #[test]
    fn ids_are_escaped_and_the_prefix_is_declared_on_request() {
        let xml =
            ParagraphStyle::Title.definition(r#"a"&<b"#, Some("n&m"), Space::WordStrict, true);
        assert!(
            xml.starts_with(concat!(
                r#"<w:style xmlns:w="http://purl.oclc.org/ooxml/wordprocessingml/main" "#,
                r#"w:type="paragraph" w:styleId="a&quot;&amp;&lt;b">"#
            )),
            "{xml}"
        );
        assert!(xml.contains(r#"<w:basedOn w:val="n&amp;m"/>"#), "{xml}");
    }
}
