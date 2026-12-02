//! The pictures of a block as a reader sees them, found for replacement, and the size of a
//! DrawingML picture.

use std::io;

use xot::{NameId, NamespaceId, Node, Xot};

use super::Vocabulary;
use crate::EditError;
use crate::document::Document;
use crate::document::address::Address;
use crate::document::edit::skip;
use crate::document::names::{self, FALLBACK};
use crate::document::paragraph::{ParagraphTree, Visibility};
use crate::xml::MC;

/// Namespace of VML, whose `v:imagedata` is a picture of the older kind.
const VML: &str = "urn:schemas-microsoft-com:vml";

/// What a picture shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Kind {
    /// A file inside the package, named by the relationship with this id (`r:embed`).
    Embedded(String),
    /// A file outside the package (`r:link` without `r:embed`).
    Linked,
    /// A VML picture (`v:imagedata`).
    Vml,
}

/// The size of a DrawingML picture: the extent of its frame in EMU, the share of its
/// file's width and height that its crop keeps, and whether the extent of its shape, when
/// it has one, is the same.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shown {
    pub(super) width: u64,
    pub(super) height: u64,
    pub(super) kept: (f64, f64),
    pub(super) agrees: bool,
}

/// A picture of a block: the paragraph that holds it, its position among that paragraph's
/// pictures, what it shows, whether it lies inside alternate content, whether its `a:blip`
/// names another file besides its own, and its size when it is a DrawingML picture.
pub(super) struct Located {
    pub(super) paragraph: usize,
    pub(super) local: usize,
    pub(super) kind: Kind,
    pub(super) alternate: bool,
    pub(super) other_file: bool,
    pub(super) shown: Option<Shown>,
}

impl Document {
    /// Picture `index` of the block at `address`, counted as
    /// [`Document::replace_picture`] counts them.
    ///
    /// The paragraphs no edit changed are read in one pass over the main part, one at a
    /// time; only those whose XML names a picture element are parsed.
    pub(super) fn locate_picture(
        &self,
        address: &Address,
        index: usize,
    ) -> Result<Located, EditError> {
        let paragraphs = self
            .block_paragraphs(address)
            .ok_or_else(|| EditError::NoSuchBlock {
                address: address.clone(),
            })?;
        let malformed = |message: String| EditError::MalformedBlock {
            address: address.clone(),
            message,
        };
        let searched = self.package.stream_part(&self.main, |input| {
            let mut position = 0;
            let mut count = 0;
            for id in paragraphs {
                let paragraph = &self.index.paragraphs[id];
                let original;
                let xml = match self.edits.get(&id) {
                    Some(xml) => xml.as_str(),
                    None => {
                        let range = paragraph.range.clone();
                        skip(input, (range.start - position) as u64)?;
                        let mut bytes = vec![0; range.len()];
                        input.read_exact(&mut bytes)?;
                        position = range.end;
                        original = String::from_utf8(bytes)
                            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
                        original.as_str()
                    }
                };
                if !xml.contains("blip") && !xml.contains("imagedata") {
                    continue;
                }
                let bindings = self.index.bindings(paragraph.scope);
                let mut tree = match ParagraphTree::parse(xml, &bindings, self.index.word) {
                    Ok(tree) => tree,
                    Err(message) => return Ok(Err(malformed(message))),
                };
                let visibility = Visibility {
                    hiding: &self.hiding,
                    table: paragraph.table,
                    fields: self.index.fields(id),
                };
                let names = tree.picture_names();
                let pictures = tree.pictures(&names, visibility);
                let found = pictures.len();
                if let Some((node, kind)) = pictures.into_iter().nth(index - count) {
                    let shown = match kind {
                        Kind::Embedded(_) => tree.shown(&names, node),
                        Kind::Linked | Kind::Vml => None,
                    };
                    let alternate =
                        std::iter::successors(Some(node), |&node| tree.xot.parent(node))
                            .take_while(|&node| node != tree.paragraph)
                            .any(|node| tree.name(node) == Some(tree.names.alternate_content));
                    let other_file = tree.names_other_file(&names, node);
                    return Ok(Ok(Located {
                        paragraph: id,
                        local: index - count,
                        kind,
                        alternate,
                        other_file,
                        shown,
                    }));
                }
                count += found;
            }
            Ok(Err(EditError::NoSuchPicture {
                address: address.clone(),
                index,
                count,
            }))
        });
        searched.map_err(|error| malformed(error.to_string()))?
    }
}

