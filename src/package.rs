mod directory;

use std::collections::HashSet;
use std::io::{self, Cursor, Read, Write};
use std::iter::FusedIterator;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::error::ArchiveError;
use crate::{Limits, OpenError, ReadError, SaveError};

/// An OPC package (the ZIP container of a DOCX file) held as its original bytes.
///
/// Opening reads only the archive directory, within [`Limits`]; a part is decompressed
/// when it is read. Saving writes the entries in their original order; an entry that was
/// not replaced is copied from the source archive without decompressing it, so its
/// compressed bytes, compression method, CRC, timestamp, name and extra fields stay as they
/// were, and the archive comment is kept. Local headers are written anew from the central
/// directory, which drops data descriptors, and bytes outside the entries (such as data
/// prepended to the archive) are not carried over.
///
/// ```
/// # fn run(bytes: Vec<u8>) -> Result<(), Box<dyn std::error::Error>> {
/// let package = docxee::Package::open(bytes)?;
/// let content_types = package.read_part("[Content_Types].xml")?;
/// let copy = package.save()?;
/// # Ok(()) }
/// ```
#[derive(Debug, Clone)]
pub struct Package {
    source: Vec<u8>,
    directory: Directory,
}

/// The entries of an archive as its directory declares them, read within [`Limits`].
#[derive(Debug, Clone)]
pub(crate) struct Directory {
    entries: Vec<Entry>,
    /// Sum of the decompressed sizes the archive declares.
    total: u64,
}

/// The parts of a package, read from archive bytes that someone else holds: a [`Package`]
/// lends its own, and text extraction borrows the caller's without copying them.
#[derive(Clone, Copy)]
pub(crate) struct Archive<'a> {
    source: &'a [u8],
    directory: &'a Directory,
}

#[derive(Debug, Clone)]
struct Entry {
    name: String,
    /// Position of the entry in the source archive.
    index: usize,
    /// Decompressed size the archive declares.
    size: u64,
    is_dir: bool,
}

impl Package {
    /// Opens a package with the default [`Limits`].
    ///
    /// The package keeps the bytes it is given: pass a `Vec<u8>` to hand them over without
    /// a copy.
    pub fn open(bytes: impl Into<Vec<u8>>) -> Result<Self, OpenError> {
        Self::open_with_limits(bytes, &Limits::default())
    }

    /// Opens a package, refusing it as soon as it breaks one of `limits`.
    ///
    /// The part count and every declared part size are checked against the archive
    /// directory; no entry is decompressed.
    pub fn open_with_limits(bytes: impl Into<Vec<u8>>, limits: &Limits) -> Result<Self, OpenError> {
        let source = bytes.into();
        let directory = Directory::read(&source, limits)?;
        Ok(Self { source, directory })
    }

