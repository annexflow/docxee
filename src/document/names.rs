use std::borrow::Borrow;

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

/// The character a `w:noBreakHyphen` reads as, and that becomes one when written.
pub(super) const NO_BREAK_HYPHEN: char = '\u{2011}';

/// Stored states of the complex fields open at some point, such as where a paragraph
/// starts. A state is its innermost field and the state around it, so a state costs a
/// node more than the one it extends and none copies another: the states of a part cost
/// at most a node per field character, however deep fields nest and however many
/// paragraphs start inside them. State 0 has no field open.
#[derive(Default)]
pub(super) struct FieldStates {
    /// Node `i` is state `i + 1`.
    nodes: Vec<FieldNode>,
}

#[derive(Clone, Copy)]
struct FieldNode {
    /// The state around the innermost field.
    parent: u32,
    /// How many of the open fields are in their code, the innermost included.
    code: u32,
}

impl FieldStates {
    /// State `id`, which an [`OpenFields::store`] of these states returned.
    pub(super) fn state(&self, id: u32) -> FieldState<'_> {
        FieldState { states: self, id }
    }

    fn node(&self, id: u32) -> Option<FieldNode> {
        let index = id.checked_sub(1)?;
        Some(self.nodes[index as usize])
    }

    /// How many fields open at state `id` are in their code.
    fn code(&self, id: u32) -> u32 {
        self.node(id).map_or(0, |node| node.code)
    }

    /// The state around the innermost field of state `id`, and whether that field is in
    /// its code; `None` when no field is open.
    fn innermost(&self, id: u32) -> Option<(u32, bool)> {
        let node = self.node(id)?;
        Some((node.parent, node.code > self.code(node.parent)))
    }
}

/// A stored state of the complex fields: those open where a paragraph starts.
#[derive(Clone, Copy)]
pub(super) struct FieldState<'a> {
    states: &'a FieldStates,
    id: u32,
}

impl<'a> FieldState<'a> {
    /// No field open, as where a paragraph outside every field starts.
    #[cfg_attr(not(feature = "markdown"), expect(dead_code))]
    pub(super) fn none() -> Self {
        static NONE: FieldStates = FieldStates { nodes: Vec::new() };
        Self {
            states: &NONE,
            id: 0,
        }
    }

    /// Whether no field is open.
    pub(super) fn is_empty(self) -> bool {
        self.id == 0
    }

    /// The fields open here, to step through what follows.
    pub(super) fn open(self) -> OpenFields<&'a FieldStates> {
        OpenFields::at(self.states, self.id)
    }
}

/// The complex fields open at a point, stepped through `w:fldChar` by `w:fldChar`: a
/// field's code runs from `begin` to `separate`, its result from `separate` to `end`, and
/// text shows only when every open field is in its result. The fields are a stored state
/// and those opened, or moved to their result, since; every step and question costs the
/// same however many fields are open.
pub(super) struct OpenFields<S> {
    states: S,
    /// The stored state under the fields of `own`.
    below: u32,
    /// The fields above `below`, innermost last: whether each is in its result.
    own: Vec<bool>,
    /// How many open fields, in `own` and below it, are in their code.
    code: usize,
}

impl OpenFields<FieldStates> {
    /// No field open, and no state stored.
    pub(super) fn new() -> Self {
        Self::at(FieldStates::default(), 0)
    }

    /// Stores the fields open now and returns the id of their state. Only fields opened,
    /// or moved to their result, since the last store and still open take a node.
    pub(super) fn store(&mut self) -> u32 {
        let mut code = self.states.code(self.below);
        for &result in &self.own {
            code += u32::from(!result);
            self.states.nodes.push(FieldNode {
                parent: self.below,
                code,
            });
            self.below = u32::try_from(self.states.nodes.len())
                .expect("a part holds fewer than 2^32 field characters");
        }
        self.own.clear();
        self.below
    }

