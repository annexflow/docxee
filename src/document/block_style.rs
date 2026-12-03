//! The paragraph style of each block of the outline: the ids that paragraphs' `w:pStyle`
//! name, each stored once, what the styles part calls the paragraph styles they name, and
//! [`BlockStyle`], which [`Block::style`](super::Block::style) reports.
//!
//! The index's pass reads the id each paragraph names, and a reading of the styles part
//! after it reads the names of those styles and of the default paragraph style, no others.
//! A paragraph keeps the position of its id in [`StyleIds`] in two bytes it had to spare,
//! so the index does not grow; the style that applies is looked up when a caller asks for
//! it. See ADR 0014.

use std::collections::HashMap;

use super::Document;
use super::builtin_styles::ParagraphStyle;
use super::index::Index;
use super::styles::Names;
use crate::EditError;

/// The paragraph style that applies to a paragraph, as [`Block::style`](crate::Block::style)
/// reports it: the style the paragraph's `w:pStyle` names, when the styles part defines a
/// paragraph style of that id, and otherwise the document's default paragraph style, as
/// Word shows a paragraph without a style or naming one that does not exist.
///
/// A language model reading the outline is best told the [name](BlockStyle::name), and a
/// style it names is set with the [`ParagraphStyle`](BlockStyle::builtin) of that name,
/// when docxee's catalogue has one.
///
/// It is `Copy`, which it stays: it holds only what it borrows from the document and
/// plain values (ADR 0014).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockStyle<'a> {
    id: &'a str,
    name: Option<&'a str>,
    builtin: Option<ParagraphStyle>,
}

impl<'a> BlockStyle<'a> {
    /// The style's id (`w:styleId`), which a paragraph's `w:pStyle` names. Documents made
    /// in other languages translate it (`Überschrift1`), so a program that looks for a kind
    /// of style goes by its [name](BlockStyle::name).
    pub fn id(&self) -> &'a str {
        self.id
    }

    /// The style's name (`w:name`) as the styles part writes it: Word's built-in names
    /// such as `heading 2`, `Body Text` or `Normal`, which Word does not translate, a
    /// custom name, or a name with aliases after a comma (`heading 1,H1`), as Word 2003
    /// wrote them. A style with several names has the first; one without a name, `None`.
    pub fn name(&self) -> Option<&'a str> {
        self.name
    }

    /// The style of [`ParagraphStyle`]'s catalogue whose name the style has, ignoring
    /// ASCII case, as [`ParagraphStyle::from_name`] reads it; `None` for any other name.
    /// That catalogue holds some of Word's built-in styles, so `None` also answers for
    /// others, such as `Body Text` or `toc 1`, for a name with aliases (`heading 1,H1`) and
    /// for a name in another language.
    ///
    /// This is what [`Document::set_paragraph_style`](crate::Document::set_paragraph_style)
    /// takes, so a style read from one block can be set on another. Setting it looks the
    /// style up by its name and is refused when the styles part has several styles of
    /// that name ([`EditError::StyleConflict`](crate::EditError::StyleConflict)).
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// let first = document.blocks().next().and_then(|block| block.style());
    /// if let Some(style) = first.and_then(|style| style.builtin()) {
    ///     document.set_paragraph_style(&"p2".parse()?, style)?;
    /// }
    /// # Ok(()) }
    /// ```
    pub fn builtin(&self) -> Option<ParagraphStyle> {
        self.builtin
    }
}

/// What the styles part calls the paragraph styles that paragraphs name, and which
/// paragraph style applies to a paragraph that names none of them.
#[derive(Debug, Default)]
pub(super) struct StyleNames {
    /// The paragraph styles that a paragraph names or that are the default, by id, each
    /// with its first `w:name`, `None` without one; of styles that share an id, the last,
    /// as [`Hiding`](super::styles::Hiding) takes it. A paragraph style no paragraph names
    /// is not here, nor is an id that names no paragraph style.
    styles: HashMap<Box<str>, Option<Box<str>>>,
    /// The id of the default paragraph style.
    default: Option<Box<str>>,
}