    /// Names of the parts in archive order, without a leading `/`.
    pub fn part_names(&self) -> PartNames<'_> {
        PartNames {
            entries: self.directory.entries.iter(),
        }
    }

    /// Decompresses a part and returns its bytes exactly as the archive holds them.
    ///
    /// The name may start with `/`; it is matched ignoring ASCII case, as OPC part names are.
    /// Decompression stops one byte past the size the archive declares, so a header that
    /// understates the size cannot make it exceed the limit checked on open.
    pub fn read_part(&self, name: &str) -> Result<Vec<u8>, ReadError> {
        self.archive().read_part(name)
    }

    /// Writes the package back, every entry copied from the source archive as the type's
    /// documentation describes.
    pub fn save(&self) -> Result<Vec<u8>, SaveError> {
        self.save_with(Vec::new())
    }

    /// The parts of the package, read from the bytes it holds.
    pub(crate) fn archive(&self) -> Archive<'_> {
        Archive {
            source: &self.source,
            directory: &self.directory,
        }
    }

    /// Canonical name of a part: the spelling the archive uses.
    pub(crate) fn canonical_name(&self, name: &str) -> Option<&str> {
        self.archive().canonical_name(name)
    }

    /// Writes the package back with `parts` written anew or left out; every other entry is
    /// copied without recompression.
    ///
    /// A part the package has, matched ignoring ASCII case, is written in its place in
    /// the archive under its own spelling, keeping its time and permissions, or left out
    /// when its content is [`Content::Removed`]. A name the package lacks is a new part,
    /// written after the last entry in the order given and dated 1980-01-01, as Word dates
    /// its parts; a removed one is not written. Every written part is deflated. New names
    /// must differ from each other in more than case.
    pub(crate) fn save_with(
        &self,
        mut parts: Vec<(&str, Content<'_>)>,
    ) -> Result<Vec<u8>, SaveError> {
        let mut archive =
            ZipArchive::new(Cursor::new(self.source.as_slice())).map_err(ArchiveError::zip)?;
        // Room for a main part that compresses a little worse than before, and for the
        // parts held in memory: a buffer that has to grow doubles and holds the old copy
        // while it does.
        let held: usize = parts.iter().map(|(_, content)| content.len()).sum();
        let capacity = self.source.len() + self.source.len() / 16 + held + 64 * 1024;
        let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(capacity)));
        writer
            .set_raw_comment(archive.comment().into())
            .map_err(ArchiveError::zip)?;
        for entry in &self.directory.entries {
            let source = archive
                .by_index_raw(entry.index)
                .map_err(ArchiveError::zip)?;
            let replaced = parts.iter().position(|(name, _)| {
                !entry.is_dir
                    && entry
                        .name
                        .eq_ignore_ascii_case(name.trim_start_matches('/'))
            });
            let Some(at) = replaced else {
                writer.raw_copy_file(source).map_err(ArchiveError::zip)?;
                continue;
            };
            let (_, content) = parts.remove(at);
            if matches!(content, Content::Removed) {
                continue;
            }
            let mut options = deflated();
            if let Some(time) = source.last_modified() {
                options = options.last_modified_time(time);
            }
            if let Some(mode) = source.unix_mode() {
                options = options.unix_permissions(mode);
            }
            drop(source);
            writer
                .start_file(entry.name.as_str(), options)
                .map_err(ArchiveError::zip)?;
            content.write(&mut writer).map_err(ArchiveError::io)?;
        }
        debug_assert!(
            parts
                .iter()
                .enumerate()
                .all(|(index, (name, _))| parts[..index]
                    .iter()
                    .all(|(other, _)| !other.eq_ignore_ascii_case(name))),
            "new part names differ in more than case"
        );
        for (name, content) in parts {
            if matches!(content, Content::Removed) {
                continue;
            }
            writer
                .start_file(name.trim_start_matches('/'), deflated())
                .map_err(ArchiveError::zip)?;
            content.write(&mut writer).map_err(ArchiveError::io)?;
        }
        let output = writer.finish().map_err(ArchiveError::zip)?;
        Ok(output.into_inner())
    }

    /// Streams a part through `read`; see [`Archive::stream_part`].
    pub(crate) fn stream_part<T>(
        &self,
        name: &str,
        read: impl FnOnce(&mut dyn Read) -> io::Result<T>,
    ) -> Result<T, ArchiveError> {
        self.archive().stream_part(name, read)
    }

    /// Decompressed size the archive declares for a part.
    pub(crate) fn declared_size(&self, name: &str) -> Option<u64> {
        self.archive().declared_size(name)
    }

    /// Number of entries, directories included, as [`Limits::max_parts`] counts them.
    pub(crate) fn entry_count(&self) -> usize {
        self.directory.entries.len()
    }

    /// Sum of the decompressed sizes the archive declares, as
    /// [`Limits::max_total_bytes`] counts it.
    pub(crate) fn declared_total(&self) -> u64 {
        self.directory.total
    }
}

impl Directory {
    /// Reads the directory of the archive in `source` without decompressing any entry,
    /// refusing it as soon as it breaks one of `limits` or lists a name twice.
    pub(crate) fn read(source: &[u8], limits: &Limits) -> Result<Self, OpenError> {
        let too_many = |count: usize| OpenError::TooManyParts {
            count,
            limit: limits.max_parts(),
        };
        // The ZIP reader parses every directory record before it can be asked how many
        // there are, so the count the end records declare is checked first.
        if let Some(declared) = directory::declared_entries(source)
            && declared > limits.max_parts() as u64
        {
            return Err(too_many(usize::try_from(declared).unwrap_or(usize::MAX)));
        }
        let mut archive = ZipArchive::new(Cursor::new(source)).map_err(ArchiveError::zip)?;
        let count = archive.len();
        if count > limits.max_parts() {
            return Err(too_many(count));
        }
        // The ZIP reader keys entries by name, so an exact repeat hides one entry, and it
        // reads only as many records as the end record declares. Counting the records in
        // the directory exposes both.
        let records = directory::count_records(source, archive.central_directory_start());
        if archive.has_duplicate_names() || records != count {
            return Err(OpenError::DuplicateEntries {
                listed: records.max(count),
                distinct: count,
            });
        }
        let (entries, total) = read_directory(&mut archive, limits)?;
        Ok(Self { entries, total })
    }

