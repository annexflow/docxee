mod directory;

use std::collections::HashSet;
use std::io::{self, Cursor, Read, Write};
use std::iter::FusedIterator;

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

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
    entries: Vec<Entry>,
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
        let too_many = |count: usize| OpenError::TooManyParts {
            count,
            limit: limits.max_parts(),
        };
        // The ZIP reader parses every directory record before it can be asked how many
        // there are, so the count the end records declare is checked first.
        if let Some(declared) = directory::declared_entries(&source)
            && declared > limits.max_parts() as u64
        {
            return Err(too_many(usize::try_from(declared).unwrap_or(usize::MAX)));
        }
        let mut archive =
            ZipArchive::new(Cursor::new(source.as_slice())).map_err(ArchiveError::zip)?;
        let count = archive.len();
        if count > limits.max_parts() {
            return Err(too_many(count));
        }
        // The ZIP reader keys entries by name, so an exact repeat hides one entry, and it
        // reads only as many records as the end record declares. Counting the records in
        // the directory exposes both.
        let records = directory::count_records(&source, archive.central_directory_start());
        if archive.has_duplicate_names() || records != count {
            return Err(OpenError::DuplicateEntries {
                listed: records.max(count),
                distinct: count,
            });
        }
        let entries = read_directory(&mut archive, limits)?;
        Ok(Self { source, entries })
    }

    /// Names of the parts in archive order, without a leading `/`.
    pub fn part_names(&self) -> PartNames<'_> {
        PartNames {
            entries: self.entries.iter(),
        }
    }

    /// Decompresses a part and returns its bytes exactly as the archive holds them.
    ///
    /// The name may start with `/`; it is matched ignoring ASCII case, as OPC part names are.
    /// Decompression stops one byte past the size the archive declares, so a header that
    /// understates the size cannot make it exceed the limit checked on open.
    pub fn read_part(&self, name: &str) -> Result<Vec<u8>, ReadError> {
        let entry = self.entry(name).ok_or_else(|| ReadError::MissingPart {
            name: name.to_owned(),
        })?;
        self.read_entry(entry)
            .map_err(|error| ReadError::CorruptPart {
                name: entry.name.clone(),
                error,
            })
    }

    /// Writes the package back, every entry copied from the source archive as the type's
    /// documentation describes.
    pub fn save(&self) -> Result<Vec<u8>, SaveError> {
        self.write(None::<(&str, fn(&mut dyn Write) -> io::Result<()>)>)
    }

    /// Canonical name of a part: the spelling the archive uses.
    pub(crate) fn canonical_name(&self, name: &str) -> Option<&str> {
        self.entry(name).map(|entry| entry.name.as_str())
    }

    /// Writes the package back with the part `name` (a canonical name) written anew by
    /// `content`; every other entry is copied without recompression.
    pub(crate) fn save_replacing(
        &self,
        name: &str,
        content: impl FnOnce(&mut dyn Write) -> io::Result<()>,
    ) -> Result<Vec<u8>, SaveError> {
        self.write(Some((name, content)))
    }

    fn write<F>(&self, mut replaced: Option<(&str, F)>) -> Result<Vec<u8>, SaveError>
    where
        F: FnOnce(&mut dyn Write) -> io::Result<()>,
    {
        let mut archive =
            ZipArchive::new(Cursor::new(self.source.as_slice())).map_err(ArchiveError::zip)?;
        // Room for a main part that compresses a little worse than before: a buffer that
        // has to grow doubles and holds the old copy while it does.
        let capacity = self.source.len() + self.source.len() / 16 + 64 * 1024;
        let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(capacity)));
        writer
            .set_raw_comment(archive.comment().into())
            .map_err(ArchiveError::zip)?;
        for entry in &self.entries {
            let source = archive
                .by_index_raw(entry.index)
                .map_err(ArchiveError::zip)?;
            let content = match replaced.take() {
                Some((name, content)) if name == entry.name => content,
                other => {
                    replaced = other;
                    writer.raw_copy_file(source).map_err(ArchiveError::zip)?;
                    continue;
                }
            };
            let mut options =
                SimpleFileOptions::default().compression_method(CompressionMethod::Deflated);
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
            content(&mut writer).map_err(ArchiveError::io)?;
        }
        let output = writer.finish().map_err(ArchiveError::zip)?;
        Ok(output.into_inner())
    }

    fn entry(&self, name: &str) -> Option<&Entry> {
        let name = name.trim_start_matches('/');
        let parts = || self.entries.iter().filter(|entry| !entry.is_dir);
        parts()
            .find(|entry| entry.name == name)
            .or_else(|| parts().find(|entry| entry.name.eq_ignore_ascii_case(name)))
    }

    fn read_entry(&self, entry: &Entry) -> Result<Vec<u8>, ArchiveError> {
        let mut archive =
            ZipArchive::new(Cursor::new(self.source.as_slice())).map_err(ArchiveError::zip)?;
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
    /// a caller that reads to the end compares what it read with [`Package::declared_size`],
    /// and the decompressor checks the checksum when the end is reached.
    pub(crate) fn stream_part<T>(
        &self,
        name: &str,
        read: impl FnOnce(&mut dyn Read) -> io::Result<T>,
    ) -> Result<T, ArchiveError> {
        let entry = self.entry(name).ok_or_else(|| {
            ArchiveError::io(io::Error::new(
                io::ErrorKind::NotFound,
                format!("part {name} is missing"),
            ))
        })?;
        let mut archive =
            ZipArchive::new(Cursor::new(self.source.as_slice())).map_err(ArchiveError::zip)?;
        let mut reader = archive
            .by_index(entry.index)
            .map_err(ArchiveError::zip)?
            .take(entry.size.saturating_add(1));
        read(&mut reader).map_err(ArchiveError::io)
    }

    /// Decompressed size the archive declares for a part.
    pub(crate) fn declared_size(&self, name: &str) -> Option<u64> {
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

/// Reads names and declared sizes of all entries without decompressing any of them.
fn read_directory(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &Limits,
) -> Result<Vec<Entry>, OpenError> {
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
    Ok(entries)
}
