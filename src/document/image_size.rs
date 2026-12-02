//! The size of a picture, read from the header of its file without decoding a pixel: PNG
//! (`IHDR` and `pHYs`), JPEG (the frame header and the JFIF density) and GIF (the logical
//! screen). A file names its resolution or is taken at 96 DPI, as Word takes it.

use crate::EditError;

/// The largest extent DrawingML holds, in EMU (`ST_PositiveCoordinate`).
pub(super) const MAX_EXTENT: u64 = 27_273_042_316_900;

/// EMU in a point.
const EMU_PER_POINT: f64 = 12_700.0;
/// EMU in an inch, a centimetre and a metre: the units a header gives its density in.
const EMU_PER_INCH: u64 = 914_400;
const EMU_PER_CENTIMETRE: u64 = 360_000;
const EMU_PER_METRE: u64 = 36_000_000;

const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG_SIGNATURE: &[u8] = b"\xff\xd8\xff";

/// A picture format docxee writes into a document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Format {
    Png,
    Jpeg,
    Gif,
}

impl Format {
    /// Extension of a media part in this format, as Word names them.
    pub(super) fn extension(self) -> &'static str {
        match self {
            Self::Png => "png",
            Self::Jpeg => "jpeg",
            Self::Gif => "gif",
        }
    }

    /// Content type of a media part in this format.
    pub(super) fn content_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Png => "PNG",
            Self::Jpeg => "JPEG",
            Self::Gif => "GIF",
        }
    }
}

/// What a picture's header says: its format, its size in pixels and its resolution.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Header {
    pub(super) format: Format,
    width: u32,
    height: u32,
    density: Density,
}

impl Header {
    /// Reads the header of a PNG, JPEG or GIF file.
    ///
    /// Bytes without any of their signatures are [`EditError::UnsupportedPicture`]; bytes
    /// with one whose header does not parse, or names a size of zero, are
    /// [`EditError::MalformedPicture`].
    pub(super) fn read(bytes: &[u8]) -> Result<Self, EditError> {
        let format = if bytes.starts_with(PNG_SIGNATURE) {
            Format::Png
        } else if bytes.starts_with(JPEG_SIGNATURE) {
            Format::Jpeg
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Format::Gif
        } else {
            return Err(EditError::UnsupportedPicture);
        };
        let read = match format {
            Format::Png => png(bytes),
            Format::Jpeg => jpeg(bytes),
            Format::Gif => gif(bytes),
        };
        let (width, height, density) = read.map_err(|message| EditError::MalformedPicture {
            message: format!("a {} file {message}", format.name()),
        })?;
        if width == 0 || height == 0 {
            return Err(EditError::MalformedPicture {
                message: format!(
                    "a {} file whose header gives a size of {width} by {height} pixels",
                    format.name()
                ),
            });
        }
        Ok(Self {
            format,
            width,
            height,
            density,
        })
    }

    /// Height over width as the picture shows: its pixels at its resolution on each axis.
    pub(super) fn aspect(&self) -> f64 {
        let Density { x, y, .. } = self.density;
        (f64::from(self.height) * f64::from(x)) / (f64::from(self.width) * f64::from(y))
    }

    /// The extent to show the picture at, in EMU: `width` points wide with the height
    /// following the aspect ratio, or its pixels at its resolution when no width is given.
    pub(super) fn extent(&self, width: Option<f64>) -> Result<(u64, u64), EditError> {
        let Some(points) = width else {
            let Density { unit, x, y } = self.density;
            return Ok((
                in_range(emu(self.width, unit, x), "wide")?,
                in_range(emu(self.height, unit, y), "high")?,
            ));
        };
        if !(points.is_finite() && points > 0.0) {
            return Err(EditError::InvalidPictureSize {
                message: format!("a width of {points} points is not a positive number"),
            });
        }
        let cx = in_range((points * EMU_PER_POINT).round(), "wide")?;
        let cy = in_range((cx as f64 * self.aspect()).round(), "high")?;
        Ok((cx, cy))
    }