    /// Lends the parts of the archive in `source`, whose directory this is.
    pub(crate) fn over<'a>(&'a self, source: &'a [u8]) -> Archive<'a> {
        Archive {
            source,
            directory: self,
        }
    }
}

impl<'a> Archive<'a> {
    /// Decompresses a part; see [`Package::read_part`].
    pub(crate) fn read_part(self, name: &str) -> Result<Vec<u8>, ReadError> {
        let entry = self.entry(name).ok_or_else(|| ReadError::MissingPart {
            name: name.to_owned(),
        })?;
        self.read_entry(entry)
            .map_err(|error| ReadError::CorruptPart {
                name: entry.name.clone(),
                error,
            })
    }

    /// Canonical name of a part: the spelling the archive uses.
    pub(crate) fn canonical_name(self, name: &str) -> Option<&'a str> {
        self.entry(name).map(|entry| entry.name.as_str())
    }

    fn entry(self, name: &str) -> Option<&'a Entry> {
        let name = name.trim_start_matches('/');
        let parts = || self.directory.entries.iter().filter(|entry| !entry.is_dir);
        parts()
            .find(|entry| entry.name == name)
            .or_else(|| parts().find(|entry| entry.name.eq_ignore_ascii_case(name)))
    }

    fn read_entry(self, entry: &Entry) -> Result<Vec<u8>, ArchiveError> {
        let mut archive = ZipArchive::new(Cursor::new(self.source)).map_err(ArchiveError::zip)?;
        let reader = archive.by_index(entry.index).map_err(ArchiveError::zip)?;
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
        reader
            .take(entry.size.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(ArchiveError::io)?;
        if bytes.len() as u64 != entry.size {
            return Err(ArchiveError::io(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "decompresses to {} bytes, {} declared",
                    bytes.len(),
                    entry.size
                ),
            )));
        }
        Ok(bytes)
    }

    /// Streams a part through `read`. The stream stops one byte past the declared size;
    /// a caller that reads to the end compares what it read with [`Archive::declared_size`],
    /// and the decompressor checks the checksum when the end is reached.
    pub(crate) fn stream_part<T>(
        self,
        name: &str,
        read: impl FnOnce(&mut dyn Read) -> io::Result<T>,
    ) -> Result<T, ArchiveError> {
        let entry = self.entry(name).ok_or_else(|| {
            ArchiveError::io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("part {name} is missing"),
            ))
        })?;
        let mut archive = ZipArchive::new(Cursor::new(self.source)).map_err(ArchiveError::zip)?;
        let mut reader = archive
            .by_index(entry.index)
            .map_err(ArchiveError::zip)?
            .take(entry.size.saturating_add(1));
        read(&mut reader).map_err(ArchiveError::io)
    }

    /// Decompressed size the archive declares for a part.
    pub(crate) fn declared_size(self, name: &str) -> Option<u64> {
        self.entry(name).map(|entry| entry.size)
    }
}

/// Names of the parts of a package, in archive order; see [`Package::part_names`].
#[derive(Debug, Clone)]
pub struct PartNames<'a> {
    entries: std::slice::Iter<'a, Entry>,
}

impl<'a> Iterator for PartNames<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        self.entries
            .find(|entry| !entry.is_dir)
            .map(|entry| entry.name.as_str())
    }
}

impl DoubleEndedIterator for PartNames<'_> {
    fn next_back(&mut self) -> Option<Self::Item> {
        self.entries
            .rfind(|entry| !entry.is_dir)
            .map(|entry| entry.name.as_str())
    }
}

impl FusedIterator for PartNames<'_> {}

/// What saving writes as a part; see `Package::save_with`.
pub(crate) enum Content<'a> {
    /// The part's bytes, held in memory.
    Bytes(&'a [u8]),
    /// Writes the part's bytes as a stream, for a part too large to hold.
    Stream(Box<StreamPart<'a>>),
    /// Nothing: the part is left out of the archive.
    Removed,
}

/// Writes the bytes of a streamed part.
pub(crate) type StreamPart<'a> = dyn FnOnce(&mut dyn Write) -> io::Result<()> + 'a;

impl Content<'_> {
    /// Bytes held in memory, or zero for a stream or a removed part.
    fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::Stream(_) | Self::Removed => 0,
        }
    }

    fn write(self, out: &mut dyn Write) -> io::Result<()> {
        match self {
            Self::Bytes(bytes) => out.write_all(bytes),
            Self::Stream(write) => write(out),
            Self::Removed => Ok(()),
        }
    }
}