    /// The states stored.
    pub(super) fn into_states(mut self) -> FieldStates {
        // The vector doubled while growing; the states live as long as the document.
        self.states.nodes.shrink_to_fit();
        self.states
    }
}

impl<S: Borrow<FieldStates>> OpenFields<S> {
    fn at(states: S, below: u32) -> Self {
        let code = states.borrow().code(below) as usize;
        Self {
            states,
            below,
            own: Vec::new(),
            code,
        }
    }

    /// Moves past a `w:fldChar` whose `w:fldCharType` is `kind`.
    pub(super) fn step(&mut self, kind: Option<&str>) {
        match kind {
            Some("begin") => {
                self.own.push(false);
                self.code += 1;
            }
            Some("separate") => match self.own.last_mut() {
                Some(result) => {
                    if !*result {
                        *result = true;
                        self.code -= 1;
                    }
                }
                // A stored field is not changed: its state may be another paragraph's.
                None => {
                    if let Some((parent, true)) = self.states.borrow().innermost(self.below) {
                        self.below = parent;
                        self.own.push(true);
                        self.code -= 1;
                    }
                }
            },
            Some("end") => match self.own.pop() {
                Some(result) => self.code -= usize::from(!result),
                None => {
                    if let Some((parent, code)) = self.states.borrow().innermost(self.below) {
                        self.below = parent;
                        self.code -= usize::from(code);
                    }
                }
            },
            _ => {}
        }
    }

    /// Whether text at this point is field code, which Word does not show.
    pub(super) fn in_code(&self) -> bool {
        self.code > 0
    }

    /// Whether no field is open.
    pub(super) fn is_empty(&self) -> bool {
        self.below == 0 && self.own.is_empty()
    }
}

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
    pub(super) p_pr_change: NameId,
    pub(super) r: NameId,
    pub(super) r_pr: NameId,
    pub(super) r_pr_change: NameId,
    /// The `w:val` attribute.
    pub(super) val: NameId,
    pub(super) t: NameId,
    pub(super) tab: NameId,
    pub(super) br: NameId,
    pub(super) cr: NameId,
    pub(super) no_break_hyphen: NameId,
    /// The `w:type` and `w:clear` attributes of a break.
    pub(super) break_type: NameId,
    pub(super) break_clear: NameId,
    pub(super) proof_err: NameId,
    pub(super) last_rendered_page_break: NameId,
    pub(super) ruby: NameId,
    pub(super) rt: NameId,
    pub(super) ruby_base: NameId,
    pub(super) perm_start: NameId,
    pub(super) perm_end: NameId,
    pub(super) comment_reference: NameId,
    pub(super) del_instr_text: NameId,
    /// The `w:fldCharType` attribute.
    pub(super) fld_char_type: NameId,
    pub(super) alternate_content: NameId,
    pub(super) sdt: NameId,
    pub(super) sdt_content: NameId,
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
    pub(super) del_text: NameId,
    /// The `w:id`, `w:author` and `w:date` attributes of a tracked change.
    pub(super) id: NameId,
    pub(super) author: NameId,
    pub(super) date: NameId,
    pub(super) xml_space: NameId,
    hides_structure: Vec<NameId>,
    hides_text: Vec<NameId>,
}

