//! The content types part: the content type of a part, and parts given theirs by splicing
//! `Default` or `Override` elements in, so that the elements already there keep their
//! bytes. A batch reads the part once and splices every later addition into the bytes the
//! document holds, as it does the main part's relationships: see ADR 0011 and ADR 0013.

use std::collections::HashMap;

use super::edit::Journal;
use super::part_xml::PartXml;
use super::{Document, percent_decode};
use crate::xml::escape_attribute;
use crate::{EditError, Limits};

/// Name of the content types part.
pub(super) const PART: &str = "[Content_Types].xml";

/// Namespace of the content types part.
const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// The content types part: its bytes and the `Default` and `Override` elements they hold,
/// those read and those spliced in after.
pub(super) struct ContentTypes {
    /// The bytes read, until a batch that keeps the part gives them to the document.
    bytes: Vec<u8>,
    xml: PartXml,
    /// Content types of the `Default` elements spliced in, by extension in lower case.
    added_defaults: HashMap<String, String>,
    /// The parts that the `Override` elements spliced in name, as reading the part would
    /// give them, in the order they were added.
    added_overrides: Vec<String>,
    /// Content types of the `Override` elements spliced in, by part name in lower case.
    added_override_types: HashMap<String, String>,
}

/// Elements that give parts their content types, written for one part: their markup and
/// what each says.
pub(super) struct Additions {
    markup: String,
    /// Extensions and content types of the `Default` elements.
    defaults: Vec<(String, String)>,
    /// Part names, as reading the part would give them, and content types of the
    /// `Override` elements.
    overrides: Vec<(String, String)>,
}

impl ContentTypes {
    /// Reads the content types part, refusing it as [`PartXml::read`] does.
    pub(super) fn read(bytes: Vec<u8>, limits: &Limits) -> Result<Self, String> {
        let xml = PartXml::read(&bytes, NAMESPACE, "Types", limits)?;
        Ok(Self {
            bytes,
            xml,
            added_defaults: HashMap::new(),
            added_overrides: Vec::new(),
            added_override_types: HashMap::new(),
        })
    }

    /// The content type of part `name`: that of the `Override` naming it, or else that of
    /// the `Default` for its extension. Names and extensions match ignoring ASCII case.
    pub(super) fn of(&self, name: &str) -> Option<&str> {
        self.overriding(name)
            .or_else(|| self.default_for(extension(name)?))
    }

