//! How a fragment is matched against the text of a paragraph, the same for
//! [`Document::find`](super::Document::find) and
//! [`Document::replace_text`](super::Document::replace_text).

use std::borrow::Cow;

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