    /// The height in EMU of a box `width` EMU wide that shows the picture without
    /// stretching it, when a crop keeps the share `kept` of its width and its height.
    pub(super) fn height_for(&self, width: u64, kept: (f64, f64)) -> Result<u64, EditError> {
        in_range(
            (width as f64 * self.aspect() * kept.1 / kept.0).round(),
            "high",
        )
    }
}

/// Pixels per unit on each axis, and the unit in EMU.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Density {
    unit: u64,
    x: u32,
    y: u32,
}

impl Density {
    /// 96 pixels per inch, which Word takes when a file names no resolution.
    const DEFAULT: Self = Self {
        unit: EMU_PER_INCH,
        x: 96,
        y: 96,
    };

    /// A density a header names, or the default when it names zero on an axis.
    fn named(unit: u64, x: u32, y: u32) -> Self {
        if x == 0 || y == 0 {
            Self::DEFAULT
        } else {
            Self { unit, x, y }
        }
    }
}

/// `pixels` at `per_unit` pixels per `unit` EMU, rounded to the nearest EMU.
fn emu(pixels: u32, unit: u64, per_unit: u32) -> f64 {
    (f64::from(pixels) * unit as f64 / f64::from(per_unit)).round()
}

/// A length in EMU, refused unless DrawingML can hold it.
fn in_range(emu: f64, dimension: &str) -> Result<u64, EditError> {
    if (1.0..=MAX_EXTENT as f64).contains(&emu) {
        return Ok(emu as u64);
    }
    Err(EditError::InvalidPictureSize {
        message: format!(
            "it would be {emu} EMU {dimension}, and DrawingML holds 1 to {MAX_EXTENT}"
        ),
    })
}

/// Width, height and density of a PNG file: `IHDR` must be the first chunk, and a `pHYs`
/// in metres before the first `IDAT` names the density.
fn png(bytes: &[u8]) -> Result<(u32, u32, Density), String> {
    let mut chunks = Chunks {
        bytes,
        at: PNG_SIGNATURE.len(),
    };
    let (kind, header) = chunks.next().ok_or("whose first chunk is cut short")??;
    if kind != *b"IHDR" || header.len() != 13 {
        return Err("that does not start with a header chunk (IHDR)".to_owned());
    }
    let (width, height) = (be32(&header[0..4]), be32(&header[4..8]));
    if width > i32::MAX as u32 || height > i32::MAX as u32 {
        return Err(format!(
            "whose header gives a size of {width} by {height} pixels, more than PNG allows"
        ));
    }
    let mut density = Density::DEFAULT;
    loop {
        let (kind, data) = chunks
            .next()
            .ok_or("that ends before its image data (IDAT)")??;
        match &kind {
            b"pHYs" if data.len() == 9 && data[8] == 1 => {
                density = Density::named(EMU_PER_METRE, be32(&data[0..4]), be32(&data[4..8]));
            }
            b"IDAT" => return Ok((width, height, density)),
            b"IEND" => return Err("that ends before its image data (IDAT)".to_owned()),
            _ => {}
        }
    }
}

/// The chunks of a PNG file after its signature: type and data, or an error for one that
/// runs past the end of the file.
struct Chunks<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Iterator for Chunks<'a> {
    type Item = Result<([u8; 4], &'a [u8]), String>;

    fn next(&mut self) -> Option<Self::Item> {
        let rest = self.bytes.get(self.at..)?;
        if rest.is_empty() {
            return None;
        }
        let cut_short = || Err("with a chunk cut short".to_owned());
        let Some(header) = rest.get(..8) else {
            return Some(cut_short());
        };
        let length = be32(&header[0..4]) as usize;
        let kind: [u8; 4] = header[4..8].try_into().expect("four bytes");
        // Data, then a four-byte checksum.
        let Some(data) = rest.get(8..).and_then(|after| after.get(..length)) else {
            return Some(cut_short());
        };
        if rest.len() - 8 - length < 4 {
            return Some(cut_short());
        }
        self.at += 8 + length + 4;
        Some(Ok((kind, data)))
    }
}

