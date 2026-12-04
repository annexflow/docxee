//! The file behind an existing picture replaced: the media part overwritten, or a new one
//! that the picture's relationship, or a relationship of its own, points at.

use std::borrow::Cow;
use std::collections::VecDeque;
use std::io::{self, BufReader, Read};
use std::ops::Range;

use quick_xml::XmlVersion;
use quick_xml::events::Event;

use super::locate::Kind;
use crate::EditError;
use crate::document::address::Address;
use crate::document::content_types;
use crate::document::edit::{Journal, skip};
use crate::document::image_size::Header;
use crate::document::relationships::{self, IMAGE};
use crate::document::{Document, resolve_target};

impl Document {
    /// Replaces the file of picture `index` of the block at `address`, counted from zero
    /// in document order, with `bytes`, a PNG, JPEG or GIF file.
    ///
    /// Pictures count as a reader sees them: each `a:blip` of a drawing that has `r:embed`
    /// or `r:link`, and each VML `v:imagedata`, in runs that are neither hidden nor field
    /// code, outside tracked deletions and the fallback branch of alternate content. A
    /// picture inside a text box belongs to the text box, not to the block.
    ///
    /// Only this picture changes. When nothing else in the main part refers to its
    /// relationship, no other relationship names the part it shows, and the new file has
    /// that part's content type, the part's bytes are replaced. Otherwise the file becomes
    /// a new media part, named as [`Document::insert_picture`] names one, with a content
    /// type added if the package has none for it: the picture's relationship is pointed at
    /// it, and the old part removed once no relationship of any part names it, or, when
    /// other content refers to the same relationship (Word gives copies of one picture
    /// one relationship), the picture gets a new relationship of its own.
    ///
    /// A DrawingML picture, inline or floating, keeps its width and takes the height that
    /// shows the new file without stretching it, through the crop the picture had. Any
    /// other picture, such as the fill of a shape, keeps its size.
    ///
    /// The edit is refused, and the document left unchanged, when the file is refused as
    /// [`Document::insert_picture`] refuses one, the block has no picture `index`
    /// ([`EditError::NoSuchPicture`]), the picture cannot be replaced
    /// ([`EditError::UnreplaceablePicture`]: it is VML or linked, it lies inside alternate
    /// content whose other branch would keep the old file, its `a:blip` names another file
    /// as well, such as an SVG version, its frame and its shape have different extents, or
    /// its relationship is missing, external or not an image relationship, or names no
    /// part, the main part or a part that is not typed as an image), its new height is out
    /// of range, or the new parts would break the limits the document was opened with.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// document.replace_picture(&"p4".parse()?, 0, std::fs::read("new-logo.png")?)?;
    /// # Ok(()) }
    /// ```
    pub fn replace_picture(
        &mut self,
        address: &Address,
        index: usize,
        bytes: Vec<u8>,
    ) -> Result<(), EditError> {
        self.run_alone(|document, journal| {
            document.replace_picture_recorded(address, index, Cow::Owned(bytes), journal)
        })
    }

    /// Replaces a picture's file as [`Document::replace_picture`] does, recording in
    /// `journal` what the edit overwrote so that a batch can undo it.
    pub(in crate::document) fn replace_picture_recorded(
        &mut self,
        address: &Address,
        index: usize,
        bytes: Cow<'_, [u8]>,
        journal: &mut Journal,
    ) -> Result<(), EditError> {
        self.refuse_while_tracking()?;
        let header = Header::read(&bytes)?;
        let located = self.locate_picture(address, index)?;
        let refused = |message: &str| EditError::UnreplaceablePicture {
            address: address.clone(),
            index,
            message: message.to_owned(),
        };
        let relationship = match located.kind {
            Kind::Embedded(relationship) => relationship,
            Kind::Linked => return Err(refused("it is linked to a file, not embedded")),
            Kind::Vml => return Err(refused("it is a VML picture")),
        };
        if located.alternate {
            return Err(refused(
                "it lies inside alternate content, whose other branch would keep the old file",
            ));
        }
        if located.other_file {
            return Err(refused(
                "its blip names another file, such as an SVG version, that readers would keep showing",
            ));
        }
        let (relationships_name, directory) = relationships::part_of(&self.main);
        let relationships = self.batch_relationships(&relationships_name, journal)?;
        let named: Vec<_> = relationships
            .iter()
            .filter(|candidate| candidate.id == relationship)
            .collect();
        let [named] = named[..] else {
            return Err(refused(&format!(
                "the main part has {} relationships with id {relationship}",
                named.len()
            )));
        };
        if named.external {
            return Err(refused("its relationship points outside the package"));
        }
        if !IMAGE.contains(&named.kind.as_str()) {
            return Err(refused(&format!(
                "its relationship has type {}, not an image",
                named.kind
            )));
        }
        let kind = named.kind.clone();
        let old = resolve_target(&directory, &named.target)
            .filter(|name| self.has_part(name))
            .ok_or_else(|| refused(&format!("its target {} names no part", named.target)))?;
        if old.eq_ignore_ascii_case(&self.main) {
            return Err(refused("its target is the main part"));
        }
        let old_type = self
            .batch_content_types(journal)?
            .of(&old)
            .unwrap_or_default()
            .to_owned();
        let is_image = old_type
            .get(..6)
            .is_some_and(|kind| kind.eq_ignore_ascii_case("image/"));
        if !is_image {
            return Err(refused(&format!(
                "its target {old} has content type {old_type:?}, not an image"
            )));
        }
        if located.shown.is_some_and(|shown| !shown.agrees) {
            return Err(refused(
                "its frame and its shape have different extents, so no one height keeps the new file unstretched",
            ));
        }
        let new_type = header.format.content_type();
        let height = match located.shown {
            Some(shown) => Some(header.height_for(shown.width, shown.kept)?)
                .filter(|&height| height != shown.height),
            None => None,
        };
        let own = if self.relationship_users(&relationship)? > 1 {
            Some(self.new_relationship_id(journal)?)
        } else {
            None
        };

        if height.is_some() || own.is_some() {
            let (paragraph, local) = (located.paragraph, located.local);
            self.edit_paragraph(address, paragraph, journal, |tree, text, visibility| {
                if !tree.update_picture(local, height, own.as_deref(), visibility) {
                    return Err(EditError::MalformedBlock {
                        address: address.clone(),
                        message: "the picture reads differently as a tree".to_owned(),
                    });
                }
                Ok(text.text.clone())
            })?;
        }
        if own.is_none()
            && old_type.eq_ignore_ascii_case(new_type)
            && self.relationships_targeting(&old)? <= 1
        {
            return self.set_part(&old, bytes.into_owned(), journal);
        }
        let (media, target) = self.media_name(header.format, journal)?;
        // The shared relationship pointed at the new file rewrites the relationships part;
        // a relationship of the picture's own is spliced into it, as a batch adds one.
        let retargeted = match own {
            Some(_) => None,
            None => Some(
                self.retargeted(&relationships_name, &relationship, &target, journal)?
                    .ok_or_else(|| refused("its relationship's target cannot be located"))?,
            ),
        };
        self.set_part(&media, bytes.into_owned(), journal)?;
        if let Some(bytes) = retargeted {
            self.set_part(&relationships_name, bytes, journal)?;
        } else if let Some(own) = &own {
            let added = [(own.clone(), target)];
            self.add_relationships(&relationships_name, &kind, &added, false, journal)?;
        }
        self.ensure_content_types(&[(media.as_str(), new_type)], journal)?;
        if own.is_none() && self.relationships_targeting(&old)? == 0 {
            self.remove_part(&old, journal)?;
            if let Some(bytes) = self.content_types()?.without_override(&old) {
                self.set_part(content_types::PART, bytes, journal)?;
            }
        }
        Ok(())
    }