impl StyleNames {
    /// The names of `styles`, paragraph styles by id, and `default`, the id of the default
    /// paragraph style.
    pub(super) fn new(
        styles: HashMap<Box<str>, Option<Box<str>>>,
        default: Option<Box<str>>,
    ) -> Self {
        Self { styles, default }
    }

    /// Records that the paragraph style `id`, which an edit found by its name or added to
    /// the styles part, is named `name`, before a paragraph comes to name it.
    ///
    /// An edit only adds styles, so the record stays true, and it stays when the batch
    /// that made it is undone. A style that was added is then gone, but no paragraph names
    /// `id`: the definition took an id that no part of the package referred to, and an edit
    /// that adds the style again gives it the same id and name.
    pub(super) fn learn(&mut self, id: &str, name: &str) {
        match self.styles.get_mut(id) {
            Some(kept) => *kept = Some(name.into()),
            None => {
                self.styles.insert(id.into(), Some(name.into()));
            }
        }
    }

    /// The style that applies to a paragraph whose `w:pStyle` names `id`: the paragraph
    /// style of that id, or else the default paragraph style, as
    /// [`Hiding::paragraph_style`](super::styles::Hiding::paragraph_style) resolves it.
    /// `None` when neither exists.
    pub(super) fn applied(&self, id: Option<&str>) -> Option<BlockStyle<'_>> {
        let (id, name) = match id.and_then(|id| self.styles.get_key_value(id)) {
            Some(found) => found,
            None => self.styles.get_key_value(self.default.as_deref()?)?,
        };
        let name = name.as_deref();
        Some(BlockStyle {
            id,
            name,
            builtin: name.and_then(ParagraphStyle::from_name),
        })
    }
}

/// The ids that the `w:pStyle` of paragraphs name, each stored once, in an interner of its
/// own of the kind that holds the ids of the styles part ([`Names`]): an id costs its length
/// and 13 to 19 bytes, up to twice that while the buffers grow.
///
/// A paragraph keeps the position of its id ([`Paragraph::style`](super::index::Paragraph::style))
/// in two bytes: 0 stands for a paragraph without a `w:pStyle`, and the ids follow from 1 in
/// the order they were first named. A position that two bytes cannot hold, which takes more
/// distinct ids than Word lets a document have styles, is kept in `large`, by paragraph.
#[derive(Default)]
pub(super) struct StyleIds {
    /// The ids, numbered from 0: an id's position is its number plus one.
    ids: Names,
    /// Positions of paragraphs that keep [`LARGE`], by paragraph.
    large: HashMap<usize, usize>,
}

/// What a paragraph keeps when its position is in [`StyleIds::large`].
const LARGE: u16 = u16::MAX;

/// How many distinct ids [`StyleIds`] numbers: as many as a `u32` numbers, which only a main
/// part of tens of gigabytes names. Unit tests lower it to the first number past what two
/// bytes hold, so that a part they build reaches it and positions past two bytes are kept.
const MOST_IDS: usize = if cfg!(test) {
    1 << 16
} else {
    u32::MAX as usize
};

/// The refusal of an edit that would make the paragraphs of main part `main` name more
/// distinct style ids than [`StyleIds`] numbers.
pub(super) fn too_many_ids(main: &str) -> EditError {
    EditError::UnusablePart {
        name: main.to_owned(),
        message: format!(
            "the edit would make its paragraphs name more than {MOST_IDS} distinct style ids"
        ),
    }
}

impl StyleIds {
    /// Whether a paragraph named `id` once.
    pub(super) fn contains(&self, id: &str) -> bool {
        self.ids.get(id).is_some()
    }

    /// The position of `id`, which is added when it is new; 0 for none, and `None` when
    /// `id` is new and [`MOST_IDS`] ids are held.
    pub(super) fn position(&mut self, id: Option<&str>) -> Option<usize> {
        let Some(id) = id else {
            return Some(0);
        };
        let number = self.ids.insert(id, MOST_IDS)?;
        Some(number as usize + 1)
    }

    /// The id at `position`, `None` for 0.
    pub(super) fn id(&self, position: usize) -> Option<&str> {
        let number = u32::try_from(position.checked_sub(1)?).ok()?;
        ((number as usize) < self.ids.len()).then(|| self.ids.name(number))
    }