/// Interned names of what makes a picture, in both conformance classes where they differ.
struct PictureNames {
    /// `w:drawing`, `w:pict` and `w:object`: the elements of a run that hold pictures.
    holders: [NameId; 3],
    word: NamespaceId,
    fallback: NameId,
    blip: [NameId; 2],
    embed: [NameId; 2],
    link: [NameId; 2],
    image_data: NameId,
    blip_fill: [NameId; 2],
    picture: [NameId; 2],
    graphic_data: [NameId; 2],
    graphic: [NameId; 2],
    /// `wp:inline` and `wp:anchor`.
    frames: [NameId; 4],
    extent: [NameId; 2],
    shape: [NameId; 2],
    transform: [NameId; 2],
    ext: [NameId; 2],
    source_rect: [NameId; 2],
    cx: NameId,
    cy: NameId,
    crop: [NameId; 4],
}

impl PictureNames {
    /// The names in `xot`, whose WordprocessingML namespace is `word`.
    fn new(xot: &mut Xot, word: NamespaceId) -> Self {
        fn both(xot: &mut Xot, local: &str, uri: fn(&Vocabulary) -> &'static str) -> [NameId; 2] {
            [&Vocabulary::TRANSITIONAL, &Vocabulary::STRICT].map(|vocabulary| {
                let namespace = xot.add_namespace(uri(vocabulary));
                xot.add_name_ns(local, namespace)
            })
        }
        let a = |vocabulary: &Vocabulary| vocabulary.a;
        let pic = |vocabulary: &Vocabulary| vocabulary.pic;
        let wp = |vocabulary: &Vocabulary| vocabulary.wp;
        let r = |vocabulary: &Vocabulary| vocabulary.r;
        let holder = |xot: &mut Xot, local: &str| xot.add_name_ns(local, word);
        let mc = xot.add_namespace(MC);
        let vml = xot.add_namespace(VML);
        let [inline, anchor] = [both(xot, "inline", wp), both(xot, "anchor", wp)];
        Self {
            holders: [
                holder(xot, "drawing"),
                holder(xot, "pict"),
                holder(xot, "object"),
            ],
            word,
            fallback: xot.add_name_ns(FALLBACK, mc),
            blip: both(xot, "blip", a),
            embed: both(xot, "embed", r),
            link: both(xot, "link", r),
            image_data: xot.add_name_ns("imagedata", vml),
            blip_fill: both(xot, "blipFill", pic),
            picture: both(xot, "pic", pic),
            graphic_data: both(xot, "graphicData", a),
            graphic: both(xot, "graphic", a),
            frames: [inline[0], inline[1], anchor[0], anchor[1]],
            extent: both(xot, "extent", wp),
            shape: both(xot, "spPr", pic),
            transform: both(xot, "xfrm", a),
            ext: both(xot, "ext", a),
            source_rect: both(xot, "srcRect", a),
            cx: xot.add_name("cx"),
            cy: xot.add_name("cy"),
            crop: ["l", "t", "r", "b"].map(|side| xot.add_name(side)),
        }
    }
}

/// The elements around a DrawingML picture's `a:blip`.
struct Frame {
    /// `pic:blipFill`, which holds the crop.
    fill: Node,
    /// `pic:pic`, whose shape properties hold its extent.
    picture: Node,
    /// `wp:inline` or `wp:anchor`, whose `wp:extent` is the size it shows at.
    frame: Node,
}

impl ParagraphTree {
    fn picture_names(&mut self) -> PictureNames {
        let word = self.xot.namespace_for_name(self.names.r);
        PictureNames::new(&mut self.xot, word)
    }

