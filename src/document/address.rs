use std::fmt;
use std::str::FromStr;

/// The address of a block in one version of a document, such as `p3`, `t1.r2`, `t1.r2.c3`
/// or `sdt1.p2`.
///
/// An address is a path of steps separated by dots:
///
/// - `p<n>`, `t<n>`, `sdt<n>` — the n-th paragraph, table or block-level content control
///   of the enclosing container. Each kind is counted separately, from 1, so `p2` is the
///   second paragraph however many tables precede it.
/// - `r<i>` after a table — its i-th row, and `r<i>.c<j>` the j-th cell of that row. Cells
///   are counted as `w:tc` elements, not as grid columns, so a merged cell counts once;
///   [`Block::grid`](crate::Block::grid) tells where a cell sits in the grid.
///
/// The body, a table cell and the content of a content control are containers: their
/// blocks are addressed relative to them, as in `t1.r2.c3.p1` or `sdt1.t1.r1.c1`. A row is
/// not: its blocks are those of its cells. A custom XML wrapper (`w:customXml`) and
/// content controls around rows or cells are transparent and take no step of their own.
///
/// Addresses hold within one version of a document: an edit that adds or removes blocks
/// renumbers the blocks after it. In a batch, every address names a block of the revision
/// the batch was planned against; see [`Document::apply`](crate::Document::apply).
///
/// ```
/// let address: docxee::Address = "t1.r2.c3.p1".parse()?;
/// assert_eq!(address.to_string(), "t1.r2.c3.p1");
/// assert!("t1.p1".parse::<docxee::Address>().is_err());
/// assert!("t1.r2.p1".parse::<docxee::Address>().is_err());
/// # Ok::<(), docxee::ParseAddressError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    steps: Vec<Step>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Step {
    Paragraph(usize),
    Table(usize),
    ContentControl(usize),
    /// A row of a table; nothing follows it.
    Row(usize),
    Cell {
        row: usize,
        column: usize,
    },
}

impl Address {
    pub(crate) fn steps(&self) -> &[Step] {
        &self.steps
    }

    /// The address of a block inside this one; the empty address is the body.
    pub(crate) fn child(&self, step: Step) -> Self {
        let mut steps = self.steps.clone();
        steps.push(step);
        Self { steps }
    }

    pub(crate) fn body() -> Self {
        Self { steps: Vec::new() }
    }

    /// The address of the container around this block, and the block's own step.
    pub(crate) fn split_last(&self) -> Option<(Self, Step)> {
        let (&last, parent) = self.steps.split_last()?;
        let parent = Self {
            steps: parent.to_vec(),
        };
        Some((parent, last))
    }

    pub(crate) fn from_steps(steps: Vec<Step>) -> Self {
        Self { steps }
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, step) in self.steps.iter().enumerate() {
            if index > 0 {
                f.write_str(".")?;
            }
            match step {
                Step::Paragraph(n) => write!(f, "p{n}")?,
                Step::Table(n) => write!(f, "t{n}")?,
                Step::ContentControl(n) => write!(f, "sdt{n}")?,
                Step::Row(n) => write!(f, "r{n}")?,
                Step::Cell { row, column } => write!(f, "r{row}.c{column}")?,
            }
        }
        Ok(())
    }
}

impl FromStr for Address {
    type Err = ParseAddressError;

    fn from_str(input: &str) -> Result<Self, Self::Err> {
        let error = |reason| ParseAddressError {
            input: input.to_owned(),
            reason,
        };
        let mut steps = Vec::new();
        let mut tokens = input.split('.').peekable();
        while let Some(token) = tokens.next() {
            let previous = steps.last().copied();
            match previous {
                Some(Step::Paragraph(_)) => return Err(error("a paragraph contains no blocks")),
                Some(Step::Row(_)) => {
                    return Err(error(
                        "a row contains no blocks; its cells do, as in r1.c1.p1",
                    ));
                }
                _ => {}
            }
            let step = if let Some(row) = token.strip_prefix('r') {
                if !matches!(previous, Some(Step::Table(_))) {
                    return Err(error("a row must follow a table"));
                }
                let row = number(row).ok_or_else(|| error("a row number is a positive integer"))?;
                match tokens.next_if(|token| token.starts_with('c')) {
                    Some(column) => Step::Cell {
                        row,
                        column: number(&column[1..])
                            .ok_or_else(|| error("a cell number is a positive integer"))?,
                    },
                    None => Step::Row(row),
                }
            } else {
                if matches!(previous, Some(Step::Table(_))) {
                    return Err(error(
                        "a table must be followed by a row, as in r1, or a cell, as in r1.c1",
                    ));
                }
                let (kind, digits): (fn(usize) -> Step, _) =
                    if let Some(digits) = token.strip_prefix("sdt") {
                        (Step::ContentControl, digits)
                    } else if let Some(digits) = token.strip_prefix('p') {
                        (Step::Paragraph, digits)
                    } else if let Some(digits) = token.strip_prefix('t') {
                        (Step::Table, digits)
                    } else {
                        return Err(error("each step is p<n>, t<n>, sdt<n>, r<i> or r<i>.c<j>"));
                    };
                kind(number(digits).ok_or_else(|| error("a block number is a positive integer"))?)
            };
            steps.push(step);
        }
        Ok(Self { steps })
    }
}

/// A positive decimal number without sign or leading zeros, so that every address has one
/// spelling.
fn number(digits: &str) -> Option<usize> {
    if digits.is_empty() || digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// An address string that does not follow the address grammar.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("invalid block address {input:?}: {reason}")]
pub struct ParseAddressError {
    input: String,
    reason: &'static str,
}

impl ParseAddressError {
    /// The string that was parsed.
    pub fn input(&self) -> &str {
        &self.input
    }

    /// A stable machine-readable name of the failure, `invalid_address`; see
    /// [`OpenError::code`](crate::OpenError::code).
    pub fn code(&self) -> &'static str {
        "invalid_address"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_the_inverse_of_parse() {
        for text in [
            "p1",
            "t12",
            "sdt3",
            "t1.r2",
            "t1.r2.c3",
            "t1.r2.c3.p1",
            "t1.r2.c3.t1.r4",
            "sdt1.t2.r1.c1.sdt1.p4",
        ] {
            let address: Address = text.parse().expect(text);
            assert_eq!(address.to_string(), text);
        }
    }

    #[test]
    fn malformed_addresses_are_refused() {
        for text in [
            "", "p", "p0", "p01", "p-1", "p+1", "x1", "p1.p2", "r1.c1", "r1", "t1.p1", "t1.r0",
            "t1.r1.p1", "t1.r1.r1", "t1.r1.c", "t1.r1.c0", "t1.r0.c1", "t1.r1.", "p1.", ".p1",
            "P1",
        ] {
            assert!(text.parse::<Address>().is_err(), "{text:?} parsed");
        }
    }

    /// A row is the last step of an address: the reason says where its blocks are.
    #[test]
    fn a_row_is_not_a_container() {
        let error = "t1.r2.p1".parse::<Address>().expect_err("refused");
        assert!(error.to_string().contains("its cells do"), "{error}");
    }
}