    /// How many elements of the main part, as edits left it, have a prefixed attribute
    /// whose value is `id`: every use of the relationship `id`, and possibly a few other
    /// attributes that happen to have that value, so that a relationship never reads as
    /// unshared when it is shared.
    fn relationship_users(&self, id: &str) -> Result<usize, EditError> {
        let counted =
            self.package.stream_part(&self.main, |input| {
                let mut edits: Vec<_> = self
                    .edits
                    .iter()
                    .map(|(&paragraph, xml)| {
                        (
                            self.index.paragraphs[paragraph].range.clone(),
                            xml.as_bytes(),
                        )
                    })
                    .collect();
                // Ids put inserted paragraphs after every paragraph the part had; their
                // empty ranges, at the offset they are written at, come before a range
                // that starts there, as saving writes them.
                edits.sort_by_key(|(range, _)| (range.start, range.end));
                let spliced = Spliced {
                    input,
                    edits: edits.into(),
                    position: 0,
                    pending: &[],
                };
                let mut reader = quick_xml::Reader::from_reader(BufReader::new(spliced));
                let mut buffer = Vec::new();
                let mut users = 0;
                loop {
                    match reader
                        .read_event_into(&mut buffer)
                        .map_err(io::Error::other)?
                    {
                        Event::Start(element) | Event::Empty(element) => {
                            let uses = element.attributes().with_checks(false).flatten().any(
                                |attribute| {
                                    let key: &str = attribute.key.as_ref();
                                    key.contains(':')
                                        && !key.starts_with("xmlns:")
                                        && attribute
                                            .normalized_value(XmlVersion::Implicit1_0)
                                            .is_ok_and(|value| value == id)
                                },
                            );
                            users += usize::from(uses);
                        }
                        Event::Eof => return Ok(users),
                        _ => {}
                    }
                    buffer.clear();
                }
            });
        counted.map_err(|error| EditError::UnusablePart {
            name: self.main.clone(),
            message: format!("it cannot be read: {error}"),
        })
    }
}

/// The main part as edits left it, read from the original bytes with each edited
/// paragraph in place of its range and each inserted paragraph at its offset, as saving
/// writes them. Deleted blocks are read too, which can only count more users.
struct Spliced<'a> {
    input: &'a mut dyn Read,
    /// Edited and inserted paragraphs not reached yet, in document order: the range each
    /// replaces, empty for an inserted one, and its XML.
    edits: VecDeque<(Range<usize>, &'a [u8])>,
    /// Bytes of the original part consumed so far.
    position: usize,
    /// The rest of the edited paragraph being read.
    pending: &'a [u8],
}

impl Read for Spliced<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        loop {
            if !self.pending.is_empty() {
                let count = buffer.len().min(self.pending.len());
                buffer[..count].copy_from_slice(&self.pending[..count]);
                self.pending = &self.pending[count..];
                return Ok(count);
            }
            let Some(&(ref range, xml)) = self.edits.front() else {
                let count = self.input.read(buffer)?;
                self.position += count;
                return Ok(count);
            };
            let Range { start, end } = *range;
            if start == self.position {
                skip(self.input, (end - start) as u64)?;
                self.position = end;
                self.pending = xml;
                self.edits.pop_front();
                continue;
            }
            let before = (start - self.position) as u64;
            let count = (&mut *self.input).take(before).read(buffer)?;
            if count == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            self.position += count;
            return Ok(count);
        }
    }
}