    /// The pictures of the paragraph a reader sees, in document order, as
    /// [`Document::replace_picture`] counts them: the element that shows each (`a:blip`
    /// or `v:imagedata`) and what it shows.
    fn pictures(&self, picture: &PictureNames, visibility: Visibility<'_>) -> Vec<(Node, Kind)> {
        let names = &self.names;
        let paragraph_style = self.paragraph_style(visibility.hiding);
        let mut fields = visibility.fields.to_vec();
        let mut found = Vec::new();
        for node in self.walk(|name| names.hides_text(name)) {
            let name = self.name(node).expect("the walk lists elements");
            let in_run = self
                .xot
                .parent(node)
                .is_some_and(|parent| self.name(parent) == Some(names.r));
            if name == names.fld_char && in_run {
                names::step_field(
                    &mut fields,
                    self.xot.get_attribute(node, names.fld_char_type),
                );
                continue;
            }
            if !picture.holders.contains(&name) {
                continue;
            }
            let run = std::iter::successors(self.xot.parent(node), |&node| self.xot.parent(node))
                .take_while(|&node| node != self.paragraph)
                .find(|&node| self.name(node) == Some(names.r));
            let Some(run) = run else {
                continue;
            };
            if names::in_field_code(&fields) || self.run_hidden(run, visibility, paragraph_style) {
                continue;
            }
            self.collect_pictures(node, picture, &mut found);
        }
        found
    }

    /// Adds the pictures under `holder` to `found`, in document order. The fallback branch
    /// of alternate content is skipped, and so is WordprocessingML inside it, such as the
    /// content of a text box: its pictures belong to the text box.
    fn collect_pictures(
        &self,
        holder: Node,
        picture: &PictureNames,
        found: &mut Vec<(Node, Kind)>,
    ) {
        let xot = &self.xot;
        let value = |node: Node, names: &[NameId; 2]| {
            names.iter().find_map(|&name| xot.get_attribute(node, name))
        };
        let mut stack: Vec<Node> = xot.reverse_children(holder).collect();
        while let Some(node) = stack.pop() {
            let Some(name) = self.name(node) else {
                continue;
            };
            if name == picture.fallback || xot.namespace_for_name(name) == picture.word {
                continue;
            }
            if picture.blip.contains(&name) {
                if let Some(id) = value(node, &picture.embed) {
                    found.push((node, Kind::Embedded(id.to_owned())));
                } else if value(node, &picture.link).is_some() {
                    found.push((node, Kind::Linked));
                }
            } else if name == picture.image_data {
                found.push((node, Kind::Vml));
            }
            stack.extend(xot.reverse_children(node));
        }
    }

    /// Whether an element inside `blip` names a file through a relationship of its own,
    /// such as the SVG picture (`asvg:svgBlip`) that Word shows in place of the blip's
    /// file, or the layer of an artistic effect.
    fn names_other_file(&self, picture: &PictureNames, blip: Node) -> bool {
        let namespaces = picture.embed.map(|name| self.xot.namespace_for_name(name));
        self.xot
            .descendants(blip)
            .skip(1)
            .filter(|&node| self.xot.is_element(node))
            .any(|node| {
                self.xot
                    .attributes(node)
                    .iter()
                    .any(|(name, _)| namespaces.contains(&self.xot.namespace_for_name(name)))
            })
    }

    /// The frame of a DrawingML picture whose `a:blip` is `blip`: `pic:blipFill` in
    /// `pic:pic` in `a:graphicData` in `a:graphic` in `wp:inline` or `wp:anchor`. A blip
    /// anywhere else, such as the fill of a shape, has none.
    fn frame(&self, picture: &PictureNames, blip: Node) -> Option<Frame> {
        let parent = |node: Node, names: &[NameId]| {
            self.xot
                .parent(node)
                .filter(|&parent| self.name(parent).is_some_and(|name| names.contains(&name)))
        };
        let fill = parent(blip, &picture.blip_fill)?;
        let element = parent(fill, &picture.picture)?;
        let data = parent(element, &picture.graphic_data)?;
        let graphic = parent(data, &picture.graphic)?;
        let frame = parent(graphic, &picture.frames)?;
        Some(Frame {
            fill,
            picture: element,
            frame,
        })
    }

