//! Runs: the look of a stretch of text, and the text written as `w:t`, `w:tab` and
//! `w:br` children of runs.

/// The monospace font of code, present on Windows and macOS alike.
const MONO: &str = "Courier New";
/// The colour of a hyperlink, the one Office themes give it.
const LINK_COLOR: &str = "0563C1";

/// How text looks: each mark open around it adds to the look of its paragraph.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct Look {
    pub(super) bold: bool,
    pub(super) italic: bool,
    pub(super) strike: bool,
    pub(super) mono: bool,
    pub(super) link: bool,
}

impl Look {
    /// Appends the run properties of the look, in the order the schema gives `w:rPr`,
    /// which Word holds documents to; nothing for plain text.
    fn write_properties(self, out: &mut String) {
        if self == Self::default() {
            return;
        }
        out.push_str("<w:rPr>");
        if self.mono {
            out.push_str(r#"<w:rFonts w:ascii=""#);
            out.push_str(MONO);
            out.push_str(r#"" w:hAnsi=""#);
            out.push_str(MONO);
            out.push_str(r#"" w:cs=""#);
            out.push_str(MONO);
            out.push_str(r#""/>"#);
        }
        if self.bold {
            out.push_str("<w:b/><w:bCs/>");
        }
        if self.italic {
            out.push_str("<w:i/><w:iCs/>");
        }
        if self.strike {
            out.push_str("<w:strike/>");
        }
        if self.link {
            out.push_str(r#"<w:color w:val=""#);
            out.push_str(LINK_COLOR);
            out.push_str(r#""/><w:u w:val="single"/>"#);
        }
        out.push_str("</w:rPr>");
    }
}

/// The runs of a paragraph being written: the look of the open run, whether its `w:t` is
/// open, and the line breaks waiting for the next text.
///
/// Text of one look goes into one run, however many pieces the parser splits it into: it
/// splits at every character that could be markup.
#[derive(Debug, Default)]
pub(super) struct Runs {
    open: Option<Look>,
    text: bool,
    breaks: u32,
}

impl Runs {
    /// Appends `text` in `look`, in the open run when it has that look.
    ///
    /// A tab is a `w:tab`. A line feed is not written at once but counted, and written as
    /// a `w:br` before the next text, so that the line feed that ends a code block adds no
    /// empty line. A carriage return and every character XML 1.0 does not allow are left
    /// out: one of them would make the whole part unreadable.
    pub(super) fn push(&mut self, out: &mut String, text: &str, look: Look) {
        let mut plain = 0;
        for (at, c) in text.char_indices() {
            if !matches!(c, '&' | '<' | '>' | '\t' | '\n' | '\r') && is_xml_char(c) {
                continue;
            }
            self.text(out, &text[plain..at], look);
            plain = at + c.len_utf8();
            match c {
                '&' => self.text(out, "&amp;", look),
                '<' => self.text(out, "&lt;", look),
                '>' => self.text(out, "&gt;", look),
                '\n' => self.line_break(),
                '\t' => {
                    self.open(out, look);
                    self.close_text(out);
                    out.push_str("<w:tab/>");
                }
                // A carriage return, or a character XML does not allow.
                _ => {}
            }
        }
        self.text(out, &text[plain..], look);
    }

    /// Counts a line break, written before the next text.
    pub(super) fn line_break(&mut self) {
        self.breaks = self.breaks.saturating_add(1);
    }

    /// Closes the open run, before markup that is not part of one.
    pub(super) fn close(&mut self, out: &mut String) {
        self.close_text(out);
        if self.open.take().is_some() {
            out.push_str("</w:r>");
        }
    }

    /// Closes the runs at the end of their paragraph. The last line break waiting ends the
    /// block and is dropped; the ones before it are empty lines of it, as at the end of a
    /// code block.
    pub(super) fn finish(&mut self, out: &mut String) {
        if self.breaks > 1 {
            self.breaks -= 1;
            self.open(out, self.open.unwrap_or_default());
        }
        self.breaks = 0;
        self.close(out);
    }

    /// Makes the open run one of `look`, and writes the breaks waiting.
    fn open(&mut self, out: &mut String, look: Look) {
        if self.open != Some(look) {
            self.close(out);
            out.push_str("<w:r>");
            look.write_properties(out);
            self.open = Some(look);
        }
        if self.breaks > 0 {
            self.close_text(out);
            for _ in 0..self.breaks {
                out.push_str("<w:br/>");
            }
            self.breaks = 0;
        }
    }

    fn open_text(&mut self, out: &mut String) {
        if !self.text {
            out.push_str(r#"<w:t xml:space="preserve">"#);
            self.text = true;
        }
    }

    fn close_text(&mut self, out: &mut String) {
        if self.text {
            out.push_str("</w:t>");
            self.text = false;
        }
    }

    /// Appends text that is escaped already.
    fn text(&mut self, out: &mut String, text: &str, look: Look) {
        if text.is_empty() {
            return;
        }
        self.open(out, look);
        self.open_text(out);
        out.push_str(text);
    }
}

/// Whether XML 1.0 allows the character in a document.
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r') || (c >= ' ' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn written(pieces: &[(&str, Look)]) -> String {
        let mut out = String::new();
        let mut runs = Runs::default();
        for (text, look) in pieces {
            runs.push(&mut out, text, *look);
        }
        runs.finish(&mut out);
        out
    }

    const PLAIN: Look = Look {
        bold: false,
        italic: false,
        strike: false,
        mono: false,
        link: false,
    };
    const BOLD: Look = Look {
        bold: true,
        ..PLAIN
    };

    /// Markup in the text is text: a `<w:p>` written unescaped would end the paragraph,
    /// and a control character would make the part unreadable by any XML parser.
    #[test]
    fn markup_is_escaped_and_characters_xml_cannot_hold_are_dropped() {
        assert_eq!(
            written(&[("a<w:p/> & \u{0}\u{1}\u{FFFE}\rb>", PLAIN)]),
            r#"<w:r><w:t xml:space="preserve">a&lt;w:p/&gt; &amp; b&gt;</w:t></w:r>"#
        );
        assert_eq!(written(&[("\u{0}\r", PLAIN)]), "", "no empty run");
    }

    /// The parser splits text at every character that could be markup; a run for each
    /// piece made plain brackets cost forty times their size.
    #[test]
    fn pieces_of_one_look_share_a_run() {
        assert_eq!(
            written(&[
                ("[", PLAIN),
                ("]", PLAIN),
                ("b", BOLD),
                ("c", BOLD),
                ("d", PLAIN)
            ]),
            concat!(
                r#"<w:r><w:t xml:space="preserve">[]</w:t></w:r>"#,
                r#"<w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space="preserve">bc</w:t></w:r>"#,
                r#"<w:r><w:t xml:space="preserve">d</w:t></w:r>"#
            )
        );
    }

    /// A tab written in `w:t` reads as a space in Word; the line feed that ends a code
    /// block would add an empty line under it, while the empty lines before it are its
    /// content.
    #[test]
    fn tabs_are_elements_and_only_the_last_line_feed_is_dropped() {
        assert_eq!(
            written(&[("\n\ta\n\nb\n", PLAIN)]),
            concat!(
                r#"<w:r><w:br/><w:tab/><w:t xml:space="preserve">a</w:t>"#,
                r#"<w:br/><w:br/><w:t xml:space="preserve">b</w:t></w:r>"#
            )
        );
        assert_eq!(
            written(&[("a\n\n\n", BOLD)]),
            concat!(
                r#"<w:r><w:rPr><w:b/><w:bCs/></w:rPr><w:t xml:space="preserve">a</w:t>"#,
                r#"<w:br/><w:br/></w:r>"#
            )
        );
    }

    /// Word refuses a document whose run properties are out of the schema's order.
    #[test]
    fn properties_follow_the_schema_order() {
        let look = Look {
            bold: true,
            italic: true,
            strike: true,
            mono: true,
            link: true,
        };
        assert_eq!(
            written(&[("x", look)]),
            concat!(
                r#"<w:r><w:rPr><w:rFonts w:ascii="Courier New" w:hAnsi="Courier New" "#,
                r#"w:cs="Courier New"/><w:b/><w:bCs/><w:i/><w:iCs/><w:strike/>"#,
                r#"<w:color w:val="0563C1"/><w:u w:val="single"/></w:rPr>"#,
                r#"<w:t xml:space="preserve">x</w:t></w:r>"#
            )
        );
    }
}
