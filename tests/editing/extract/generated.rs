//! Generated documents for comparing extraction with opening: tables of every shape the
//! grid knows, with their properties where the schema puts them and where it does not,
//! hidden text and fields, and the same documents with a few bytes broken.

/// A linear congruential generator: the same documents on every run.
pub struct Generator {
    state: u64,
    words: usize,
}

impl Generator {
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed.wrapping_mul(7919).wrapping_add(17),
            words: 0,
        }
    }

    pub fn below(&mut self, bound: u64) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.state >> 33) % bound
    }

    fn pick<'a>(&mut self, choices: &[&'a str]) -> &'a str {
        choices[self.below(choices.len() as u64) as usize]
    }

    fn word(&mut self) -> String {
        self.words += 1;
        format!("w{}", self.words)
    }

    /// The blocks of a body or cell.
    pub fn blocks(&mut self, out: &mut String, depth: usize) {
        for _ in 0..1 + self.below(3) {
            match self.below(if depth > 4 { 1 } else { 8 }) {
                1 | 2 => self.table(out, depth + 1),
                3 => {
                    out.push_str("<w:sdt><w:sdtPr/><w:sdtContent>");
                    self.blocks(out, depth + 1);
                    out.push_str("</w:sdtContent></w:sdt>");
                }
                4 => {
                    out.push_str("<w:customXml>");
                    self.blocks(out, depth + 1);
                    out.push_str("</w:customXml>");
                }
                _ => self.paragraph(out),
            }
        }
    }

    fn paragraph(&mut self, out: &mut String) {
        out.push_str("<w:p>");
        for _ in 0..self.below(4) {
            let word = self.word();
            let run = match self.below(10) {
                0 => r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r>"#.to_owned(),
                1 => r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#.to_owned(),
                2 => r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#.to_owned(),
                3 => format!(r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t>{word}</w:t></w:r>"#),
                4 => format!("<w:del><w:r><w:delText>{word}</w:delText></w:r></w:del>"),
                5 => "<w:r><w:br/><w:t>|</w:t><w:tab/><w:t>\\</w:t></w:r>".to_owned(),
                6 => "<w:r><w:t>&#13;&#10;a\\</w:t><w:cr/></w:r>".to_owned(),
                _ => format!(r#"<w:r><w:t xml:space="preserve"> {word} </w:t></w:r>"#),
            };
            out.push_str(&run);
        }
        out.push_str("</w:p>");
    }

    fn table(&mut self, out: &mut String, depth: usize) {
        out.push_str("<w:tbl>");
        if self.below(4) == 0 {
            out.push_str(r#"<w:tblPr><w:tblStyle w:val="HiddenTable"/></w:tblPr>"#);
        }
        if self.below(2) == 0 {
            let columns = 1 + self.below(5) as usize;
            out.push_str(&format!(
                "<w:tblGrid>{}</w:tblGrid>",
                "<w:gridCol/>".repeat(columns)
            ));
        }
        for _ in 0..1 + self.below(4) {
            let wrapper = self.below(5);
            match wrapper {
                1 => out.push_str("<w:sdt><w:sdtContent>"),
                2 => out.push_str("<w:customXml>"),
                _ => {}
            }
            out.push_str("<w:tr>");
            self.row_properties(out);
            for _ in 0..self.below(5) {
                let wrapped = self.below(5) == 1;
                if wrapped {
                    out.push_str("<w:sdt><w:sdtContent>");
                }
                out.push_str("<w:tc>");
                self.cell_properties(out);
                self.blocks(out, depth + 1);
                out.push_str("</w:tc>");
                if wrapped {
                    out.push_str("</w:sdtContent></w:sdt>");
                }
            }
            if self.below(8) == 0 {
                out.push_str(r#"<w:trPr><w:gridBefore w:val="3"/></w:trPr>"#);
            }
            out.push_str("</w:tr>");
            match wrapper {
                1 => out.push_str("</w:sdtContent></w:sdt>"),
                2 => out.push_str("</w:customXml>"),
                _ => {}
            }
        }
        out.push_str("</w:tbl>");
    }

    /// A row's properties: none, one `w:trPr`, two, or one after alternate content.
    fn row_properties(&mut self, out: &mut String) {
        let before = self.pick(&["0", "1", "2", " +2 ", "x"]);
        let after = self.pick(&["0", "1", "3"]);
        let properties = format!(
            r#"<w:trPr><w:gridBefore w:val="{before}"/><w:gridAfter w:val="{after}"/></w:trPr>"#
        );
        match self.below(6) {
            0 | 1 => out.push_str(&properties),
            2 => {
                out.push_str(&properties);
                out.push_str(r#"<w:trPr><w:gridBefore w:val="1"/></w:trPr>"#);
            }
            3 => {
                out.push_str(
                    r#"<mc:AlternateContent><mc:Choice Requires="x"/></mc:AlternateContent>"#,
                );
                out.push_str(&properties);
            }
            _ => {}
        }
    }

    /// A cell's properties, with what may stand before them: alternate content, a
    /// bookmark, a content control, a paragraph, a table, or the properties inside
    /// alternate content.
    fn cell_properties(&mut self, out: &mut String) {
        let span = self.pick(&["1", "2", "3", "0", " +2 ", "x"]);
        let merge = self.pick(&[
            "<w:vMerge/>",
            r#"<w:vMerge w:val="restart"/>"#,
            r#"<w:vMerge w:val="continue"/>"#,
            r#"<w:vMerge w:val="Continue"/>"#,
            r#"<w:vMerge/><w:vMerge w:val="bogus"/>"#,
            "",
            "",
        ]);
        let properties = match self.below(3) {
            0 => format!(r#"<w:tcPr><w:gridSpan w:val="{span}"/>{merge}</w:tcPr>"#),
            1 => format!("<w:tcPr>{merge}</w:tcPr>"),
            _ => String::new(),
        };
        let before = match self.below(10) {
            0 => format!(
                r#"<mc:AlternateContent><mc:Choice Requires="x">{properties}</mc:Choice><mc:Fallback/></mc:AlternateContent>"#
            ),
            1 => {
                r#"<mc:AlternateContent><mc:Choice Requires="x"/></mc:AlternateContent>"#.to_owned()
            }
            2 => r#"<w:bookmarkStart w:id="1" w:name="b"/>"#.to_owned(),
            3 => "<w:sdt><w:sdtContent/></w:sdt>".to_owned(),
            4 => "<w:p/>".to_owned(),
            5 => "<w:tbl><w:tr><w:tc><w:p/></w:tc></w:tr></w:tbl>".to_owned(),
            _ => String::new(),
        };
        out.push_str(&before);
        out.push_str(&properties);
        if self.below(8) == 0 {
            out.push_str(r#"<w:tcPr><w:gridSpan w:val="2"/><w:vMerge/></w:tcPr>"#);
        }
    }

    /// `body` with a few bytes broken: removed, inserted, cut or replaced, all ASCII.
    pub fn broken(&mut self, body: &str) -> String {
        let mut bytes = body.as_bytes().to_vec();
        for _ in 0..1 + self.below(3) {
            if bytes.is_empty() {
                break;
            }
            let at = self.below(bytes.len() as u64) as usize;
            match self.below(5) {
                0 => {
                    bytes.remove(at);
                }
                1 => bytes.insert(at, b"<>/=\"&;:x"[self.below(9) as usize]),
                2 => {
                    let end = (at + 1 + self.below(40) as usize).min(bytes.len());
                    bytes.drain(at..end);
                }
                3 => {
                    let piece = self.pick(&["<w:p>", "</w:tc>", "<w:tr>", "<w:tcPr>", "<w:p/>"]);
                    bytes.splice(at..at, piece.bytes());
                }
                _ => bytes[at] = 0x20 + self.below(95) as u8,
            }
        }
        String::from_utf8(bytes).expect("the body is ASCII")
    }
}
