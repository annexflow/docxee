//! The relationships of a part: read, added to and retargeted by splicing the
//! relationships part, so that the relationships already there keep their bytes.

use std::collections::HashSet;
use std::ops::Range;

use super::part_xml::PartXml;
use super::{Document, resolve_target};
use crate::xml::escape_attribute;
use crate::{EditError, Limits};

/// Namespace of a relationships part, transitional and strict alike.
const NAMESPACE: &str = "http://schemas.openxmlformats.org/package/2006/relationships";

/// Content type of a relationships part.
pub(super) const CONTENT_TYPE: &str = "application/vnd.openxmlformats-package.relationships+xml";

/// The relationship type of a picture, transitional and strict.
pub(super) const IMAGE: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/image",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/image",
];

/// The relationships part of part `source`, and the folder that the targets of its
/// relationships are relative to, with its trailing `/` (empty at the package root).
pub(super) fn part_of(source: &str) -> (String, String) {
    let (directory, file) = match source.rsplit_once('/') {
        Some((directory, file)) => (format!("{directory}/"), file),
        None => (String::new(), source),
    };
    (format!("{directory}_rels/{file}.rels"), directory)
}

/// The folder that the targets in relationships part `name` are relative to, with its
/// trailing `/`, or `None` when `name` is not a relationships part.
fn source_directory(name: &str) -> Option<&str> {
    let (folder, file) = name.rsplit_once('/')?;
    let is_relationships = file
        .len()
        .checked_sub(5)
        .and_then(|at| file.get(at..))
        .is_some_and(|extension| extension.eq_ignore_ascii_case(".rels"));
    let directory = folder
        .len()
        .checked_sub(5)
        .filter(|&at| {
            folder
                .get(at..)
                .is_some_and(|last| last.eq_ignore_ascii_case("_rels"))
        })
        .map(|at| &folder[..at])?;
    (is_relationships && (directory.is_empty() || directory.ends_with('/'))).then_some(directory)
}

/// One relationship of a part.
pub(super) struct Relationship {
    pub(super) id: String,
    pub(super) kind: String,
    pub(super) target: String,
    /// Whether the target is outside the package (`TargetMode="External"`).
    pub(super) external: bool,
    /// Where the value of `Target` is written in the part.
    target_at: Option<Range<usize>>,
}

/// The relationships part of one part: its bytes and the relationships they hold. A part
/// without relationships has none, and adding one creates the part.
pub(super) struct Relationships {
    bytes: Vec<u8>,
    /// The part read, or `None` when the package lacks it.
    xml: Option<PartXml>,
    list: Vec<Relationship>,
}

impl Relationships {
    /// Reads a relationships part, refusing it as [`PartXml::read`] does.
    pub(super) fn read(bytes: Vec<u8>, limits: &Limits) -> Result<Self, String> {
        let xml = PartXml::read(&bytes, NAMESPACE, "Relationships", limits)?;
        let list = xml
            .children
            .iter()
            .filter(|child| child.local == "Relationship")
            .map(|child| {
                let value = |name| child.attribute(name).unwrap_or_default().to_owned();
                Relationship {
                    id: value("Id"),
                    kind: value("Type"),
                    target: value("Target"),
                    external: child.attribute("TargetMode") == Some("External"),
                    target_at: child.value_range("Target"),
                }
            })
            .collect();
        Ok(Self {
            bytes,
            xml: Some(xml),
            list,
        })
    }

    /// Whether the package has the part.
    pub(super) fn exists(&self) -> bool {
        self.xml.is_some()
    }

    /// The relationships, in the order the part lists them.
    pub(super) fn iter(&self) -> impl Iterator<Item = &Relationship> {
        self.list.iter()
    }

    /// The relationship with `Id` `id`.
    pub(super) fn get(&self, id: &str) -> Option<&Relationship> {
        self.list.iter().find(|relationship| relationship.id == id)
    }

    /// An `Id` no relationship of the part has, compared ignoring ASCII case: `rId` and the
    /// smallest number larger than `above` that makes one. `None` when the numbers past
    /// `above` run out.
    pub(super) fn unused_id(&self, above: u64) -> Option<String> {
        let used: HashSet<String> = self
            .list
            .iter()
            .map(|relationship| relationship.id.to_ascii_lowercase())
            .collect();
        (above.checked_add(1)?..=u64::MAX)
            .map(|number| format!("rId{number}"))
            .find(|id| !used.contains(&id.to_ascii_lowercase()))
    }

    /// The part's bytes with a new internal relationship added after the others, or a new
    /// part holding only that relationship.
    pub(super) fn with_relationship(&self, id: &str, kind: &str, target: &str) -> Vec<u8> {
        let name = self.element_name();
        self.appended(&relationship(&name, id, kind, target))
    }

    /// The part's bytes with external relationships of type `kind` added after the others,
    /// one for each id and target, or a new part holding only them.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn with_external(&self, kind: &str, targets: &[(String, String)]) -> Vec<u8> {
        let name = self.element_name();
        let elements: String = targets
            .iter()
            .map(|(id, target)| {
                let element = relationship(&name, id, kind, target);
                let open = element.len() - "/>".len();
                format!(r#"{} TargetMode="External"/>"#, &element[..open])
            })
            .collect();
        self.appended(&elements)
    }