    /// Names of the parts that `Override` elements name, without the leading `/`.
    pub(super) fn overridden(&self) -> impl Iterator<Item = String> + '_ {
        self.elements("Override")
            .filter_map(|child| child.attribute("PartName"))
            .map(|name| percent_decode(name.trim_start_matches('/')).into_owned())
            .chain(self.added_overrides.iter().cloned())
    }

    /// The names of the parts that `Override` elements spliced in name, as
    /// [`ContentTypes::overridden`] gives them, in the order they were added.
    pub(super) fn added_overrides(&self) -> &[String] {
        &self.added_overrides
    }

    /// The elements that give each of `parts`, a part name and its content type, that type,
    /// with nothing for a part that has it already.
    ///
    /// A part an `Override` names keeps it. Otherwise a `Default` for its extension is
    /// added when there is none, and an `Override` for the part when the `Default` says
    /// another type.
    pub(super) fn additions(&self, parts: &[(&str, &str)]) -> Additions {
        let mut additions = Additions {
            markup: String::new(),
            defaults: Vec::new(),
            overrides: Vec::new(),
        };
        for &(name, content_type) in parts {
            if self.overriding(name).is_some() {
                continue;
            }
            let extension = extension(name);
            let default = extension.and_then(|extension| {
                self.default_for(extension).or_else(|| {
                    additions
                        .defaults
                        .iter()
                        .find(|(added, _)| added.eq_ignore_ascii_case(extension))
                        .map(|(_, content_type)| content_type.as_str())
                })
            });
            match (default, extension) {
                (Some(existing), _) if existing.eq_ignore_ascii_case(content_type) => {}
                (None, Some(extension)) => {
                    additions.markup.push_str(&element(
                        &self.xml.qualified("Default"),
                        ("Extension", extension),
                        content_type,
                    ));
                    additions
                        .defaults
                        .push((extension.to_owned(), content_type.to_owned()));
                }
                _ => {
                    let name = name.trim_start_matches('/');
                    additions.markup.push_str(&element(
                        &self.xml.qualified("Override"),
                        ("PartName", &format!("/{name}")),
                        content_type,
                    ));
                    additions
                        .overrides
                        .push((percent_decode(name).into_owned(), content_type.to_owned()));
                }
            }
        }
        additions
    }

    /// The part's bytes with each of `parts`, a part name and its content type, given that
    /// type as [`ContentTypes::additions`] gives it, or `None` when every one has it
    /// already.
    #[cfg(test)]
    pub(super) fn ensured(&self, parts: &[(&str, &str)]) -> Option<Vec<u8>> {
        let additions = self.additions(parts);
        (!additions.markup.is_empty()).then(|| self.xml.appended(&self.bytes, &additions.markup))
    }

    /// Splices `additions`, written for this part, into `bytes`, the part as this read it
    /// or as earlier additions left it, after the last child of its root.
    fn add(&mut self, bytes: &mut Vec<u8>, additions: Additions) {
        self.xml.append(bytes, &additions.markup);
        for (extension, content_type) in additions.defaults {
            self.added_defaults
                .entry(extension.to_ascii_lowercase())
                .or_insert(content_type);
        }
        for (name, content_type) in additions.overrides {
            self.added_override_types
                .entry(name.to_ascii_lowercase())
                .or_insert(content_type);
            self.added_overrides.push(name);
        }
    }

    /// The part's bytes without the `Override` elements that name part `name`, matched
    /// ignoring ASCII case, or `None` when there is none.
    pub(super) fn without_override(&self, name: &str) -> Option<Vec<u8>> {
        let name = name.trim_start_matches('/');
        let ranges: Vec<_> = self
            .elements("Override")
            .filter(|child| {
                child.attribute("PartName").is_some_and(|part| {
                    percent_decode(part.trim_start_matches('/')).eq_ignore_ascii_case(name)
                })
            })
            .map(|child| child.range.clone())
            .collect();
        (!ranges.is_empty()).then(|| PartXml::without(&self.bytes, &ranges))
    }

    fn elements<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a super::part_xml::Child> {
        self.xml
            .children
            .iter()
            .filter(move |child| child.local == local)
    }

    /// The content type of the first `Override` naming part `name`, the elements read
    /// before those spliced in; `None` when it has none, as a reading of the part stops at
    /// that element too.
    fn overriding(&self, name: &str) -> Option<&str> {
        let name = name.trim_start_matches('/');
        match self.elements("Override").find(|child| {
            child.attribute("PartName").is_some_and(|part| {
                percent_decode(part.trim_start_matches('/')).eq_ignore_ascii_case(name)
            })
        }) {
            Some(child) => child.attribute("ContentType"),
            None => self
                .added_override_types
                .get(&name.to_ascii_lowercase())
                .map(String::as_str),
        }
    }

    /// The content type of the first `Default` for `extension`, as
    /// [`ContentTypes::overriding`] finds an `Override`.
    fn default_for(&self, extension: &str) -> Option<&str> {
        match self.elements("Default").find(|child| {
            child
                .attribute("Extension")
                .is_some_and(|value| value.eq_ignore_ascii_case(extension))
        }) {
            Some(child) => child.attribute("ContentType"),
            None => self
                .added_defaults
                .get(&extension.to_ascii_lowercase())
                .map(String::as_str),
        }
    }
}

/// The extension of a part name: what follows the last `.` of its last segment.
fn extension(name: &str) -> Option<&str> {
    let file = name.rsplit('/').next().unwrap_or(name);
    file.rsplit_once('.')
        .map(|(_, extension)| extension)
        .filter(|extension| !extension.is_empty())
}