/// Width, height and density of a JPEG file: segments are walked to the first frame
/// header (`SOF`), and a JFIF segment before it names the density.
fn jpeg(bytes: &[u8]) -> Result<(u32, u32, Density), String> {
    let cut_short = || "that ends before its frame header".to_owned();
    let mut density = Density::DEFAULT;
    let mut jfif_seen = false;
    // After the start of image marker.
    let mut at = 2;
    loop {
        if *bytes.get(at).ok_or_else(cut_short)? != 0xff {
            return Err("with data where a marker belongs".to_owned());
        }
        // A marker may be preceded by any number of fill bytes.
        while bytes.get(at) == Some(&0xff) {
            at += 1;
        }
        let marker = *bytes.get(at).ok_or_else(cut_short)?;
        at += 1;
        match marker {
            // Markers without a segment: start of image, temporary, restart.
            0xd8 | 0x01 | 0xd0..=0xd7 => continue,
            0xd9 | 0xda => return Err("with no frame header before its image data".to_owned()),
            _ => {}
        }
        let length = usize::from(be16(bytes.get(at..at + 2).ok_or_else(cut_short)?));
        if length < 2 {
            return Err(format!("with a segment of length {length}"));
        }
        let segment = bytes.get(at + 2..at + length).ok_or_else(cut_short)?;
        match marker {
            // Frame headers; 0xc4, 0xc8 and 0xcc are tables and a reserved marker.
            0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => {
                if segment.len() < 5 {
                    return Err("with a frame header cut short".to_owned());
                }
                let height = u32::from(be16(&segment[1..3]));
                let width = u32::from(be16(&segment[3..5]));
                return Ok((width, height, density));
            }
            0xe0 if !jfif_seen && segment.len() >= 12 && segment.starts_with(b"JFIF\0") => {
                jfif_seen = true;
                let (x, y) = (
                    u32::from(be16(&segment[8..10])),
                    u32::from(be16(&segment[10..12])),
                );
                density = match segment[7] {
                    1 => Density::named(EMU_PER_INCH, x, y),
                    2 => Density::named(EMU_PER_CENTIMETRE, x, y),
                    _ => Density::DEFAULT,
                };
            }
            _ => {}
        }
        at += length;
    }
}

/// Width and height of a GIF file: its logical screen. GIF names no resolution.
fn gif(bytes: &[u8]) -> Result<(u32, u32, Density), String> {
    let screen = bytes
        .get(6..10)
        .ok_or("whose logical screen descriptor is cut short")?;
    let width = u32::from(u16::from_le_bytes([screen[0], screen[1]]));
    let height = u32::from(u16::from_le_bytes([screen[2], screen[3]]));
    Ok((width, height, Density::DEFAULT))
}

fn be32(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("four bytes"))
}

