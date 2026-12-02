use xot::{NameId, NamespaceId, Xot};

use crate::xml::MC;

/// WordprocessingML elements inside a paragraph that do not take part in its inline
/// structure: properties, nested paragraphs of text boxes and embedded objects. The
/// fallback branch of `mc:AlternateContent` is hidden as well.
pub(super) const HIDES_STRUCTURE: [&str; 8] = [
    "p", "pPr", "rPr", "sdtPr", "sdtEndPr", "drawing", "pict", "object",
];

/// WordprocessingML elements whose runs are not part of the current text: tracked
/// deletions and the source of tracked moves.
pub(super) const HIDES_TEXT: [&str; 2] = ["del", "moveFrom"];

/// Local name of the hidden branch of `mc:AlternateContent`.
pub(super) const FALLBACK: &str = "Fallback";

/// Whether a paragraph's text skips an element: `word` tells whether the element is in
/// the document's WordprocessingML namespace, `compatibility` whether it is in the markup
/// compatibility namespace.
pub(super) fn hides_text(word: bool, compatibility: bool, local: &str) -> bool {
    let hidden_word = HIDES_STRUCTURE.contains(&local) || HIDES_TEXT.contains(&local);
    (word && hidden_word) || (compatibility && local == FALLBACK)
}

/// Interned names of the elements an edit looks at, in one paragraph's tree.
pub(super) struct Names {
    pub(super) p: NameId,
    pub(super) p_pr: NameId,
    pub(super) p_style: NameId,
    pub(super) r: NameId,
    pub(super) r_pr: NameId,
    pub(super) r_style: NameId,
    pub(super) vanish: NameId,
    pub(super) spec_vanish: NameId,
    /// The `w:val` attribute.
    pub(super) val: NameId,
    pub(super) t: NameId,
    pub(super) tab: NameId,
    pub(super) br: NameId,
    pub(super) cr: NameId,
    pub(super) sdt: NameId,
    pub(super) custom_xml: NameId,
    pub(super) custom_xml_pr: NameId,
    pub(super) smart_tag: NameId,
    pub(super) smart_tag_pr: NameId,
    pub(super) hyperlink: NameId,
    pub(super) dir: NameId,
    pub(super) bdo: NameId,
    pub(super) fld_simple: NameId,
    pub(super) fld_char: NameId,
    pub(super) instr_text: NameId,
    pub(super) bookmark_start: NameId,
    pub(super) bookmark_end: NameId,
    pub(super) comment_range_start: NameId,
    pub(super) comment_range_end: NameId,
    pub(super) ins: NameId,
    pub(super) del: NameId,
    pub(super) move_from: NameId,
    pub(super) move_to: NameId,
    pub(super) move_from_range_start: NameId,
    pub(super) move_from_range_end: NameId,
    pub(super) move_to_range_start: NameId,
    pub(super) move_to_range_end: NameId,
    pub(super) xml_space: NameId,
    hides_structure: Vec<NameId>,
    hides_text: Vec<NameId>,
}

impl Names {
    /// Interns the names in the WordprocessingML namespace `w` that an edit uses.
    pub(super) fn new(xot: &mut Xot, w: NamespaceId) -> Self {
        let mc = xot.add_namespace(MC);
        let fallback = xot.add_name_ns(FALLBACK, mc);
        let mut name = |local: &str| xot.add_name_ns(local, w);
        let mut hides_structure: Vec<NameId> = HIDES_STRUCTURE.iter().map(|l| name(l)).collect();
        hides_structure.push(fallback);
        let mut hides_text = hides_structure.clone();
        hides_text.extend(HIDES_TEXT.iter().map(|l| name(l)));
        Self {
            p: name("p"),
            p_pr: name("pPr"),
            p_style: name("pStyle"),
            r: name("r"),
            r_pr: name("rPr"),
            r_style: name("rStyle"),
            vanish: name("vanish"),
            spec_vanish: name("specVanish"),
            val: name("val"),
            t: name("t"),
            tab: name("tab"),
            br: name("br"),
            cr: name("cr"),
            sdt: name("sdt"),
            custom_xml: name("customXml"),
            custom_xml_pr: name("customXmlPr"),
            smart_tag: name("smartTag"),
            smart_tag_pr: name("smartTagPr"),
            hyperlink: name("hyperlink"),
            dir: name("dir"),
            bdo: name("bdo"),
            fld_simple: name("fldSimple"),
            fld_char: name("fldChar"),
            instr_text: name("instrText"),
            bookmark_start: name("bookmarkStart"),
            bookmark_end: name("bookmarkEnd"),
            comment_range_start: name("commentRangeStart"),
            comment_range_end: name("commentRangeEnd"),
            ins: name("ins"),
            del: name("del"),
            move_from: name("moveFrom"),
            move_to: name("moveTo"),
            move_from_range_start: name("moveFromRangeStart"),
            move_from_range_end: name("moveFromRangeEnd"),
            move_to_range_start: name("moveToRangeStart"),
            move_to_range_end: name("moveToRangeEnd"),
            xml_space: xot.xml_space_name(),
            hides_structure,
            hides_text,
        }
    }

    /// The tree counterpart of [`hides_text`].
    pub(super) fn hides_text(&self, name: NameId) -> bool {
        self.hides_text.contains(&name)
    }

    /// Subtrees that do not take part in a paragraph's inline structure.
    pub(super) fn hides_structure(&self, name: NameId) -> bool {
        self.hides_structure.contains(&name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_names_are_exactly_the_listed_elements() {
        for local in HIDES_STRUCTURE.iter().chain(&HIDES_TEXT) {
            assert!(hides_text(true, false, local), "{local}");
            assert!(!hides_text(false, false, local), "{local}");
        }
        for local in [
            "r",
            "t",
            "tab",
            "br",
            "ins",
            "moveTo",
            "hyperlink",
            "sdt",
            "sdtContent",
        ] {
            assert!(!hides_text(true, false, local), "{local}");
        }
        assert!(hides_text(false, true, FALLBACK));
        assert!(!hides_text(true, false, FALLBACK));
    }
}