impl Names {
    /// Interns the names in the WordprocessingML namespace `w` that an edit uses.
    pub(super) fn new(xot: &mut Xot, w: NamespaceId) -> Self {
        let mc = xot.add_namespace(MC);
        let fallback = xot.add_name_ns(FALLBACK, mc);
        let alternate_content = xot.add_name_ns("AlternateContent", mc);
        let mut name = |local: &str| xot.add_name_ns(local, w);
        let mut hides_structure: Vec<NameId> = HIDES_STRUCTURE.iter().map(|l| name(l)).collect();
        hides_structure.push(fallback);
        let mut hides_text = hides_structure.clone();
        hides_text.extend(HIDES_TEXT.iter().map(|l| name(l)));
        Self {
            p: name("p"),
            p_pr: name("pPr"),
            p_style: name("pStyle"),
            p_pr_change: name("pPrChange"),
            r: name("r"),
            r_pr: name("rPr"),
            r_pr_change: name("rPrChange"),
            val: name("val"),
            t: name("t"),
            tab: name("tab"),
            br: name("br"),
            cr: name("cr"),
            no_break_hyphen: name("noBreakHyphen"),
            break_type: name("type"),
            break_clear: name("clear"),
            proof_err: name("proofErr"),
            last_rendered_page_break: name("lastRenderedPageBreak"),
            ruby: name("ruby"),
            rt: name("rt"),
            ruby_base: name("rubyBase"),
            perm_start: name("permStart"),
            perm_end: name("permEnd"),
            comment_reference: name("commentReference"),
            del_instr_text: name("delInstrText"),
            fld_char_type: name("fldCharType"),
            alternate_content,
            sdt: name("sdt"),
            sdt_content: name("sdtContent"),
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
            del_text: name("delText"),
            id: name("id"),
            author: name("author"),
            date: name("date"),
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

    /// The fields open at a point, as ADR 0003 reads them: a stack, innermost last, of
    /// whether each field is in its result.
    struct Stack(Vec<bool>);

    impl Stack {
        fn step(&mut self, kind: Option<&str>) {
            match kind {
                Some("begin") => self.0.push(false),
                Some("separate") => {
                    if let Some(result) = self.0.last_mut() {
                        *result = true;
                    }
                }
                Some("end") => {
                    self.0.pop();
                }
                _ => {}
            }
        }

        fn in_code(&self) -> bool {
            self.0.contains(&false)
        }
    }

    /// Every sequence of up to seven field characters and paragraph starts reads the same
    /// through stored states as through the stack: while the index steps through the part
    /// and stores a state at each paragraph, and while a paragraph's tree steps on from
    /// the state stored for it. A stored field moved to its result or closed by a later
    /// paragraph stays as it was for the paragraphs before.
    #[test]
    fn stored_states_read_field_characters_as_the_stack_does() {
        /// `None` starts a paragraph; the rest are field character types.
        const SYMBOLS: [Option<Option<&str>>; 5] = [
            None,
            Some(Some("begin")),
            Some(Some("separate")),
            Some(Some("end")),
            Some(Some("other")),
        ];
        for length in 1..=7u32 {
            for mut number in 0..SYMBOLS.len().pow(length) {
                let sequence: Vec<_> = (0..length)
                    .map(|_| {
                        let symbol = SYMBOLS[number % SYMBOLS.len()];
                        number /= SYMBOLS.len();
                        symbol
                    })
                    .collect();
                let mut index = OpenFields::new();
                let mut stack = Stack(Vec::new());
                let mut starts = Vec::new();
                for (at, symbol) in sequence.iter().enumerate() {
                    match symbol {
                        None => starts.push((at, index.store(), stack.0.clone())),
                        Some(kind) => {
                            index.step(*kind);
                            stack.step(*kind);
                        }
                    }
                    assert_eq!(index.in_code(), stack.in_code(), "{sequence:?} at {at}");
                    assert_eq!(index.is_empty(), stack.0.is_empty(), "{sequence:?} at {at}");
                }
                let states = index.into_states();
                for (start, id, open) in starts {
                    let mut tree = states.state(id).open();
                    let mut stack = Stack(open);
                    assert_eq!(tree.in_code(), stack.in_code(), "{sequence:?} at {start}");
                    assert_eq!(
                        tree.is_empty(),
                        stack.0.is_empty(),
                        "{sequence:?} at {start}"
                    );
                    for (at, kind) in sequence.iter().enumerate().skip(start + 1) {
                        if let Some(kind) = kind {
                            tree.step(*kind);
                            stack.step(*kind);
                        }
                        assert_eq!(tree.in_code(), stack.in_code(), "{sequence:?} at {at}");
                        assert_eq!(tree.is_empty(), stack.0.is_empty(), "{sequence:?} at {at}");
                    }
                }
            }
        }
    }
}