    /// The size of the DrawingML picture whose `a:blip` is `blip`; `None` when it has no
    /// frame, its extent does not read as two positive numbers, or its crop keeps nothing.
    fn shown(&self, picture: &PictureNames, blip: Node) -> Option<Shown> {
        let frame = self.frame(picture, blip)?;
        let extent = self.child_of(frame.frame, &picture.extent)?;
        let number = |element, name| {
            self.xot
                .get_attribute(element, name)?
                .trim()
                .parse::<u64>()
                .ok()
                .filter(|&number| number > 0)
        };
        let (width, height) = (number(extent, picture.cx)?, number(extent, picture.cy)?);
        let agrees = self.shape_extent(picture, &frame).is_none_or(|ext| {
            number(ext, picture.cx) == Some(width) && number(ext, picture.cy) == Some(height)
        });
        let kept = match self.child_of(frame.fill, &picture.source_rect) {
            None => (1.0, 1.0),
            Some(rectangle) => {
                let [l, t, r, b] = picture.crop.map(|side| {
                    self.xot
                        .get_attribute(rectangle, side)
                        .map_or(Some(0.0), percentage)
                });
                (1.0 - l? - r?, 1.0 - t? - b?)
            }
        };
        let usable = |share: f64| share.is_finite() && share > 0.0;
        (usable(kept.0) && usable(kept.1)).then_some(Shown {
            width,
            height,
            kept,
            agrees,
        })
    }

    /// The extent of a DrawingML picture's shape: `a:ext` in `a:xfrm` in `pic:spPr`.
    fn shape_extent(&self, picture: &PictureNames, frame: &Frame) -> Option<Node> {
        self.child_of(frame.picture, &picture.shape)
            .and_then(|shape| self.child_of(shape, &picture.transform))
            .and_then(|transform| self.child_of(transform, &picture.ext))
    }

    /// Changes picture `local` of the paragraph, as [`ParagraphTree::pictures`] counts
    /// them: gives a DrawingML picture the height `height` in EMU, on the extent of its
    /// frame and of its shape, and points its `a:blip` at `relationship`. Returns whether
    /// the paragraph has that picture, with a frame when a height is given.
    pub(super) fn update_picture(
        &mut self,
        local: usize,
        height: Option<u64>,
        relationship: Option<&str>,
        visibility: Visibility<'_>,
    ) -> bool {
        let names = self.picture_names();
        let Some(&(blip, _)) = self.pictures(&names, visibility).get(local) else {
            return false;
        };
        if let Some(relationship) = relationship {
            let Some(embed) = names
                .embed
                .into_iter()
                .find(|&name| self.xot.get_attribute(blip, name).is_some())
            else {
                return false;
            };
            self.xot.set_attribute(blip, embed, relationship);
        }
        let Some(height) = height else {
            return true;
        };
        let Some(frame) = self.frame(&names, blip) else {
            return false;
        };
        let extent = self.child_of(frame.frame, &names.extent);
        let ext = self.shape_extent(&names, &frame);
        for element in [extent, ext].into_iter().flatten() {
            self.xot
                .set_attribute(element, names.cy, height.to_string());
        }
        true
    }

    /// The first child element of `node` with one of `names`.
    fn child_of(&self, node: Node, names: &[NameId]) -> Option<Node> {
        self.xot
            .children(node)
            .find(|&child| self.name(child).is_some_and(|name| names.contains(&name)))
    }
}

/// A crop offset as a share of the whole: thousandths of a percent in transitional
/// DrawingML (`25000`), a percentage in strict (`25%`).
fn percentage(value: &str) -> Option<f64> {
    let value = value.trim();
    match value.strip_suffix('%') {
        Some(percent) => percent.parse::<f64>().ok().map(|share| share / 100.0),
        None => value
            .parse::<i64>()
            .ok()
            .map(|share| share as f64 / 100_000.0),
    }
}
