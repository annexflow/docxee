use std::collections::HashSet;
use std::io::{self, Cursor, Read, Write};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipArchive, ZipWriter};

use crate::error::ArchiveError;
use crate::{Limits, OpenError, SaveError};

/// An OPC package (the ZIP container of a DOCX file) held as its original bytes.
///
/// Opening reads only the archive directory, within [`Limits`]; a part is decompressed
/// when it is read. Saving writes the entries in their original order; an entry that was
/// not replaced is copied from the source archive without decompressing it, so its
/// compressed bytes, compression method and timestamp stay as they were.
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
        let listed = listed_entries(&source);
        if let Some(count) = listed
            && count > limits.max_parts()
        {
            return Err(OpenError::TooManyParts {
                count,
                limit: limits.max_parts(),
            });
        }
        let mut archive =
            ZipArchive::new(Cursor::new(source.as_slice())).map_err(ArchiveError::from)?;
        let count = archive.len();
        if count > limits.max_parts() {
            return Err(OpenError::TooManyParts {
                count,
                limit: limits.max_parts(),
            });
        }
        if let Some(listed) = listed
            && listed != count
        {
            return Err(OpenError::DuplicateEntries {
                listed,
                distinct: count,
            });
        }
        let entries = read_directory(&mut archive, limits)?;
        Ok(Self { source, entries })
    }

    /// Names of the parts in archive order, without a leading `/`.
    pub fn part_names(&self) -> impl Iterator<Item = &str> {
        self.entries
            .iter()
            .filter(|entry| !entry.is_dir)
            .map(|entry| entry.name.as_str())
    }

    /// Decompresses a part and returns its bytes exactly as the archive holds them.
    ///
    /// The name may start with `/`; it is matched ignoring ASCII case, as OPC part names are.
    /// Decompression stops one byte past the size the archive declares, so a header that
    /// understates the size cannot make it exceed the limit checked on open.
    pub fn read_part(&self, name: &str) -> Result<Vec<u8>, OpenError> {
        let entry = self.entry(name).ok_or_else(|| OpenError::MissingPart {
            name: name.to_owned(),
        })?;
        self.read_entry(entry)
            .map_err(|source| OpenError::CorruptPart {
                name: entry.name.clone(),
                source,
            })
    }

    /// Writes the package back. Every entry is copied from the source archive as it is.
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
            ZipArchive::new(Cursor::new(self.source.as_slice())).map_err(ArchiveError::from)?;
        // Room for a main part that compresses a little worse than before: a buffer that
        // has to grow doubles and holds the old copy while it does.
        let capacity = self.source.len() + self.source.len() / 16 + 64 * 1024;
        let mut writer = ZipWriter::new(Cursor::new(Vec::with_capacity(capacity)));
        for entry in &self.entries {
            let source = archive
                .by_index_raw(entry.index)
                .map_err(ArchiveError::from)?;
            let content = match replaced.take() {
                Some((name, content)) if name == entry.name => content,
                other => {
                    replaced = other;
                    writer.raw_copy_file(source).map_err(ArchiveError::from)?;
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
                .map_err(ArchiveError::from)?;
            content(&mut writer).map_err(ArchiveError::from)?;
        }
        let output = writer.finish().map_err(ArchiveError::from)?;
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
        let mut archive = ZipArchive::new(Cursor::new(self.source.as_slice()))?;
        let reader = archive.by_index(entry.index)?;
        let mut bytes = Vec::with_capacity(usize::try_from(entry.size).unwrap_or(0));
        reader
            .take(entry.size.saturating_add(1))
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 != entry.size {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "decompresses to {} bytes, {} declared",
                    bytes.len(),
                    entry.size
                ),
            )
            .into());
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
            io::Error::new(io::ErrorKind::NotFound, format!("part {name} is missing"))
        })?;
        let mut archive = ZipArchive::new(Cursor::new(self.source.as_slice()))?;
        let mut reader = archive
            .by_index(entry.index)?
            .take(entry.size.saturating_add(1));
        Ok(read(&mut reader)?)
    }

    /// Decompressed size the archive declares for a part.
    pub(crate) fn declared_size(&self, name: &str) -> Option<u64> {
        self.entry(name).map(|entry| entry.size)
    }
}

/// Reads names and declared sizes of all entries without decompressing any of them.
fn read_directory(
    archive: &mut ZipArchive<Cursor<&[u8]>>,
    limits: &Limits,
) -> Result<Vec<Entry>, OpenError> {
    let mut entries = Vec::with_capacity(archive.len());
    let mut seen = HashSet::with_capacity(archive.len());
    let mut total: u64 = 0;
    for index in 0..archive.len() {
        let entry = archive.by_index_raw(index).map_err(ArchiveError::from)?;
        let name = entry.name().map_err(ArchiveError::from)?.into_owned();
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

/// Entry count from the end-of-central-directory record, when the archive has a plain one.
///
/// The ZIP reader keys entries by name, so an exact repeat of a name silently hides one
/// entry. Comparing this count with the number of distinct names exposes it. ZIP64
/// archives store the count elsewhere and report `None`.
fn listed_entries(bytes: &[u8]) -> Option<usize> {
    const SIGNATURE: [u8; 4] = [0x50, 0x4b, 0x05, 0x06];
    const RECORD: usize = 22;
    let last = bytes.len().checked_sub(RECORD)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    (first..=last).rev().find_map(|start| {
        let record = &bytes[start..start + RECORD];
        let comment = usize::from(u16::from_le_bytes([record[20], record[21]]));
        if record[..4] != SIGNATURE || start + RECORD + comment != bytes.len() {
            return None;
        }
        let total = u16::from_le_bytes([record[10], record[11]]);
        Some((total != u16::MAX).then_some(usize::from(total)))
    })?
}
