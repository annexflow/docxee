//! The content types part: the content type of a part, and parts given theirs by splicing
//! `Default` or `Override` elements in, so that the elements already there keep their
//! bytes.

use super::part_xml::PartXml;
use super::{Document, percent_decode};
use crate::xml::escape_attribute;
use crate::{EditError, Limits};

/// Name of the content types part.
pub(super) const PART: &str = "[Content_Types].xml";

/// Namespace of the content types part.
const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/content-types";

/// The content types part: its bytes and the `Default` and `Override` elements they hold.
pub(super) struct ContentTypes {
    bytes: Vec<u8>,
    xml: PartXml,
}

impl ContentTypes {
    /// Reads the content types part, refusing it as [`PartXml::read`] does.
    pub(super) fn read(bytes: Vec<u8>, limits: &Limits) -> Result<Self, String> {
        let xml = PartXml::read(&bytes, NAMESPACE, "Types", limits)?;
        Ok(Self { bytes, xml })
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
    }

    /// The part's bytes with each of `parts`, a part name and its content type, given that
    /// type, or `None` when every one has it already.
    ///
    /// A part an `Override` names keeps it. Otherwise a `Default` for its extension is
    /// added when there is none, and an `Override` for the part when the `Default` says
    /// another type.
    pub(super) fn ensured(&self, parts: &[(&str, &str)]) -> Option<Vec<u8>> {
        let mut added_defaults: Vec<(&str, &str)> = Vec::new();
        let mut markup = String::new();
        for &(name, content_type) in parts {
            if self.overriding(name).is_some() {
                continue;
            }
            let extension = extension(name);
            let default = extension.and_then(|extension| {
                self.default_for(extension).or_else(|| {
                    added_defaults
                        .iter()
                        .find(|(added, _)| added.eq_ignore_ascii_case(extension))
                        .map(|(_, content_type)| *content_type)
                })
            });
            match (default, extension) {
                (Some(existing), _) if existing.eq_ignore_ascii_case(content_type) => {}
                (None, Some(extension)) => {
                    added_defaults.push((extension, content_type));
                    markup.push_str(&element(
                        &self.xml.qualified("Default"),
                        ("Extension", extension),
                        content_type,
                    ));
                }
                _ => markup.push_str(&element(
                    &self.xml.qualified("Override"),
                    ("PartName", &format!("/{}", name.trim_start_matches('/'))),
                    content_type,
                )),
            }
        }
        (!markup.is_empty()).then(|| self.xml.appended(&self.bytes, &markup))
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

    fn overriding(&self, name: &str) -> Option<&str> {
        let name = name.trim_start_matches('/');
        self.elements("Override")
            .find(|child| {
                child.attribute("PartName").is_some_and(|part| {
                    percent_decode(part.trim_start_matches('/')).eq_ignore_ascii_case(name)
                })
            })
            .and_then(|child| child.attribute("ContentType"))
    }

    fn default_for(&self, extension: &str) -> Option<&str> {
        self.elements("Default")
            .find(|child| {
                child
                    .attribute("Extension")
                    .is_some_and(|value| value.eq_ignore_ascii_case(extension))
            })
            .and_then(|child| child.attribute("ContentType"))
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

impl Document {
    /// The content types part as edits left it.
    pub(super) fn content_types(&self) -> Result<ContentTypes, EditError> {
        let bytes = self.part(PART)?.into_owned();
        ContentTypes::read(bytes, &self.limits).map_err(|message| EditError::UnusablePart {
            name: PART.to_owned(),
            message,
        })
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
}