    /// Frees what the buffers of the ids took while growing, once the main part is indexed.
    pub(super) fn shrink_to_fit(&mut self) {
        self.ids.shrink_to_fit();
    }

    /// The positions in this list of the ids of `other`, by their position there, the ids
    /// this list lacks added: for the blocks an insertion reads in an index of their own.
    /// `None` when they do not all fit in [`MOST_IDS`]; those added before stay, as an id
    /// that no paragraph names stays.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn adopt(&mut self, other: &Self) -> Option<Vec<usize>> {
        let mut positions = Vec::with_capacity(other.ids.len() + 1);
        positions.push(0);
        for id in other.ids.iter() {
            positions.push(self.position(Some(id))?);
        }
        Some(positions)
    }

    /// What paragraph `paragraph` keeps for `position`.
    pub(super) fn compact(&mut self, paragraph: usize, position: usize) -> u16 {
        match u16::try_from(position) {
            Ok(compact) if compact != LARGE => {
                if !self.large.is_empty() {
                    self.large.remove(&paragraph);
                }
                compact
            }
            _ => {
                self.large.insert(paragraph, position);
                LARGE
            }
        }
    }

    /// The position paragraph `paragraph` keeps as `compact`.
    pub(super) fn expand(&self, paragraph: usize, compact: u16) -> usize {
        if compact != LARGE {
            return usize::from(compact);
        }
        *self
            .large
            .get(&paragraph)
            .expect("a paragraph keeps LARGE only with its position in `large`")
    }
}

impl Index {
    /// The position in [`Index::styles`] of the id that paragraph `id`'s `w:pStyle` names.
    pub(super) fn style_position(&self, id: usize) -> usize {
        self.styles.expand(id, self.paragraphs[id].style)
    }

    /// The id that paragraph `id`'s `w:pStyle` names, `None` when it has none.
    pub(super) fn style(&self, id: usize) -> Option<&str> {
        self.styles.id(self.style_position(id))
    }

    /// Gives paragraph `id` the style at `position` of [`Index::styles`], and returns the
    /// position it had.
    pub(super) fn set_style(&mut self, id: usize, position: usize) -> usize {
        let had = self.style_position(id);
        self.paragraphs[id].style = self.styles.compact(id, position);
        had
    }
}