    /// The number `n` of the largest id `rId<n>` of the part, ignoring ASCII case, or zero.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn largest_number(&self) -> u64 {
        self.list
            .iter()
            .filter_map(|relationship| {
                let (prefix, number) = relationship.id.split_at_checked(3)?;
                prefix
                    .eq_ignore_ascii_case("rId")
                    .then(|| number.parse().ok())?
            })
            .max()
            .unwrap_or(0)
    }

    /// The name a `Relationship` element of the part takes, with the prefix the part
    /// binds its namespace to.
    fn element_name(&self) -> String {
        self.xml.as_ref().map_or_else(
            || "Relationship".to_owned(),
            |xml| xml.qualified("Relationship"),
        )
    }

    /// The part's bytes with `elements` after its last relationship, or a new part holding
    /// only them.
    fn appended(&self, elements: &str) -> Vec<u8> {
        let Some(xml) = &self.xml else {
            return format!(
                "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\r\n<Relationships xmlns=\"{NAMESPACE}\">{elements}</Relationships>"
            )
            .into_bytes();
        };
        xml.appended(&self.bytes, elements)
    }

    /// The part's bytes with the relationship `id` pointing at `target`, or `None` when it
    /// has no such relationship or its target cannot be located.
    pub(super) fn retargeted(&self, id: &str, target: &str) -> Option<Vec<u8>> {
        let range = self.get(id)?.target_at.clone()?;
        Some(
            [
                &self.bytes[..range.start],
                quoted(target).as_bytes(),
                &self.bytes[range.end..],
            ]
            .concat(),
        )
    }
}

/// A `Relationship` element named `name`.
fn relationship(name: &str, id: &str, kind: &str, target: &str) -> String {
    format!(
        r#"<{name} Id="{}" Type="{}" Target="{}"/>"#,
        quoted(id),
        quoted(kind),
        quoted(target)
    )
}

/// An attribute value escaped for either quote.
fn quoted(value: &str) -> String {
    let mut escaped = String::with_capacity(value.len());
    escape_attribute(value, &mut escaped);
    escaped.replace('\'', "&apos;")
}

impl Document {
    /// The relationships in part `name`; none when the document lacks the part.
    pub(super) fn relationships(&self, name: &str) -> Result<Relationships, EditError> {
        if !self.has_part(name) {
            return Ok(Relationships {
                bytes: Vec::new(),
                xml: None,
                list: Vec::new(),
            });
        }
        let bytes = self.part(name)?.into_owned();
        Relationships::read(bytes, &self.limits).map_err(|message| EditError::UnusablePart {
            name: name.to_owned(),
            message,
        })
    }

    /// An `Id` for a new relationship of the main part, which `relationships` holds: one
    /// that no relationship has and no reference in the main part names.
    pub(super) fn new_relationship_id(
        &self,
        relationships: &Relationships,
    ) -> Result<String, EditError> {
        let above = self.index.relationship_ids;
        relationships
            .unused_id(above)
            .ok_or_else(|| EditError::UnusablePart {
                name: self.main.clone(),
                message: format!(
                    "its relationship ids reach rId{above}, leaving none for a new one"
                ),
            })
    }

    /// How many internal relationships, in every relationships part of the document, target
    /// part `name`, compared ignoring ASCII case. A relationships part that cannot be read
    /// counts as one, since it may.
    pub(super) fn relationships_targeting(&self, name: &str) -> Result<usize, EditError> {
        let mut count = 0;
        for part in self.part_names_now() {
            let Some(directory) = source_directory(part) else {
                continue;
            };
            let bytes = self.part(part)?.into_owned();
            let Ok(relationships) = Relationships::read(bytes, &self.limits) else {
                count += 1;
                continue;
            };
            count += relationships
                .iter()
                .filter(|relationship| !relationship.external)
                .filter_map(|relationship| resolve_target(directory, &relationship.target))
                .filter(|target| target.eq_ignore_ascii_case(name))
                .count();
        }
        Ok(count)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relationships_parts_are_found_by_name() {
        assert_eq!(
            part_of("word/document.xml"),
            (
                "word/_rels/document.xml.rels".to_owned(),
                "word/".to_owned()
            )
        );
        assert_eq!(
            part_of("main.xml"),
            ("_rels/main.xml.rels".to_owned(), String::new())
        );
        assert_eq!(source_directory("_rels/.rels"), Some(""));
        assert_eq!(
            source_directory("word/_RELS/document.xml.Rels"),
            Some("word/")
        );
        for name in [
            "word/x_rels/a.rels",
            "word/_rels/a.xml",
            "_rels",
            "rels/a.rels",
            "word/document.xml",
        ] {
            assert_eq!(source_directory(name), None, "{name}");
        }
    }

    /// A new relationship takes an `Id` the part does not use in any case, and a
    /// retargeted one keeps every other byte of the part.
    #[test]
    fn ids_are_unused_and_retargeting_changes_one_value() {
        let xml = concat!(
            "<Relationships xmlns='http://schemas.openxmlformats.org/package/2006/relationships'>",
            "<Relationship Id='RID1' Type='urn:t' Target='a.png'/>",
            "<Relationship Id='rId3' Type='urn:t' Target='b.png'/></Relationships>"
        );
        let relationships =
            Relationships::read(xml.as_bytes().to_vec(), &Limits::default()).expect("reads");
        assert_eq!(relationships.unused_id(0).as_deref(), Some("rId2"));
        assert_eq!(relationships.unused_id(2).as_deref(), Some("rId4"));
        assert_eq!(relationships.unused_id(u64::MAX), None);
        let retargeted = relationships
            .retargeted("rId3", "media/c'd.png")
            .expect("found");
        assert_eq!(
            String::from_utf8(retargeted).expect("UTF-8"),
            xml.replace("'b.png'", "'media/c&apos;d.png'")
        );
        assert!(relationships.retargeted("rId9", "x").is_none());
    }
}