/// A `Default` or `Override` element named `name` with its key attribute and content type.
fn element(name: &str, (key, value): (&str, &str), content_type: &str) -> String {
    let mut out = format!("<{name} {key}=\"");
    escape_attribute(value, &mut out);
    out.push_str("\" ContentType=\"");
    escape_attribute(content_type, &mut out);
    out.push_str("\"/>");
    out
}

/// The content types part as the edits of one batch left it, read once for the batch and
/// kept in its journal: see [`Document::ensure_content_types`].
///
/// Unlike the relationships, an addition cannot make the part break the limits on XML: its
/// elements have two attributes and sit directly under the root, as the relationship that
/// names the main part does, with at least its `Type` and `Target`, in the package
/// relationships every document that opens has read within the limits.
pub(super) struct Cached {
    types: ContentTypes,
    /// Where in the journal the batch recorded the part, when an addition wrote it whole.
    /// Later additions are spliced into the bytes the document holds and record nothing:
    /// undoing that record restores the part.
    written_at: Option<usize>,
}

impl Journal {
    /// The content types part as the batch keeps it, if it keeps it.
    pub(super) fn kept_types(&self) -> Option<&ContentTypes> {
        self.content_types.as_ref().map(|cached| &cached.types)
    }

    /// Where the batch recorded the content types part when an addition wrote it whole,
    /// if the part the batch keeps is that one.
    pub(super) fn types_written_at(&self) -> Option<usize> {
        self.content_types
            .as_ref()
            .and_then(|cached| cached.written_at)
    }
}

impl Document {
    /// The content types part as edits left it.
    pub(super) fn content_types(&self) -> Result<ContentTypes, EditError> {
        let bytes = self.part(PART)?.into_owned();
        ContentTypes::read(bytes, &self.limits).map_err(|message| EditError::UnusablePart {
            name: PART.to_owned(),
            message,
        })
    }