impl Document {
    /// The style that applies to paragraph `id`; see [`BlockStyle`].
    pub(super) fn applied_style(&self, id: usize) -> Option<BlockStyle<'_>> {
        self.style_names.applied(self.index.style(id))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Address, Limits, OpenError};

    /// Every paragraph keeps its position, past what two bytes hold too: a position cut
    /// to two bytes would name another paragraph's style. An id past [`MOST_IDS`] is not
    /// numbered, while one held still is.
    #[test]
    fn positions_past_two_bytes_are_kept_by_paragraph() {
        let mut ids = StyleIds::default();
        let mut kept = Vec::new();
        for paragraph in 0..MOST_IDS {
            let position = ids.position(Some(&format!("s{paragraph}")));
            kept.push(ids.compact(paragraph, position.expect("numbered")));
        }
        for (paragraph, &compact) in kept.iter().enumerate() {
            let position = ids.expand(paragraph, compact);
            assert_eq!(ids.id(position), Some(format!("s{paragraph}").as_str()));
        }
        let last = MOST_IDS - 1;
        assert_eq!(kept[usize::from(LARGE) - 1], LARGE);
        assert_eq!(kept[last], LARGE);
        assert_eq!(ids.compact(last, 1), 1);
        assert!(
            !ids.large.contains_key(&last),
            "a small position replaces a large one"
        );
        assert_eq!(ids.position(None), Some(0));
        assert_eq!(ids.position(Some("s0")), Some(1));
        assert_eq!(ids.position(Some("new")), None);
        assert_eq!(ids.id(0), None);
    }

    /// A main part whose paragraphs name more distinct style ids than [`MOST_IDS`] is
    /// refused as too large, as a styles part that names too many is, with how far it was
    /// read, to the end of the paragraph with one id too many, as the limit; one that
    /// names as many opens. Extraction keeps no ids, so it reads such a part.
    #[test]
    fn a_main_part_naming_more_ids_than_are_numbered_is_refused_as_too_large() {
        let mut main = format!("{HEAD}{}", naming(0..MOST_IDS));
        let fits = Document::open(docx(&format!("{main}{TAIL}"), STYLES)).expect("opens");
        let last = format!("s{}", MOST_IDS - 1);
        assert_eq!(fits.index.style(MOST_IDS - 1), Some(last.as_str()));
        main.push_str(&naming(MOST_IDS..MOST_IDS + 1));
        let read = main.len() as u64;
        main.push_str(&naming(MOST_IDS + 1..MOST_IDS + 2));
        main.push_str(TAIL);
        let bytes = docx(&main, STYLES);
        let error = Document::open(bytes.as_slice()).expect_err("refused");
        assert!(
            matches!(
                &error,
                OpenError::PartTooLarge { name, size, limit }
                    if name == "word/document.xml" && *size == main.len() as u64 && *limit == read
            ),
            "{error:?}"
        );
        crate::extract_text(&bytes, &Limits::default(), std::io::sink()).expect("extracts");
    }

    /// Once the paragraphs name [`MOST_IDS`] ids, an edit that would make one name a new
    /// id is refused as one that would break a limit, and leaves the document as it was;
    /// one that names an id already named is not.
    #[test]
    fn an_edit_naming_one_id_more_than_are_numbered_is_refused() {
        let main = format!("{HEAD}{}{TAIL}", naming(0..MOST_IDS));
        let mut document = Document::open(docx(&main, STYLES)).expect("opens");
        let first: Address = document.blocks().next().expect("a block").address().clone();
        let heading = ParagraphStyle::heading(1).expect("a level");
        document
            .set_paragraph_style(&first, heading)
            .expect("the style found has an id already named");
        assert_eq!(document.index.style(0), Some("s5"));
        let (revision, size) = (document.revision(), document.main_size);
        let error = document
            .set_paragraph_style(&first, ParagraphStyle::Title)
            .expect_err("refused");
        assert!(
            matches!(&error, EditError::UnusablePart { name, .. } if name == "word/document.xml"),
            "{error:?}"
        );
        assert_eq!(document.revision(), revision);
        assert_eq!(document.main_size, size);
        assert_eq!(document.index.style(0), Some("s5"));
        assert!(document.parts.is_empty(), "the definition added is undone");
        #[cfg(feature = "markdown")]
        {
            let error = document
                .insert_markdown(&first, crate::Position::After, "## Added")
                .expect_err("refused");
            assert!(
                matches!(&error, EditError::UnusablePart { name, .. } if name == "word/document.xml"),
                "{error:?}"
            );
            assert_eq!(document.revision(), revision);
            assert_eq!(document.main_size, size);
            assert_eq!(document.index.paragraphs.len(), MOST_IDS);
        }
    }

    const HEAD: &str = r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>"#;
    const TAIL: &str = "</w:body></w:document>";
    /// A default paragraph style, and `heading 1` under an id that paragraphs name.
    const STYLES: &str = concat!(
        r#"<w:styles xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main">"#,
        r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:name w:val="Normal"/></w:style>"#,
        r#"<w:style w:type="paragraph" w:styleId="s5"><w:name w:val="heading 1"/></w:style>"#,
        "</w:styles>"
    );

    /// Paragraphs that each name the id `s` and their number, one for each of `numbers`.
    fn naming(numbers: std::ops::Range<usize>) -> String {
        numbers
            .map(|number| format!(r#"<w:p><w:pPr><w:pStyle w:val="s{number}"/></w:pPr></w:p>"#))
            .collect()
    }

    /// A package of main part `main` and styles part `styles`.
    fn docx(main: &str, styles: &str) -> Vec<u8> {
        use std::io::{Cursor, Write};

        let parts = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#,
            ),
            (
                "_rels/.rels",
                concat!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
                    r#"</Relationships>"#
                ),
            ),
            ("word/document.xml", main),
            (
                "word/_rels/document.xml.rels",
                concat!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
                    r#"</Relationships>"#
                ),
            ),
            ("word/styles.xml", styles),
        ];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            zip.start_file(name, crate::package::deflated())
                .expect("an entry starts");
            zip.write_all(xml.as_bytes()).expect("an entry is written");
        }
        zip.finish().expect("the archive is finished").into_inner()
    }
}
