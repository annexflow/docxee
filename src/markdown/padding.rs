//! The empty cells the parser adds to short table rows, bounded before parsing.
//!
//! `pulldown-cmark` pads a body row that has fewer cells than its header with empty cells,
//! up to 262,144 cells for each table, and holds every one in its first pass, before the
//! first event. Small tables of a wide header over one-cell rows thus make a short text
//! cost gigabytes, whatever the limit on its length. One pass over the lines tells, before
//! parsing, how many cells a text could make it add.

/// The cells a text may make the parser add however short it is: a table of 256 columns
/// over 256 one-cell rows, about 9 MiB of the parser's memory.
const FLOOR: u64 = 1 << 16;

/// The most empty cells the parser could add to the tables of `text`, never fewer than it
/// adds: for each line that could be a delimiter row, its columns times the lines after it
/// up to a blank line, each of which could be a row of one cell. A blank line ends every
/// table, inside a quote or a list item too.
pub(super) fn cells(text: &str) -> u64 {
    let mut cells: u64 = 0;
    // The columns of the delimiter rows since the last blank line.
    let mut open: u64 = 0;
    for line in lines(text) {
        if line.bytes().all(|byte| matches!(byte, b' ' | b'\t')) {
            open = 0;
            continue;
        }
        cells = cells.saturating_add(open);
        open = open.saturating_add(delimiter_columns(line));
    }
    cells
}

/// The most empty cells the parser may add to `text`: one for each byte of it, as the
/// parser holds about as much for every byte of markup-dense text, and at least [`FLOOR`].
pub(super) fn limit(text: &str) -> u64 {
    u64::try_from(text.len()).unwrap_or(u64::MAX).max(FLOOR)
}

/// The lines of a text, ended as CommonMark ends them: by a line feed, a carriage return,
/// or both in that order. A text with lines ended by carriage returns alone would
/// otherwise read as one line and hide its tables.
fn lines(text: &str) -> impl Iterator<Item = &str> {
    let mut rest = text;
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let Some(end) = rest.find(['\n', '\r']) else {
            return Some(std::mem::take(&mut rest));
        };
        let line = &rest[..end];
        let ending = if rest[end..].starts_with("\r\n") {
            2
        } else {
            1
        };
        rest = &rest[end + ending..];
        Some(line)
    })
}

/// The columns of a line that could be a delimiter row, such as `| :-- | --: |`, after
/// the markers and indentation of the quotes and list items around it; 0 for any other
/// line. The parser takes a delimiter row of pipes, dashes, colons and spaces, with a pipe
/// and at least one dash in each column, so a run of dashes counts each column at least
/// once.
fn delimiter_columns(line: &str) -> u64 {
    let row = line.trim_start_matches([' ', '\t', '>']);
    let delimiter = row.contains('|')
        && row
            .bytes()
            .all(|byte| matches!(byte, b'|' | b'-' | b':' | b' ' | b'\t'));
    if !delimiter {
        return 0;
    }
    let runs = row
        .split(|c| c != '-')
        .filter(|run| !run.is_empty())
        .count();
    u64::try_from(runs).unwrap_or(u64::MAX)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A row of one cell under a header of three takes two padded cells; the bound
    /// counts three for every line after the delimiter row, up to the blank line.
    #[test]
    fn every_line_under_a_delimiter_row_counts_its_columns_up_to_a_blank_line() {
        let table = "| a | b | c |\n|:--|:-:|--:|\n| x |\n| y |\n\nafter\n| z |\n";
        assert_eq!(cells(table), 6);
        assert_eq!(
            cells("> | a | b |\n> |---|---|\n> | x |\n"),
            2,
            "in a quote"
        );
        assert_eq!(
            cells("- | a | b |\n  |---|---|\n  | x |\n"),
            2,
            "in a list item"
        );
    }

    /// The parser ends lines at a carriage return as well as a line feed: a text of
    /// carriage returns that read as one line here would pass with any number of tables.
    #[test]
    fn lines_end_at_carriage_returns_and_line_feeds_alike() {
        for ending in ["\n", "\r\n", "\r"] {
            let table = ["| a | b |", "|---|---|", "| x |", "| y |", "", "| z |"].join(ending);
            assert_eq!(cells(&table), 4, "{ending:?}");
        }
    }

    /// A thematic break, a setext underline or text with pipes is no delimiter row, and a
    /// text without one never comes near the limit.
    #[test]
    fn lines_that_cannot_be_delimiter_rows_count_nothing() {
        let text = "a | b\n---\n\nTitle\n===\n\n- - -\n\n|\n| x |\n";
        assert_eq!(cells(text), 0);
        assert_eq!(limit("short"), FLOOR);
        assert_eq!(limit(&"a".repeat(1 << 20)), 1 << 20);
    }
}
