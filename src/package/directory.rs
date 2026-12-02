//! The central directory as the archive lays it out, read straight from the bytes: the
//! entry count the end records declare, before the ZIP reader parses anything, and the
//! records actually present, after.

const END_OF_DIRECTORY: u32 = 0x0605_4b50;
const ZIP64_LOCATOR: u32 = 0x0706_4b50;
const ZIP64_END_OF_DIRECTORY: u32 = 0x0606_4b50;
const DIRECTORY_RECORD: u32 = 0x0201_4b50;

/// Size of the end-of-central-directory record without its comment.
const END_RECORD: usize = 22;
/// Size of the ZIP64 end-of-directory locator.
const LOCATOR: usize = 20;
/// Size of a central directory record without its name, extra field and comment.
const DIRECTORY_HEADER: usize = 46;

/// The number of entries the end of the archive declares, the ZIP64 count when the plain
/// record defers to it.
///
/// The end record is searched backward from the end of the file, as the ZIP reader does,
/// so data after it does not hide it. `None` when no end record can be read; the ZIP
/// reader then decides whether the archive is readable at all.
pub(super) fn declared_entries(bytes: &[u8]) -> Option<u64> {
    let end = find_end_record(bytes)?;
    let count = u16_at(bytes, end + 10)?;
    let offset = u32_at(bytes, end + 16)?;
    if count != u16::MAX && offset != u32::MAX {
        return Some(u64::from(count));
    }
    let locator = end.checked_sub(LOCATOR)?;
    if u32_at(bytes, locator)? != ZIP64_LOCATOR {
        return (count != u16::MAX).then_some(u64::from(count));
    }
    let record = usize::try_from(u64_at(bytes, locator + 8)?).ok()?;
    if u32_at(bytes, record)? != ZIP64_END_OF_DIRECTORY {
        return None;
    }
    u64_at(bytes, record + 32)
}

/// The number of central directory records from `start` on, counted until a record does
/// not begin with the record signature or would run past the end of the file.
pub(super) fn count_records(bytes: &[u8], start: u64) -> usize {
    let Ok(mut position) = usize::try_from(start) else {
        return 0;
    };
    let mut count = 0;
    while u32_at(bytes, position) == Some(DIRECTORY_RECORD) {
        let lengths = [28, 30, 32].map(|field| u16_at(bytes, position + field));
        let [Some(name), Some(extra), Some(comment)] = lengths else {
            break;
        };
        let next = position
            + DIRECTORY_HEADER
            + usize::from(name)
            + usize::from(extra)
            + usize::from(comment);
        if next > bytes.len() {
            break;
        }
        count += 1;
        position = next;
    }
    count
}

/// The last end record whose comment fits in the file.
fn find_end_record(bytes: &[u8]) -> Option<usize> {
    let last = bytes.len().checked_sub(END_RECORD)?;
    (0..=last).rev().find(|&start| {
        u32_at(bytes, start) == Some(END_OF_DIRECTORY)
            && u16_at(bytes, start + 20)
                .is_some_and(|comment| start + END_RECORD + usize::from(comment) <= bytes.len())
    })
}

fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}
