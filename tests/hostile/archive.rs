//! Hand-built ZIP archives: entries can declare any size, repeat names, or inflate far
//! beyond their compressed bytes, which a ZIP writer would never produce.

use std::io::Write;

use flate2::write::DeflateEncoder;
use flate2::{Compress, Compression, FlushCompress};

/// One archive entry with the header values to write for it.
pub struct Entry {
    pub name: String,
    method: u16,
    data: Vec<u8>,
    crc: u32,
    declared_size: u32,
}

const STORED: u16 = 0;
const DEFLATED: u16 = 8;

impl Entry {
    /// An uncompressed entry with honest headers.
    pub fn stored(name: &str, bytes: &[u8]) -> Self {
        Self {
            name: name.to_owned(),
            method: STORED,
            data: bytes.to_vec(),
            crc: crc32fast::hash(bytes),
            declared_size: u32::try_from(bytes.len()).expect("a small entry"),
        }
    }

    /// A deflated entry with honest headers, as Word writes its parts.
    pub fn deflated(name: &str, bytes: &[u8]) -> Self {
        let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
        encoder.write_all(bytes).expect("compresses in memory");
        Self {
            name: name.to_owned(),
            method: DEFLATED,
            data: encoder.finish().expect("compresses in memory"),
            crc: crc32fast::hash(bytes),
            declared_size: u32::try_from(bytes.len()).expect("a small entry"),
        }
    }

    /// A deflated entry that inflates to `mebibytes` MiB of zeros from about a kilobyte per
    /// MiB, declaring `declared_size` as its size. Its CRC is not computed: every test
    /// refuses such an entry before reading to its end, where the CRC would be checked.
    pub fn zeros(name: &str, mebibytes: usize, declared_size: u32) -> Self {
        Self {
            name: name.to_owned(),
            method: DEFLATED,
            data: deflated_zeros(mebibytes),
            crc: 0,
            declared_size,
        }
    }

    /// The entry with a CRC that its bytes do not have.
    pub fn with_wrong_crc(self) -> Self {
        Self {
            crc: !self.crc,
            ..self
        }
    }

    /// The entry declaring `extra` bytes more than its data inflates to.
    pub fn with_data_short_by(self, extra: u32) -> Self {
        Self {
            declared_size: self.declared_size + extra,
            ..self
        }
    }

    /// Like [`Entry::zeros`] with an honest size and CRC, for checking the generator.
    pub fn honest_zeros(name: &str, mebibytes: usize) -> Self {
        let mut hasher = crc32fast::Hasher::new();
        let mebibyte = vec![0u8; 1 << 20];
        for _ in 0..mebibytes {
            hasher.update(&mebibyte);
        }
        Self {
            crc: hasher.finalize(),
            ..Self::zeros(name, mebibytes, mebibytes_to_bytes(mebibytes))
        }
    }
}

pub fn mebibytes_to_bytes(mebibytes: usize) -> u32 {
    u32::try_from(mebibytes << 20).expect("below 4 GiB")
}

/// The parts of a minimal DOCX around the given main part.
pub fn docx_parts(document: Entry) -> Vec<Entry> {
    vec![
        Entry::stored(
            "[Content_Types].xml",
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#,
        ),
        Entry::stored(
            "_rels/.rels",
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#,
        ),
        document,
    ]
}

/// How an archive ends, beyond its entries.
#[derive(Default)]
pub struct Ending<'a> {
    /// Write a ZIP64 end record and locator, with the plain record deferring to them.
    pub zip64: bool,
    /// The entry count the end records declare, when it should not be the true one.
    pub declared: Option<u16>,
    /// The archive comment.
    pub comment: &'a [u8],
    /// Bytes after the end record.
    pub trailing: &'a [u8],
}

/// Writes local headers, data, the central directory and the end record.
pub fn zip(entries: &[Entry]) -> Vec<u8> {
    zip_with(entries, &Ending::default())
}