fn be16(bytes: &[u8]) -> u16 {
    u16::from_be_bytes(bytes.try_into().expect("two bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG of `width` by `height` pixels with a `pHYs` chunk when `density` is given, and
    /// an empty `IDAT`: the header is all that is read. Checksums are left zero.
    fn png_file(width: u32, height: u32, density: Option<(u32, u32, u8)>) -> Vec<u8> {
        let mut bytes = PNG_SIGNATURE.to_vec();
        let mut chunk = |kind: &[u8], data: &[u8]| {
            bytes.extend_from_slice(&(data.len() as u32).to_be_bytes());
            bytes.extend_from_slice(kind);
            bytes.extend_from_slice(data);
            bytes.extend_from_slice(&[0; 4]);
        };
        let mut header = Vec::new();
        header.extend_from_slice(&width.to_be_bytes());
        header.extend_from_slice(&height.to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        chunk(b"IHDR", &header);
        if let Some((x, y, unit)) = density {
            let mut data = Vec::new();
            data.extend_from_slice(&x.to_be_bytes());
            data.extend_from_slice(&y.to_be_bytes());
            data.push(unit);
            chunk(b"pHYs", &data);
        }
        chunk(b"IDAT", &[]);
        chunk(b"IEND", &[]);
        bytes
    }

    /// A JPEG with an optional JFIF segment, an unrelated segment and a frame header.
    fn jpeg_file(width: u16, height: u16, jfif: Option<(u8, u16, u16)>) -> Vec<u8> {
        let mut bytes = vec![0xff, 0xd8];
        if let Some((units, x, y)) = jfif {
            bytes.extend_from_slice(&[0xff, 0xe0, 0, 16]);
            bytes.extend_from_slice(b"JFIF\0\x01\x02");
            bytes.push(units);
            bytes.extend_from_slice(&x.to_be_bytes());
            bytes.extend_from_slice(&y.to_be_bytes());
            bytes.extend_from_slice(&[0, 0]);
        }
        // A comment, then fill bytes before the frame header.
        bytes.extend_from_slice(&[0xff, 0xfe, 0, 4, b'h', b'i', 0xff]);
        bytes.extend_from_slice(&[0xff, 0xc0, 0, 11, 8]);
        bytes.extend_from_slice(&height.to_be_bytes());
        bytes.extend_from_slice(&width.to_be_bytes());
        bytes.extend_from_slice(&[1, 1, 0x11, 0]);
        bytes.extend_from_slice(&[0xff, 0xd9]);
        bytes
    }

    fn extent(bytes: &[u8]) -> (u64, u64) {
        Header::read(bytes)
            .expect("reads")
            .extent(None)
            .expect("in range")
    }

    /// The size a picture shows at comes from its pixels and its resolution: 96 DPI when
    /// it names none, the density of `pHYs` in metres or of JFIF in inches or centimetres
    /// otherwise, each axis on its own.
    #[test]
    fn the_extent_follows_pixels_and_resolution() {
        // 96 pixels at 96 DPI are an inch.
        assert_eq!(extent(&png_file(96, 48, None)), (914_400, 457_200));
        // 3780 pixels per metre in x (about 96 DPI), 7560 in y.
        assert_eq!(
            extent(&png_file(378, 378, Some((3780, 7560, 1)))),
            (3_600_000, 1_800_000)
        );
        // A density of unknown unit names an aspect only, and zero names nothing.
        assert_eq!(
            extent(&png_file(96, 96, Some((1, 2, 0)))),
            (914_400, 914_400)
        );
        assert_eq!(
            extent(&png_file(96, 96, Some((0, 0, 1)))),
            (914_400, 914_400)
        );
        assert_eq!(
            extent(&jpeg_file(300, 150, Some((1, 300, 300)))),
            (914_400, 457_200)
        );
        assert_eq!(
            extent(&jpeg_file(100, 100, Some((2, 100, 50)))),
            (360_000, 720_000)
        );
        assert_eq!(extent(&jpeg_file(96, 96, None)), (914_400, 914_400));
        assert_eq!(
            extent(&jpeg_file(96, 96, Some((0, 1, 1)))),
            (914_400, 914_400)
        );
        let gif = [b"GIF89a".as_slice(), &[192, 0, 96, 0, 0, 0, 0]].concat();
        assert_eq!(extent(&gif), (1_828_800, 914_400));
    }

    /// Huffman and arithmetic tables and the reserved `JPG` marker share the range of the
    /// frame headers' markers but carry no size; a size is read from the frame header that
    /// follows them.
    #[test]
    fn tables_before_the_frame_header_carry_no_size() {
        let mut bytes = vec![0xff, 0xd8];
        for marker in [0xc4, 0xc8, 0xcc] {
            // Read as a frame header, each would make the picture 1 by 1 pixel.
            bytes.extend_from_slice(&[0xff, marker, 0, 7, 8, 0, 1, 0, 1]);
        }
        bytes.extend_from_slice(&[0xff, 0xc0, 0, 11, 8, 0, 150, 1, 44, 1, 1, 0x11, 0]);
        bytes.extend_from_slice(&[0xff, 0xd9]);
        // 300 by 150 pixels at 96 DPI.
        assert_eq!(extent(&bytes), (2_857_500, 1_428_750));
    }

    /// A width in points sets the extent; the height follows the shown aspect ratio, which
    /// a non-square density changes.
    #[test]
    fn a_width_scales_the_height_by_the_shown_aspect_ratio() {
        let header = Header::read(&png_file(200, 100, None)).expect("reads");
        assert_eq!(header.extent(Some(72.0)), Ok((914_400, 457_200)));
        let tall_pixels = Header::read(&png_file(100, 100, Some((2000, 1000, 1)))).expect("reads");
        assert_eq!(tall_pixels.extent(Some(10.0)), Ok((127_000, 254_000)));
        for width in [0.0, -1.0, f64::NAN, f64::INFINITY, 3e12] {
            assert!(
                matches!(
                    header.extent(Some(width)),
                    Err(EditError::InvalidPictureSize { .. })
                ),
                "{width}"
            );
        }
        // So narrow that it rounds to no height at all.
        let strip = Header::read(&png_file(1_000_000, 1, None)).expect("reads");
        assert!(matches!(
            strip.extent(Some(1.0)),
            Err(EditError::InvalidPictureSize { .. })
        ));
    }

    /// A header that names an absurd density makes a size DrawingML cannot hold; it is
    /// refused instead of written.
    #[test]
    fn an_extent_out_of_range_is_refused() {
        let sparse = png_file(i32::MAX as u32, 1, Some((1, 1, 1)));
        assert!(matches!(
            Header::read(&sparse).expect("reads").extent(None),
            Err(EditError::InvalidPictureSize { .. })
        ));
        let dense = png_file(1, 1, Some((u32::MAX, u32::MAX, 1)));
        assert!(matches!(
            Header::read(&dense).expect("reads").extent(None),
            Err(EditError::InvalidPictureSize { .. })
        ));
    }

    /// Bytes that carry a signature but no header behind it are malformed, not a picture
    /// of some default size.
    #[test]
    fn broken_headers_are_malformed_and_unknown_formats_unsupported() {
        let png = png_file(10, 10, None);
        let jpeg = jpeg_file(10, 10, Some((1, 72, 72)));
        let mut lying_png = png.clone();
        // The IHDR chunk claims more data than the file holds.
        lying_png[8..12].copy_from_slice(&u32::MAX.to_be_bytes());
        let mut zero_jpeg = jpeg.clone();
        // The frame header's height and width, before the end of image marker.
        let frame = zero_jpeg.len() - 2 - 13;
        zero_jpeg[frame + 5..frame + 9].fill(0);
        let mut short_segment = jpeg.clone();
        short_segment[4..6].copy_from_slice(&[0, 1]);
        let malformed = [
            png[..20].to_vec(),
            png[..33].to_vec(),
            lying_png,
            png_file(0, 10, None),
            png_file(u32::MAX, 1, None),
            [&png[..8], &png[33..]].concat(),
            jpeg[..3].to_vec(),
            jpeg[..jpeg.len() - 12].to_vec(),
            zero_jpeg,
            short_segment,
            vec![0xff, 0xd8, 0xff, 0xda, 0, 2],
            b"GIF89a\x01".to_vec(),
            b"GIF87a\0\0\x05\0".to_vec(),
        ];
        for bytes in malformed {
            assert!(
                matches!(
                    Header::read(&bytes),
                    Err(EditError::MalformedPicture { .. })
                ),
                "{bytes:?}"
            );
        }
        for bytes in [
            b"".as_slice(),
            b"BM\x00\x00",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"RIFF\0\0\0\0WEBPVP8 ",
            b"\x89PNG\r\n",
        ] {
            assert_eq!(Header::read(bytes), Err(EditError::UnsupportedPicture));
        }
    }
}