    /// The content types part as the batch that `journal` records left it, read once for
    /// the batch and kept in the journal until an edit writes or removes the part whole.
    pub(super) fn batch_content_types<'a>(
        &self,
        journal: &'a mut Journal,
    ) -> Result<&'a ContentTypes, EditError> {
        let cached = match journal.content_types.take() {
            Some(cached) => cached,
            None => Cached {
                types: self.content_types()?,
                written_at: None,
            },
        };
        Ok(&journal.content_types.insert(cached).types)
    }

    /// Gives each of `parts`, a part name and its content type, that type in the content
    /// types part, as [`ContentTypes::additions`] says, recording in `journal` what the
    /// change overwrote and refusing it as [`Document::set_part`] refuses bytes.
    ///
    /// The first addition of a batch writes the part whole, recording its bytes. Later ones
    /// splice their elements into the bytes the document holds and record nothing, since
    /// undoing the first restores the part.
    pub(super) fn ensure_content_types(
        &mut self,
        parts: &[(&str, &str)],
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        self.batch_content_types(journal)?;
        let mut cached = journal
            .content_types
            .take()
            .expect("the read above keeps the part");
        let additions = cached.types.additions(parts);
        if additions.markup.is_empty() {
            journal.content_types = Some(cached);
            return Ok(());
        }
        let name = self.kept_name(PART).to_owned();
        let held = match self.parts.get(&name) {
            Some(Some(bytes)) if cached.written_at.is_some() => Some(bytes.len()),
            _ => None,
        };
        if let Some(size) = held {
            let size = (size + cached.types.xml.growth(&additions.markup)) as u64;
            self.check_size(
                &name,
                size,
                self.total_size(self.main_size, Some((&name, size))),
            )?;
            self.splice_held(&name, |bytes| cached.types.add(bytes, additions));
        } else {
            let mut bytes = std::mem::take(&mut cached.types.bytes);
            cached.types.add(&mut bytes, additions);
            self.set_part(PART, bytes, journal)?;
            cached.written_at = Some(journal.len() - 1);
        }
        journal.content_types = Some(cached);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn types(xml: &str) -> ContentTypes {
        ContentTypes::read(xml.as_bytes().to_vec(), &Limits::default()).expect("reads")
    }

    const XML: &str = concat!(
        r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types">"#,
        r#"<Default Extension="PNG" ContentType="image/png"/>"#,
        r#"<Default Extension="jpg" ContentType="image/pjpeg"/>"#,
        r#"<Override PartName="/word/media/a%20b.gif" ContentType="image/gif"/></Types>"#
    );

    /// An `Override` decides before a `Default`, names and extensions match in any case,
    /// and a part name is a URI whose escapes decode.
    #[test]
    fn a_part_takes_its_override_then_its_default() {
        let types = types(XML);
        assert_eq!(types.of("/word/media/A B.gif"), Some("image/gif"));
        assert_eq!(types.of("word/media/image1.png"), Some("image/png"));
        assert_eq!(types.of("word/media/image1.gif"), None);
        assert_eq!(types.of("word/media/noextension"), None);
        assert_eq!(
            types.overridden().collect::<Vec<_>>(),
            ["word/media/a b.gif"]
        );
    }

    /// A part gets a `Default` for its extension once however many parts need it, an
    /// `Override` when the `Default` says another type, and nothing when its type stands.
    #[test]
    fn missing_types_are_added_once_and_wrong_defaults_overridden() {
        let types = types(XML);
        assert_eq!(
            types.ensured(&[("word/media/image1.png", "image/png")]),
            None
        );
        assert_eq!(types.ensured(&[("/word/media/a b.gif", "image/x")]), None);
        let ensured = types
            .ensured(&[
                ("word/media/image2.jpg", "image/jpeg"),
                ("word/media/image3.gif", "image/gif"),
                ("word/media/image4.GIF", "image/gif"),
            ])
            .expect("changed");
        assert_eq!(
            String::from_utf8(ensured).expect("UTF-8"),
            XML.replace(
                "</Types>",
                concat!(
                    r#"<Override PartName="/word/media/image2.jpg" ContentType="image/jpeg"/>"#,
                    r#"<Default Extension="gif" ContentType="image/gif"/></Types>"#
                )
            )
        );
    }

    /// Elements spliced in, one addition after another, answer as they do once the part is
    /// read again: each part's type, the parts `Override` elements name, and what a later
    /// addition asks for, so that no element is added twice.
    #[test]
    fn spliced_elements_answer_as_read_ones() {
        let mut spliced = types(XML);
        let mut bytes = spliced.bytes.clone();
        for parts in [
            &[("word/media/image2.jpg", "image/jpeg")][..],
            &[("word/media/image3.gif", "image/gif")],
            &[
                ("word/media/IMAGE2.jpg", "image/jpeg"),
                ("word/media/image4.GIF", "image/gif"),
                ("word/media/image5.tif", "image/tiff"),
            ],
            &[("/word/media/a%20c.png", "image/x-png")],
        ] {
            let additions = spliced.additions(parts);
            spliced.add(&mut bytes, additions);
        }
        let read = types(std::str::from_utf8(&bytes).expect("UTF-8"));
        for name in [
            "word/media/image2.JPG",
            "word/media/image3.gif",
            "word/media/image5.TIF",
            "word/media/a c.png",
            "word/media/a%20c.png",
            "word/media/image6.png",
        ] {
            assert_eq!(spliced.of(name), read.of(name), "{name}");
        }
        assert_eq!(
            spliced.overridden().collect::<Vec<_>>(),
            read.overridden().collect::<Vec<_>>()
        );
        assert_eq!(
            spliced.added_overrides(),
            ["word/media/image2.jpg", "word/media/a c.png"]
        );
        let later = [
            ("word/media/image2.jpg", "image/jpeg"),
            ("word/media/image6.gif", "image/gif"),
            ("word/media/image7.tif", "image/tiff"),
            ("word/media/a c.png", "image/x-png"),
            ("word/media/image8.jpg", "image/jpeg"),
        ];
        assert_eq!(
            spliced.additions(&later).markup,
            read.additions(&later).markup
        );
        assert_eq!(spliced.additions(&later[..4]).markup, "");
    }
}
