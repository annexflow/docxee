//! How a fragment is matched against the text of a paragraph, the same for
//! [`Document::find`], [`Document::replace_text`] and [`Document::format_text`].

use std::borrow::Cow;
use std::ops::Range;

use super::Document;
use super::address::Address;
use crate::EditError;

impl Document {
    /// The paragraph and byte range of the only occurrence of `fragment` in the block at
    /// `address`: the fragment an edit names. `fragment` is not empty and has its carriage
    /// returns as line feeds ([`line_feeds`]); the text it is matched against counts them
    /// the same way. Overlapping occurrences count, as [`Document::find`] reports them.
    pub(super) fn locate(
        &self,
        address: &Address,
        fragment: &str,
    ) -> Result<(usize, Range<usize>), EditError> {
        let paragraphs = self
            .block_paragraphs(address)
            .ok_or_else(|| EditError::NoSuchBlock {
                address: address.clone(),
            })?;
        let mut hits = Vec::new();
        for id in paragraphs {
            let text = line_feeds_in_text(&self.index.paragraphs[id].text);
            for start in occurrences(&text, fragment) {
                hits.push((id, start));
            }
        }
        match hits.as_slice() {
            [] => Err(EditError::FragmentNotFound {
                address: address.clone(),
            }),
            &[(id, start)] => Ok((id, start..start + fragment.len())),
            _ => Err(EditError::FragmentAmbiguous {
                address: address.clone(),
                occurrences: hits.len(),
            }),
        }
    }
}

/// A fragment or replacement as the crate takes it: a carriage return, alone or before a
/// line feed, is a line feed.
pub(super) fn line_feeds(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// Paragraph text as fragments are matched against it: a carriage return, which a `w:t`
/// can hold as `&#13;`, counts as a line feed. Both are one byte, so offsets into the
/// result are offsets into `text`.
pub(super) fn line_feeds_in_text(text: &str) -> Cow<'_, str> {
    if text.contains('\r') {
        Cow::Owned(text.replace('\r', "\n"))
    } else {
        Cow::Borrowed(text)
    }
}

/// The first occurrence of a non-empty `fragment` in `text` at or after `from`, and where
/// the search for the next one starts: one character later, so that overlapping
/// occurrences count.
pub(super) fn next(text: &str, fragment: &str, from: usize) -> Option<(usize, usize)> {
    let start = from + text.get(from..)?.find(fragment)?;
    let following = start + text[start..].chars().next().map_or(1, char::len_utf8);
    Some((start, following))
}

/// Start offsets of every occurrence of a non-empty `fragment` in `text`, overlapping ones
/// included.
pub(super) fn occurrences(text: &str, fragment: &str) -> Vec<usize> {
    let mut found = Vec::new();
    let mut from = 0;
    while let Some((start, following)) = next(text, fragment, from) {
        found.push(start);
        from = following;
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_occurrences_count() {
        assert_eq!(occurrences("aaa", "aa"), [0, 1]);
        assert_eq!(occurrences("ёжёж", "ёж"), [0, 4]);
        assert!(occurrences("abc", "d").is_empty());
    }

    #[test]
    fn a_carriage_return_counts_as_a_line_feed() {
        assert_eq!(line_feeds("a\r\nb\rc"), "a\nb\nc");
        let text = line_feeds_in_text("a\rb");
        assert_eq!(occurrences(&text, &line_feeds("a\r\nb")), [0]);
    }
}