/// Options of a part written anew: deflated, dated 1980-01-01. The date is set rather
/// than left to `zip`, whose default becomes the current time when another crate in the
/// build turns on its `time` feature.
pub(crate) fn deflated() -> SimpleFileOptions {
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
}

/// Reads names and declared sizes of all entries without decompressing any of them, and
/// the sum of the sizes.
fn read_directory(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &Limits,
) -> Result<(Vec<Entry>, u64), OpenError> {
    let mut entries = Vec::with_capacity(archive.len());
    let mut seen = HashSet::with_capacity(archive.len());
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(ArchiveError::zip)?;
        let name = entry.name().map_err(ArchiveError::zip)?.into_owned();
        let size = entry.size();
        if size > limits.max_part_bytes() {
            return Err(OpenError::PartTooLarge {
                name,
                size,
                limit: limits.max_part_bytes(),
            });
        }
        total = total.saturating_add(size);
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(OpenError::DuplicatePart { name });
        }
        entries.push(Entry {
            name,
            index,
            size,
            is_dir: entry.is_dir(),
        });
    }
    if total > limits.max_total_bytes() {
        return Err(OpenError::PackageTooLarge {
            size: total,
            limit: limits.max_total_bytes(),
        });
    }
    Ok((entries, total))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An archive whose entries carry a time and permissions that a written part must
    /// keep, one of them stored rather than deflated.
    fn archive() -> Vec<u8> {
        let time = DateTime::from_date_and_time(2026, 12, 2, 10, 30, 0).expect("a valid time");
        let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, method, content) in [
            ("[Content_Types].xml", CompressionMethod::Deflated, "types"),
            ("word/document.xml", CompressionMethod::Deflated, "document"),
            ("docProps/app.xml", CompressionMethod::Stored, "app"),
        ] {
            let options = SimpleFileOptions::default()
                .compression_method(method)
                .last_modified_time(time)
                .unix_permissions(0o600);
            writer.start_file(name, options).expect("starts an entry");
            writer
                .write_all(content.as_bytes())
                .expect("writes an entry");
        }
        writer.finish().expect("finishes").into_inner()
    }

    #[test]
    fn a_written_part_keeps_its_place_and_a_new_part_comes_last() {
        let source = archive();
        let package = Package::open(source.clone()).expect("opens");
        let saved = package
            .save_with(vec![
                ("/WORD/Document.xml", Content::Bytes(b"edited")),
                ("word/media/image1.png", Content::Bytes(b"picture")),
                (
                    "customXml/item1.xml",
                    Content::Stream(Box::new(|out: &mut dyn Write| out.write_all(b"item"))),
                ),
            ])
            .expect("saves");

        let mut before = ZipArchive::new(Cursor::new(source.as_slice())).expect("reads");
        let mut after = ZipArchive::new(Cursor::new(saved.as_slice())).expect("reads");
        let reopened = Package::open(saved.clone()).expect("reopens");
        assert_eq!(
            reopened.part_names().collect::<Vec<_>>(),
            [
                "[Content_Types].xml",
                "word/document.xml",
                "docProps/app.xml",
                "word/media/image1.png",
                "customXml/item1.xml",
            ]
        );
        // Deflating the same bytes again would give the same method, CRC and size; only
        // the compressed bytes show a copy.
        let raw = |archive: &mut ZipArchive<Cursor<&[u8]>>, index| {
            let mut entry = archive.by_index_raw(index).expect("an entry");
            let mut bytes = Vec::new();
            entry.read_to_end(&mut bytes).expect("reads raw");
            (entry.compression(), entry.crc32(), bytes)
        };
        for index in [0, 2] {
            let (old, new) = (raw(&mut before, index), raw(&mut after, index));
            assert_eq!(old, new, "entry {index} is copied as stored");
        }
        let old = before.by_index_raw(1).expect("an entry");
        let new = after.by_index_raw(1).expect("an entry");
        assert_eq!(new.last_modified(), old.last_modified());
        assert_eq!(new.unix_mode(), old.unix_mode());
        drop((old, new));
        for index in [3, 4] {
            let new = after.by_index_raw(index).expect("an entry");
            assert_eq!(new.compression(), CompressionMethod::Deflated);
            assert_eq!(new.last_modified(), Some(DateTime::default()));
        }

        for (name, content) in [
            ("word/document.xml", "edited"),
            ("docProps/app.xml", "app"),
            ("word/media/image1.png", "picture"),
            ("customXml/item1.xml", "item"),
        ] {
            assert_eq!(reopened.read_part(name).expect("reads"), content.as_bytes());
        }
    }
}