/// Like [`zip`], ending the archive as `ending` says.
pub fn zip_with(entries: &[Entry], ending: &Ending<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for entry in entries {
        let offset = u32::try_from(out.len()).expect("a small archive");
        let name = entry.name.as_bytes();
        let compressed = u32::try_from(entry.data.len()).expect("a small entry");
        let name_length = u16::try_from(name.len()).expect("a short name");

        out.extend_from_slice(&0x0403_4b50_u32.to_le_bytes());
        out.extend_from_slice(&20u16.to_le_bytes()); // version needed
        out.extend_from_slice(&0x0800u16.to_le_bytes()); // UTF-8 names
        out.extend_from_slice(&entry.method.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // time
        out.extend_from_slice(&0x0021u16.to_le_bytes()); // 1980-01-01
        out.extend_from_slice(&entry.crc.to_le_bytes());
        out.extend_from_slice(&compressed.to_le_bytes());
        out.extend_from_slice(&entry.declared_size.to_le_bytes());
        out.extend_from_slice(&name_length.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes()); // extra field length
        out.extend_from_slice(name);
        out.extend_from_slice(&entry.data);

        directory.extend_from_slice(&0x0201_4b50_u32.to_le_bytes());
        directory.extend_from_slice(&20u16.to_le_bytes()); // version made by
        directory.extend_from_slice(&20u16.to_le_bytes()); // version needed
        directory.extend_from_slice(&0x0800u16.to_le_bytes());
        directory.extend_from_slice(&entry.method.to_le_bytes());
        directory.extend_from_slice(&0u16.to_le_bytes());
        directory.extend_from_slice(&0x0021u16.to_le_bytes());
        directory.extend_from_slice(&entry.crc.to_le_bytes());
        directory.extend_from_slice(&compressed.to_le_bytes());
        directory.extend_from_slice(&entry.declared_size.to_le_bytes());
        directory.extend_from_slice(&name_length.to_le_bytes());
        directory.extend_from_slice(&[0; 8]); // extra, comment, disk, internal attributes
        directory.extend_from_slice(&0u32.to_le_bytes()); // external attributes
        directory.extend_from_slice(&offset.to_le_bytes());
        directory.extend_from_slice(name);
    }
    let directory_offset = out.len() as u64;
    let directory_size = directory.len() as u64;
    let true_count = entries.len() as u64;
    let count = ending.declared.map_or(true_count, u64::from);
    out.extend_from_slice(&directory);
    if ending.zip64 {
        let record = out.len() as u64;
        out.extend_from_slice(&0x0606_4b50_u32.to_le_bytes());
        out.extend_from_slice(&44u64.to_le_bytes()); // size of the rest of the record
        out.extend_from_slice(&45u16.to_le_bytes()); // version made by
        out.extend_from_slice(&45u16.to_le_bytes()); // version needed
        out.extend_from_slice(&[0; 8]); // disk numbers
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&count.to_le_bytes());
        out.extend_from_slice(&directory_size.to_le_bytes());
        out.extend_from_slice(&directory_offset.to_le_bytes());
        out.extend_from_slice(&0x0706_4b50_u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes()); // disk with the ZIP64 record
        out.extend_from_slice(&record.to_le_bytes());
        out.extend_from_slice(&1u32.to_le_bytes()); // total disks
    }
    let (count, size, offset) = if ending.zip64 {
        (u16::MAX, u32::MAX, u32::MAX)
    } else {
        (
            u16::try_from(count).expect("fewer than 65535 entries"),
            u32::try_from(directory_size).expect("a small directory"),
            u32::try_from(directory_offset).expect("a small archive"),
        )
    };
    out.extend_from_slice(&0x0605_4b50_u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]); // disk numbers
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&count.to_le_bytes());
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&offset.to_le_bytes());
    let comment_length = u16::try_from(ending.comment.len()).expect("a short comment");
    out.extend_from_slice(&comment_length.to_le_bytes());
    out.extend_from_slice(ending.comment);
    out.extend_from_slice(ending.trailing);
    out
}

/// A raw deflate stream of `mebibytes` MiB of zeros: one sync-flushed block of 1 MiB,
/// repeated, then an empty final block. Back references in each copy reach only zeros,
/// so the repeats decode to zeros too.
fn deflated_zeros(mebibytes: usize) -> Vec<u8> {
    let mut compress = Compress::new(Compression::best(), false);
    let mut block = Vec::with_capacity(64 * 1024);
    compress
        .compress_vec(&vec![0u8; 1 << 20], &mut block, FlushCompress::Sync)
        .expect("zeros compress");
    assert_eq!(compress.total_in(), 1 << 20, "the whole MiB went in");
    let mut stream = Vec::with_capacity(block.len() * mebibytes + 2);
    for _ in 0..mebibytes {
        stream.extend_from_slice(&block);
    }
    // Final block with fixed Huffman codes holding only the end-of-block code.
    stream.extend_from_slice(&[0x03, 0x00]);
    stream
}
