/// Bounds that opening a package enforces before it spends memory or time on the input.
///
/// Every check runs before the work it guards: part sizes and the part count are read from
/// the archive directory before anything is decompressed, and the XML depth is checked by a
/// streaming pass before a part becomes a tree. With the `markdown` feature, the length of
/// a Markdown text is checked before it is parsed, and the parts written from it are held
/// to the same bounds as the parts of a package that is opened.
///
/// ```
/// let limits = docxee::Limits::default().with_max_part_bytes(8 * 1024 * 1024);
/// assert_eq!(limits.max_part_bytes(), 8 * 1024 * 1024);
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    max_part_bytes: u64,
    max_total_bytes: u64,
    max_parts: usize,
    max_xml_depth: usize,
    max_attributes: usize,
    max_markdown_bytes: u64,
}

impl Limits {
    /// Largest decompressed size of one part: 64 MiB.
    pub const DEFAULT_MAX_PART_BYTES: u64 = 64 * 1024 * 1024;
    /// Largest decompressed size of all parts together: 256 MiB.
    pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 256 * 1024 * 1024;
    /// Largest number of archive entries: 4096.
    pub const DEFAULT_MAX_PARTS: usize = 4096;
    /// Deepest element nesting in a parsed XML part: 256.
    ///
    /// Word documents stay far below it even with tables nested in tables.
    pub const DEFAULT_MAX_XML_DEPTH: usize = 256;
    /// Most attributes on one element of a parsed XML part, namespace declarations
    /// included: 512. Word's busiest element, the root of the main part, declares a few
    /// dozen namespaces.
    pub const DEFAULT_MAX_ATTRIBUTES: usize = 512;
    /// Longest Markdown text a new document is written from: 256 KiB.
    ///
    /// Parsing holds the structure of the whole text, which takes up to about 150 times the
    /// text when nearly every character is markup, such as `*a* ` over and over: about
    /// 36 MiB at this length. Prose takes between twice and ten times its size, more with
    /// lists and tables, and 256 KiB of it is 50 to 85 pages. A caller that trusts its
    /// text, or takes the longest answers a model gives, raises the limit.
    pub const DEFAULT_MAX_MARKDOWN_BYTES: u64 = 256 * 1024;

    /// Largest decompressed size of one part, in bytes.
    pub fn max_part_bytes(&self) -> u64 {
        self.max_part_bytes
    }

    /// Largest decompressed size of all parts together, in bytes.
    pub fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }

    /// Largest number of archive entries.
    pub fn max_parts(&self) -> usize {
        self.max_parts
    }

    /// Deepest element nesting accepted in a parsed XML part.
    pub fn max_xml_depth(&self) -> usize {
        self.max_xml_depth
    }

    /// Most attributes accepted on one element of a parsed XML part.
    pub fn max_attributes(&self) -> usize {
        self.max_attributes
    }

    /// Longest Markdown text accepted to write a new document from, in bytes.
    pub fn max_markdown_bytes(&self) -> u64 {
        self.max_markdown_bytes
    }

    /// Returns these limits with another bound on the size of one part.
    #[must_use]
    pub fn with_max_part_bytes(mut self, bytes: u64) -> Self {
        self.max_part_bytes = bytes;
        self
    }

    /// Returns these limits with another bound on the size of all parts together.
    #[must_use]
    pub fn with_max_total_bytes(mut self, bytes: u64) -> Self {
        self.max_total_bytes = bytes;
        self
    }

    /// Returns these limits with another bound on the number of archive entries.
    #[must_use]
    pub fn with_max_parts(mut self, parts: usize) -> Self {
        self.max_parts = parts;
        self
    }

    /// Returns these limits with another bound on XML nesting.
    #[must_use]
    pub fn with_max_xml_depth(mut self, depth: usize) -> Self {
        self.max_xml_depth = depth;
        self
    }

    /// Returns these limits with another bound on the attributes of one element.
    #[must_use]
    pub fn with_max_attributes(mut self, attributes: usize) -> Self {
        self.max_attributes = attributes;
        self
    }

    /// Returns these limits with another bound on the length of a Markdown text.
    #[must_use]
    pub fn with_max_markdown_bytes(mut self, bytes: u64) -> Self {
        self.max_markdown_bytes = bytes;
        self
    }
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_part_bytes: Self::DEFAULT_MAX_PART_BYTES,
            max_total_bytes: Self::DEFAULT_MAX_TOTAL_BYTES,
            max_parts: Self::DEFAULT_MAX_PARTS,
            max_xml_depth: Self::DEFAULT_MAX_XML_DEPTH,
            max_attributes: Self::DEFAULT_MAX_ATTRIBUTES,
            max_markdown_bytes: Self::DEFAULT_MAX_MARKDOWN_BYTES,
        }
    }
}
