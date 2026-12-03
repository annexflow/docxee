//! Which styles hide text: `w:vanish` in `styles.xml`, resolved through `w:basedOn`, and the
//! rule both readers of a paragraph apply to a run; and, for the outline, the names of the
//! paragraph styles that paragraphs name.
//!
//! Only what changes an answer is kept. An id that names no style of its kind gets what the
//! default style of that kind sets, so a style that comes to the same is not stored, and
//! what the styles cost follows what they say about hiding, not how many there are. Names
//! are read in a reading of their own, once the main part is indexed, for the ids its
//! paragraphs name.

use std::collections::HashMap;
use std::fmt;
use std::hash::{BuildHasher, RandomState};
use std::io::BufRead;
use std::iter;

use quick_xml::events::Event;

use super::block_style::StyleNames;
use crate::Limits;
use crate::xml::{ScanError, Scanned, Scanner, skip_byte_order_mark};

/// The styles of a document that decide whether text is hidden.
///
/// A run is hidden when it has `w:specVanish`, or else by the first of these that says
/// anything: its own `w:vanish`, its character style, its paragraph's style, its table's
/// style, the document defaults. `w:vanish` is a toggle property in OOXML; docxee reads it as
/// a plain switch, which is how Word writes it in practice.
#[derive(Debug, Default)]
pub(super) struct Hiding {
    paragraph: Answers,
    character: Answers,
    table: Answers,
    document_default: Option<bool>,
}

/// What a run's own properties say about hiding it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct RunFormat {
    /// `w:vanish` on the run.
    direct: Option<bool>,
    /// `w:specVanish` on the run, which hides it whatever else says.
    special: bool,
    /// What the run's character style sets.
    style: Option<bool>,
}

impl RunFormat {
    /// Takes one child of a run's `w:rPr`, by local name and `w:val`.
    pub(super) fn apply(&mut self, local: &str, value: Option<&str>, hiding: &Hiding) {
        match local {
            "vanish" => self.direct = Some(value.is_none_or(on)),
            "specVanish" => self.special = value.is_none_or(on),
            "rStyle" => self.style = value.and_then(|id| hiding.character_style(id)),
            _ => {}
        }
    }
}

impl Hiding {
    /// Reads a styles part and returns what it says, or what a second reading needs, with
    /// the number of bytes read, byte order mark included.
    ///
    /// The styles that set `w:vanish` or name a base are kept while the part is read and
    /// resolved when it ends ([`Graph`]); a style that does neither is not kept. Its id
    /// matters only when the default style of its kind sets something, since naming it then
    /// differs from naming no style, and the part is then read again for those ids, up to
    /// the last such style ([`FirstReading::Again`]).
    pub(super) fn read(
        input: impl BufRead,
        limits: &Limits,
    ) -> Result<(FirstReading, u64), StylesError> {
        let mut paragraph = Graph::default();
        let mut character = Graph::default();
        let mut table = Graph::default();
        let (document_default, length) = scan(input, limits, u64::MAX, false, |style, end| {
            match style.kind {
                Some(Kind::Paragraph) => paragraph.add(style, end),
                Some(Kind::Character) => character.add(style, end),
                Some(Kind::Table) => table.add(style, end),
                None => Ok(()),
            }
        })?;
        for graph in [&mut paragraph, &mut character, &mut table] {
            graph.resolve();
        }
        let hiding = Self {
            paragraph: paragraph.answers(paragraph.fallback()),
            character: character.answers(None),
            table: table.answers(table.fallback()),
            document_default,
        };
        drop(character);
        let wanted = |graph: Graph, answers: &Answers| {
            (answers.fallback.is_some() && graph.last_blank.is_some()).then_some(graph)
        };
        let paragraph = wanted(paragraph, &hiding.paragraph);
        let table = wanted(table, &hiding.table);
        let until = paragraph
            .iter()
            .chain(&table)
            .filter_map(|graph| graph.last_blank)
            .max();
        let reading = match until {
            None => FirstReading::Done(Box::new(hiding)),
            Some(until) => FirstReading::Again(Box::new(SecondReading {
                paragraph,
                table,
                hiding,
                until,
            })),
        };
        Ok((reading, length))
    }

    /// Whether a run is hidden, given its own properties and what its paragraph's style and
    /// its table's style set.
    pub(super) fn hidden(
        &self,
        run: RunFormat,
        paragraph: Option<bool>,
        table: Option<bool>,
    ) -> bool {
        run.special
            || run
                .direct
                .or(run.style)
                .or(paragraph)
                .or(table)
                .or(self.document_default)
                .unwrap_or(false)
    }

    /// What a character style sets, through its `w:basedOn` chain.
    pub(super) fn character_style(&self, id: &str) -> Option<bool> {
        self.character.get(Some(id))
    }

    /// What a paragraph style sets, through its `w:basedOn` chain. A paragraph without a
    /// style, or naming one that does not exist, has the default paragraph style.
    pub(super) fn paragraph_style(&self, id: Option<&str>) -> Option<bool> {
        self.paragraph.get(id)
    }

    /// What a table style sets, the same way as [`Hiding::paragraph_style`]. A table style
    /// that hides text in any of its conditional parts (first row, banded columns and so on)
    /// counts as hiding all of the table's text: docxee does not work out which cells those
    /// parts cover, and errs toward hiding.
    pub(super) fn table_style(&self, id: Option<&str>) -> Option<bool> {
        self.table.get(id)
    }
}

#[cfg(test)]
impl Hiding {
    /// Reads a styles part held in memory, twice when the first reading asks for it.
    pub(super) fn read_bytes(xml: &[u8], limits: &Limits) -> Result<Self, StylesError> {
        match Self::read(xml, limits)?.0 {
            FirstReading::Done(hiding) => Ok(*hiding),
            FirstReading::Again(second) => second.read(xml, limits),
        }
    }
}

/// What the first reading of a styles part found.
#[derive(Debug)]
pub(super) enum FirstReading {
    /// What the styles say: the part need not be read again.
    Done(Box<Hiding>),
    /// The default paragraph or table style sets something, so a style of its kind that sets
    /// nothing and names no base answers differently from an id that names no style. Those
    /// styles were not kept: [`SecondReading::read`] reads the part again for their ids.
    Again(Box<SecondReading>),
}

/// What a second reading of a styles part adds to: the answers of the first, and the styles
/// of each kind whose blank ids it wants.
#[derive(Debug)]
pub(super) struct SecondReading {
    paragraph: Option<Graph>,
    table: Option<Graph>,
    hiding: Hiding,
    /// Where the last style whose id the reading wants ends: it stops there.
    until: u64,
}

impl SecondReading {
    /// Reads the styles part again, up to the end of the last style it wants, and keeps the
    /// id of every style that sets nothing and names no base, of a kind whose default style
    /// sets something, unless a later style of that id was kept: the last style of an id is
    /// the one that counts.
    pub(super) fn read(
        mut self,
        input: impl BufRead,
        limits: &Limits,
    ) -> Result<Hiding, StylesError> {
        scan(input, limits, self.until, false, |style, end| {
            let (graph, answers) = match style.kind {
                Some(Kind::Paragraph) => (&self.paragraph, &mut self.hiding.paragraph),
                Some(Kind::Table) => (&self.table, &mut self.hiding.table),
                Some(Kind::Character) | None => return Ok(()),
            };
            if let (Some(graph), Some(id)) = (graph, style.blank_id())
                && !graph.holds(id)
            {
                answers
                    .insert(id, None)
                    .ok_or(StylesError::TooManyStyles { read: end })?;
            }
            Ok(())
        })?;
        self.hiding.paragraph.shrink_to_fit();
        self.hiding.table.shrink_to_fit();
        Ok(self.hiding)
    }
}

/// Reads a styles part for the names of the paragraph styles whose ids `named` holds and of
/// the default paragraph style, the first that `w:default` turns on. Of the styles that
/// share an id, the last counts, as for what they hide; a style without a `w:name` has no
/// name, and one with several, the first. No other style is kept.
pub(super) fn read_names(
    input: impl BufRead,
    limits: &Limits,
    named: impl Fn(&str) -> bool,
) -> Result<StyleNames, StylesError> {
    let mut styles: HashMap<Box<str>, Option<Box<str>>> = HashMap::new();
    let mut default: Option<Option<Box<str>>> = None;
    scan(input, limits, u64::MAX, true, |style, _| {
        if style.kind != Some(Kind::Paragraph) {
            return Ok(());
        }
        if style.default && default.is_none() {
            default = Some(style.id().map(Box::from));
        }
        let Some(id) = style.id() else {
            return Ok(());
        };
        let name = || style.name.get().map(Box::from);
        let is_default = matches!(&default, Some(Some(default)) if **default == *id);
        if let Some(kept) = styles.get_mut(id) {
            *kept = name();
        } else if is_default || named(id) {
            styles.insert(id.into(), name());
        }
        Ok(())
    })?;
    styles.shrink_to_fit();
    Ok(StyleNames::new(styles, default.flatten()))
}

/// Why a styles part was not read for what its styles hide.
#[derive(Debug)]
pub(super) enum StylesError {
    /// The scan refused the part or its input failed.
    Scan(ScanError),
    /// The part names more distinct style ids than [`MOST_NAMES`]: it was read up to `read`
    /// bytes, the end of the style with one id too many.
    TooManyStyles { read: u64 },
}

impl From<ScanError> for StylesError {
    fn from(error: ScanError) -> Self {
        Self::Scan(error)
    }
}

/// Reads a styles part and hands `each` every `w:style` child of the root once its element
/// ends, in document order, with the number of bytes read up to that end, byte order mark
/// included, and stops after the first style that ends at `until` or later. The style's
/// first `w:name` is read only when `names` asks for it. Returns what the document defaults
/// set and the number of bytes read: the length of the part, unless the reading stopped at
/// a style.
fn scan(
    mut input: impl BufRead,
    limits: &Limits,
    until: u64,
    names: bool,
    mut each: impl FnMut(&StyleElement, u64) -> Result<(), StylesError>,
) -> Result<(Option<bool>, u64), StylesError> {
    let offset = skip_byte_order_mark(&mut input)?;
    let mut scanner = Scanner::new(input, limits);
    let mut style = StyleElement::default();
    let mut document_default = None;
    // Local names from the root down, for the WordprocessingML elements that matter.
    let mut path: Vec<Local> = Vec::new();
    loop {
        let Scanned {
            space,
            event,
            namespaces,
            ..
        } = scanner.next()?;
        let (element, empty) = match &event {
            Event::Start(element) => (element, false),
            Event::Empty(element) => (element, true),
            Event::End(_) => {
                if path.pop() == Some(Local::Style) && path == [Local::Styles] {
                    let end = offset + scanner.position();
                    each(&style, end)?;
                    if end >= until {
                        break;
                    }
                }
                continue;
            }
            Event::Eof => break,
            _ => continue,
        };
        let local = if space.word_uri().is_some() {
            Local::of(element.local_name().as_ref())
        } else {
            Local::Other
        };
        let value = |name: &str| namespaces.attribute(element, space, name);
        match (path.as_slice(), local) {
            ([Local::Styles], Local::Style) => {
                style.kind = match value("type").as_deref() {
                    None | Some("paragraph") => Some(Kind::Paragraph),
                    Some("character") => Some(Kind::Character),
                    Some("table") => Some(Kind::Table),
                    Some(_) => None,
                };
                style.id.set(value("styleId").as_deref());
                style.default = value("default").is_some_and(|value| on(&value));
                style.based_on.set(None);
                style.vanish = None;
                style.conditional_vanish = false;
                style.name.set(None);
                style.named = false;
                if empty {
                    let end = offset + scanner.position();
                    each(&style, end)?;
                    if end >= until {
                        break;
                    }
                }
            }
            ([Local::Styles, Local::Style], Local::BasedOn) => {
                style.based_on.set(value("val").as_deref());
            }
            ([Local::Styles, Local::Style], Local::Name) if names && !style.named => {
                style.name.set(value("val").as_deref());
                style.named = true;
            }
            ([Local::Styles, Local::Style, Local::RPr], Local::Vanish) => {
                style.vanish = Some(value("val").as_deref().is_none_or(on));
            }
            ([Local::Styles, Local::Style, Local::TblStylePr, Local::RPr], Local::Vanish) => {
                style.conditional_vanish |= value("val").as_deref().is_none_or(on);
            }
            (
                [
                    Local::Styles,
                    Local::DocDefaults,
                    Local::RPrDefault,
                    Local::RPr,
                ],
                Local::Vanish,
            ) => document_default = Some(value("val").as_deref().is_none_or(on)),
            _ => {}
        }
        if !empty {
            path.push(local);
        }
    }
    Ok((document_default, offset + scanner.position()))
}

/// What the styles of one kind set, kept only where it differs from what an id that names
/// no style of the kind gets.
#[derive(Debug, Default)]
struct Answers {
    /// What an id that names no style of this kind gets: what the default style sets, and
    /// nothing for character styles, which have no default.
    fallback: Option<bool>,
    /// The ids of the styles that set something else.
    ids: Names,
    /// What each of `ids` sets, by its number.
    sets: Vec<Option<bool>>,
}

impl Answers {
    fn with_capacity(fallback: Option<bool>, ids: usize, bytes: usize) -> Self {
        Self {
            fallback,
            ids: Names::with_capacity(ids, bytes),
            sets: Vec::with_capacity(ids),
        }
    }

    /// What the style `id` sets, through its `w:basedOn` chain; for no id, or one that names
    /// no style of this kind, the fallback.
    fn get(&self, id: Option<&str>) -> Option<bool> {
        id.and_then(|id| self.ids.get(id))
            .map_or(self.fallback, |number| self.sets[number as usize])
    }

    /// Records what style `id` sets; `None` when `id` is new and [`MOST_NAMES`] ids are held.
    fn insert(&mut self, id: &str, set: Option<bool>) -> Option<()> {
        let number = self.ids.insert(id, MOST_NAMES)? as usize;
        if number == self.sets.len() {
            self.sets.push(set);
        } else {
            self.sets[number] = set;
        }
        Some(())
    }

    fn shrink_to_fit(&mut self) {
        self.ids.shrink_to_fit();
        self.sets.shrink_to_fit();
    }
}

/// The styles of one kind while the part is read: what each sets itself and the id of its
/// base, by interned id, so that chains are resolved once the part ends, when the last style
/// of each id is known. A style that sets nothing and names no base is not kept: in a chain
/// it answers as an absent one does, and the last style of an id counts, so it only takes
/// back a style of its id kept before it.
///
/// A style kept interns its id and the id of the base it names, so one whose base no other
/// style kept has takes two. An id costs its bytes, eight bytes where it ends, a slot of four
/// bytes in a table between three eighths and three quarters full, a byte of state and four
/// bytes of base: its length and 18 to 24 bytes, up to twice that while the vectors grow by
/// doubling. The table grows by rehashing the ids from where they are written, so the old
/// one is freed before the new one is allocated.
#[derive(Debug, Default)]
struct Graph {
    /// The ids of the styles kept and of the bases they name.
    names: Names,
    /// What the style of each id sets, by the id's number.
    states: Vec<State>,
    /// The base of each id whose style inherits, by the id's number.
    bases: Vec<u32>,
    /// The id of the first style of this kind marked as the default, once one is read:
    /// `Some(None)` when that style has no id.
    default: Option<Option<Box<str>>>,
    /// Where the last style of this kind with an id that sets nothing and names no base
    /// ends, once one is read: a second reading for such ids stops there.
    last_blank: Option<u64>,
}

impl Graph {
    /// Takes a style of this kind as it was read, ending at byte `end` of the part; a later
    /// style of the same id replaces it.
    fn add(&mut self, style: &StyleElement, end: u64) -> Result<(), StylesError> {
        if style.default && self.default.is_none() {
            self.default = Some(style.id().map(Box::from));
        }
        let Some(id) = style.id() else {
            return Ok(());
        };
        let too_many = || StylesError::TooManyStyles { read: end };
        match (style.sets(), style.based_on()) {
            (Some(set), _) => {
                let number = self.intern(id).ok_or_else(too_many)?;
                self.states[number as usize] = State::Sets(Some(set));
            }
            (None, Some(base)) => {
                let base = self.intern(base).ok_or_else(too_many)?;
                let number = self.intern(id).ok_or_else(too_many)? as usize;
                self.states[number] = State::Inherits;
                self.bases[number] = base;
            }
            (None, None) => {
                self.last_blank = Some(end);
                if let Some(number) = self.names.get(id) {
                    self.states[number as usize] = State::Absent;
                }
            }
        }
        Ok(())
    }

    /// The number of `id`, interned if it is new; `None` when [`MOST_NAMES`] ids are held.
    fn intern(&mut self, id: &str) -> Option<u32> {
        let number = self.names.insert(id, MOST_NAMES)?;
        if number as usize == self.states.len() {
            self.states.push(State::Absent);
            self.bases.push(0);
        }
        Some(number)
    }

    /// Resolves every style that inherits to what the first style along its chain of bases
    /// sets, or to nothing when the chain reaches an absent style or comes back on itself.
    /// The chain is walked once to find the answer and once more to set it, so every style
    /// is resolved once and a long chain costs its length and no list of its own.
    fn resolve(&mut self) {
        for start in 0..self.states.len() {
            if self.states[start] != State::Inherits {
                continue;
            }
            let mut current = start;
            let set = loop {
                match self.states[current] {
                    State::Inherits => {
                        self.states[current] = State::Visiting;
                        current = self.bases[current] as usize;
                    }
                    State::Sets(set) => break set,
                    State::Absent | State::Visiting => break None,
                }
            };
            let mut current = start;
            while self.states[current] == State::Visiting {
                self.states[current] = State::Sets(set);
                current = self.bases[current] as usize;
            }
        }
    }

    /// What an id that names no style of this kind gets, once resolved: what the default
    /// style sets.
    fn fallback(&self) -> Option<bool> {
        let Some(Some(id)) = &self.default else {
            return None;
        };
        self.names
            .get(id)
            .and_then(|number| match self.states[number as usize] {
                State::Sets(set) => set,
                State::Absent | State::Inherits | State::Visiting => None,
            })
    }

    /// The answers of the resolved styles that differ from `fallback`.
    fn answers(&self, fallback: Option<bool>) -> Answers {
        let differing = || {
            self.names
                .iter()
                .zip(&self.states)
                .filter_map(move |(id, state)| match *state {
                    State::Sets(set) if set != fallback => Some((id, set)),
                    _ => None,
                })
        };
        let (ids, bytes) =
            differing().fold((0, 0), |(ids, bytes), (id, _)| (ids + 1, bytes + id.len()));
        let mut answers = Answers::with_capacity(fallback, ids, bytes);
        for (id, set) in differing() {
            answers
                .insert(id, set)
                .expect("the answers' ids are ids of the graph, which hold no more than fit");
        }
        answers
    }

    /// Whether a style of id `id` was kept.
    fn holds(&self, id: &str) -> bool {
        self.names
            .get(id)
            .is_some_and(|number| self.states[number as usize] != State::Absent)
    }
}

/// What the style of an id in a [`Graph`] sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum State {
    /// No style of the id is kept: none has it, or the last one read sets nothing and names
    /// no base.
    Absent,
    /// The style sets nothing itself and takes what its base sets.
    Inherits,
    /// The style is on the chain being resolved.
    Visiting,
    /// What the style sets, itself or through its bases.
    Sets(Option<bool>),
}

/// The most strings a [`Names`] numbers: a slot holds a string's number plus one in a `u32`.
/// Only a styles part of tens of gigabytes names that many ids. Unit tests lower it, so that
/// a part they build reaches it.
const MOST_NAMES: usize = if cfg!(test) {
    1 << 12
} else {
    u32::MAX as usize
};

/// Distinct strings in one buffer, numbered in the order they were first inserted. A string
/// costs its bytes, eight bytes where it ends and a slot of four bytes in a table at most
/// three quarters full, where a map of boxed strings adds an allocation for each string and
/// a bucket of at least twenty-four bytes. [`StyleIds`](super::block_style::StyleIds) keeps
/// the ids that paragraphs name in one of its own.
#[derive(Default)]
pub(super) struct Names {
    /// The strings, one after another.
    text: String,
    /// Where each string ends in `text`.
    ends: Vec<usize>,
    /// The strings by hash, probed linearly: a slot holds a string's number plus one, or zero
    /// when it is free. Its length is zero or a power of two.
    slots: Vec<u32>,
    hasher: RandomState,
}

impl Names {
    fn with_capacity(names: usize, bytes: usize) -> Self {
        Self {
            text: String::with_capacity(bytes),
            ends: Vec::with_capacity(names),
            slots: if names == 0 {
                Vec::new()
            } else {
                vec![0; table_size(names)]
            },
            hasher: RandomState::new(),
        }
    }

    pub(super) fn len(&self) -> usize {
        self.ends.len()
    }

    /// The strings in the order of their numbers.
    pub(super) fn iter(&self) -> impl Iterator<Item = &str> {
        iter::once(0)
            .chain(self.ends.iter().copied())
            .zip(&self.ends)
            .map(|(start, &end)| &self.text[start..end])
    }

    pub(super) fn name(&self, number: u32) -> &str {
        let number = number as usize;
        let start = number
            .checked_sub(1)
            .map_or(0, |previous| self.ends[previous]);
        &self.text[start..self.ends[number]]
    }

    /// The number of `name`, if it was inserted.
    pub(super) fn get(&self, name: &str) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        self.find(name, self.hash(name)).ok()
    }

    /// The number of `name`, inserted if it is new; `None` when it is new and `most` strings,
    /// or as many as a `u32` numbers, are held. The name is hashed and probed for once,
    /// unless the table grows.
    pub(super) fn insert(&mut self, name: &str, most: usize) -> Option<u32> {
        let hash = self.hash(name);
        let free = if self.slots.is_empty() {
            None
        } else {
            match self.find(name, hash) {
                Ok(number) => return Some(number),
                Err(free) => Some(free),
            }
        };
        if self.len() >= most {
            return None;
        }
        let taken = u32::try_from(self.len() + 1).ok()?;
        let slot = match free {
            Some(slot) if (self.len() + 1) * 4 <= self.slots.len() * 3 => slot,
            _ => {
                self.rehash(table_size(self.len() + 1));
                Self::free_slot(&self.slots, hash)
            }
        };
        self.slots[slot] = taken;
        self.text.push_str(name);
        self.ends.push(self.text.len());
        Some(taken - 1)
    }

    /// The number of `name`, whose hash is `hash`, or else the free slot where it would go.
    /// The table is not empty.
    fn find(&self, name: &str, hash: usize) -> Result<u32, usize> {
        let mask = self.slots.len() - 1;
        let mut slot = hash & mask;
        loop {
            match self.slots[slot] {
                0 => return Err(slot),
                taken if self.name(taken - 1) == name => return Ok(taken - 1),
                _ => slot = (slot + 1) & mask,
            }
        }
    }

    pub(super) fn shrink_to_fit(&mut self) {
        self.text.shrink_to_fit();
        self.ends.shrink_to_fit();
    }

    fn hash(&self, name: &str) -> usize {
        self.hasher.hash_one(name) as usize
    }

    /// Moves the strings to a table of `size` slots. They are hashed again from `text`, so
    /// the old table is freed first and the two never take memory at once.
    fn rehash(&mut self, size: usize) {
        self.slots = Vec::new();
        let mut slots = vec![0; size];
        for (taken, name) in (1..).zip(self.iter()) {
            let slot = Self::free_slot(&slots, self.hash(name));
            slots[slot] = taken;
        }
        self.slots = slots;
    }

    fn free_slot(slots: &[u32], hash: usize) -> usize {
        let mask = slots.len() - 1;
        let mut slot = hash & mask;
        while slots[slot] != 0 {
            slot = (slot + 1) & mask;
        }
        slot
    }
}

impl fmt::Debug for Names {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.debug_set().entries(self.iter()).finish()
    }
}

/// The smallest table that holds `names` strings at most three quarters full.
fn table_size(names: usize) -> usize {
    (names * 4 / 3 + 1).next_power_of_two().max(8)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Kind {
    Paragraph,
    Character,
    Table,
}

/// A `w:style` element as it is read, its properties taken as they come.
#[derive(Default)]
struct StyleElement {
    /// `None` for numbering styles and unknown types; a style without a type is a
    /// paragraph style.
    kind: Option<Kind>,
    id: Value,
    default: bool,
    based_on: Value,
    vanish: Option<bool>,
    /// A conditional part of a table style (`w:tblStylePr`) turns hiding on.
    conditional_vanish: bool,
    /// The `w:val` of the first `w:name`, when the reading asks for names.
    name: Value,
    /// Whether a `w:name` was read.
    named: bool,
}

impl StyleElement {
    fn id(&self) -> Option<&str> {
        self.id.get()
    }

    fn based_on(&self) -> Option<&str> {
        self.based_on.get()
    }

    /// What the style sets itself: hiding when a conditional part hides, else its own
    /// `w:vanish`.
    fn sets(&self) -> Option<bool> {
        if self.conditional_vanish {
            Some(true)
        } else {
            self.vanish
        }
    }

    /// The id of a style that sets nothing and names no base.
    fn blank_id(&self) -> Option<&str> {
        (self.sets().is_none() && self.based_on().is_none())
            .then(|| self.id())
            .flatten()
    }
}

/// An attribute value, in a buffer that the next element reuses.
#[derive(Default)]
struct Value {
    text: String,
    present: bool,
}

impl Value {
    fn set(&mut self, value: Option<&str>) {
        self.text.clear();
        self.present = value.is_some();
        self.text.push_str(value.unwrap_or_default());
    }

    fn get(&self) -> Option<&str> {
        self.present.then_some(self.text.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Local {
    Styles,
    Style,
    BasedOn,
    Name,
    RPr,
    Vanish,
    DocDefaults,
    RPrDefault,
    TblStylePr,
    Other,
}

impl Local {
    fn of(local: &str) -> Self {
        match local {
            "styles" => Self::Styles,
            "style" => Self::Style,
            "basedOn" => Self::BasedOn,
            "name" => Self::Name,
            "rPr" => Self::RPr,
            "vanish" => Self::Vanish,
            "docDefaults" => Self::DocDefaults,
            "rPrDefault" => Self::RPrDefault,
            "tblStylePr" => Self::TblStylePr,
            _ => Self::Other,
        }
    }
}

/// Whether an `ST_OnOff` value is on. Anything but the three spellings of off is on, so an
/// unexpected value errs toward hiding.
pub(super) fn on(value: &str) -> bool {
    !matches!(value, "0" | "false" | "off")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Document;

    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";

    fn read(styles: &str) -> Hiding {
        let xml = format!(r#"<w:styles xmlns:w="{W}" xmlns:x="urn:x">{styles}</w:styles>"#);
        Hiding::read_bytes(xml.as_bytes(), &Limits::default()).expect("reads")
    }

    const PLAIN: RunFormat = RunFormat {
        direct: None,
        special: false,
        style: None,
    };

    /// The reading of names keeps the paragraph styles whose ids it is asked for and the
    /// default paragraph style, no others: of an id, the last style, of its names, the first,
    /// and of the defaults, the first, with the last style of its id.
    #[test]
    fn names_are_read_for_the_ids_asked_for_and_the_default_alone() {
        let xml = format!(
            r#"<w:styles xmlns:w="{W}" xmlns:x="urn:x">{}</w:styles>"#,
            concat!(
                r#"<w:style w:styleId="A"><w:name w:val="first A"/></w:style>"#,
                r#"<w:style w:type="character" w:styleId="C"><w:name w:val="character"/></w:style>"#,
                r#"<w:style w:type="paragraph" w:default="1" w:styleId="N"><w:name w:val="Normal"/></w:style>"#,
                r#"<w:style w:default="1" w:styleId="M"><w:name w:val="second default"/></w:style>"#,
                r#"<w:style w:styleId="A"><x:name w:val="foreign"/><w:name w:val="last A"/><w:name w:val="alias"/></w:style>"#,
                r#"<w:style w:styleId="B"><w:name/><w:name w:val="second name"/></w:style>"#,
                r#"<w:style w:styleId="Other"><w:name w:val="other"/></w:style>"#,
                r#"<w:style w:styleId="N"><w:name w:val="last N"/></w:style>"#,
            )
        );
        let names = read_names(xml.as_bytes(), &Limits::default(), |id| {
            ["A", "B", "C", "M"].contains(&id)
        })
        .expect("reads");
        let applied = |id| {
            names
                .applied(id)
                .map(|style| (style.id().to_owned(), style.name().map(str::to_owned)))
        };
        let named = |id: &str, name: Option<&str>| Some((id.to_owned(), name.map(str::to_owned)));
        assert_eq!(applied(Some("A")), named("A", Some("last A")));
        assert_eq!(applied(Some("B")), named("B", None));
        assert_eq!(applied(Some("M")), named("M", Some("second default")));
        for other in [Some("C"), Some("Other"), Some("Missing"), None] {
            assert_eq!(applied(other), named("N", Some("last N")), "{other:?}");
        }
    }

    #[test]
    fn styles_inherit_vanish_through_based_on_and_cycles_end() {
        let hiding = read(concat!(
            r#"<w:style w:type="character" w:styleId="Secret"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="SecretChild"><w:basedOn w:val="Secret"/></w:style>"#,
            r#"<w:style w:type="character" w:styleId="Shown"><w:basedOn w:val="Secret"/><w:rPr><w:vanish w:val="0"/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="A"><w:basedOn w:val="B"/></w:style>"#,
            r#"<w:style w:type="character" w:styleId="B"><w:basedOn w:val="A"/></w:style>"#,
            r#"<w:style w:type="paragraph" w:styleId="Secret"><w:rPr><w:b/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.character_style("Secret"), Some(true));
        assert_eq!(hiding.character_style("SecretChild"), Some(true));
        assert_eq!(hiding.character_style("Shown"), Some(false));
        assert_eq!(hiding.character_style("A"), None);
        assert_eq!(
            hiding.paragraph_style(Some("Secret")),
            None,
            "types do not mix"
        );
    }

    #[test]
    fn precedence_runs_from_the_run_to_the_document_defaults() {
        let hiding = read(concat!(
            r#"<w:docDefaults><w:rPrDefault><w:rPr><w:vanish/></w:rPr></w:rPrDefault></w:docDefaults>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish w:val="false"/></w:rPr></w:style>"#
        ));
        assert!(!hiding.hidden(PLAIN, hiding.paragraph_style(None), None));
        assert!(
            hiding.hidden(PLAIN, None, None),
            "the document default applies last"
        );
        let direct = RunFormat {
            direct: Some(true),
            style: Some(false),
            ..PLAIN
        };
        assert!(hiding.hidden(direct, Some(false), Some(false)));
        let styled = RunFormat {
            style: Some(false),
            ..PLAIN
        };
        assert!(!hiding.hidden(styled, Some(true), Some(true)));
        let special = RunFormat {
            direct: Some(false),
            special: true,
            ..PLAIN
        };
        assert!(
            hiding.hidden(special, None, None),
            "specVanish hides whatever else says"
        );
    }

    #[test]
    fn missing_type_and_unknown_style_ids_fall_back_as_word_does() {
        let hiding = read(concat!(
            r#"<w:style w:styleId="Untyped"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.paragraph_style(Some("Untyped")), Some(true));
        assert_eq!(
            hiding.paragraph_style(Some("Missing")),
            Some(true),
            "falls back to Normal"
        );
        assert_eq!(hiding.paragraph_style(None), Some(true));
    }

    /// When the default style hides, a style that sets nothing shows its paragraph's text,
    /// where an unknown id hides it. Such styles are not kept on the first reading, so the
    /// second one must find them, the last style of an id still counting.
    #[test]
    fn styles_that_set_nothing_show_text_the_default_style_hides() {
        let hiding = read(concat!(
            r#"<w:style w:styleId="Plain"/>"#,
            r#"<w:style w:styleId="Again"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:styleId="Again"/>"#,
            r#"<w:style w:styleId="Later"/>"#,
            r#"<w:style w:styleId="Later"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="table" w:styleId="Grid"/>"#,
            r#"<w:style w:type="paragraph" w:default="1" w:styleId="Normal"><w:rPr><w:vanish/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.paragraph_style(Some("Plain")), None);
        assert_eq!(hiding.paragraph_style(Some("Again")), None);
        assert_eq!(hiding.paragraph_style(Some("Later")), Some(true));
        assert_eq!(hiding.paragraph_style(Some("Missing")), Some(true));
        assert_eq!(hiding.paragraph_style(Some("Grid")), Some(true));
        assert_eq!(hiding.table_style(Some("Grid")), None);
    }

    /// The second reading ends with the last style whose id it wants, written as an empty
    /// element or with an end tag, so a part whose blank styles come first is not read twice
    /// to its end: past that style it is handed markup that would refuse the part.
    #[test]
    fn the_second_reading_stops_after_the_last_style_it_wants() {
        let limits = Limits::default();
        for blank in [
            r#"<w:style w:styleId="Blank"/>"#,
            r#"<w:style w:styleId="Blank"></w:style>"#,
        ] {
            let head = format!(
                r#"<w:styles xmlns:w="{W}">{HIDING_DEFAULT}<w:style w:type="table" w:styleId="Grid"/>{blank}"#
            );
            let xml = format!(r#"{head}<w:style w:type="character" w:styleId="C"/></w:styles>"#);
            let FirstReading::Again(second) =
                Hiding::read(xml.as_bytes(), &limits).expect("reads").0
            else {
                panic!("a blank style under a default that hides is read again");
            };
            let broken = format!("{head}<w:a></w:b></w:styles>");
            let hiding = second.read(broken.as_bytes(), &limits).expect("stops");
            assert_eq!(hiding.paragraph_style(Some("Blank")), None);
            assert_eq!(hiding.paragraph_style(Some("Missing")), Some(true));
        }
    }

    /// A part that names more ids than [`MOST_NAMES`], on the first reading through styles
    /// that hide or name a base, or on the second through blank styles under a default that
    /// hides, is refused at the end of the style with one id too many, never cut short or
    /// with a panic.
    #[test]
    fn a_part_naming_more_ids_than_are_numbered_is_refused() {
        let limits = Limits::default();
        let hiding = |index: usize| {
            format!(r#"<w:style w:styleId="s{index}"><w:rPr><w:vanish/></w:rPr></w:style>"#)
        };
        let chained = |index: usize| {
            let base = index + 1;
            format!(r#"<w:style w:styleId="s{index}"><w:basedOn w:val="s{base}"/></w:style>"#)
        };
        let based = |index: usize| {
            format!(r#"<w:style w:styleId="s{index}"><w:basedOn w:val="b"/></w:style>"#)
        };
        let blank = |index: usize| format!(r#"<w:style w:styleId="s{index}"/>"#);
        // The default, a style by its number, how many such styles fit, as a style naming a
        // base interns its base too, and what the last that fits sets.
        type Case = (&'static str, fn(usize) -> String, usize, Option<bool>);
        let cases: [Case; 4] = [
            ("", hiding, MOST_NAMES, Some(true)),
            ("", chained, MOST_NAMES - 1, None),
            ("", based, MOST_NAMES - 1, None),
            (HIDING_DEFAULT, blank, MOST_NAMES, None),
        ];
        for (default, style, fit, last) in cases {
            let mut xml = format!(r#"<w:styles xmlns:w="{W}">{default}"#);
            for index in 0..fit {
                xml.push_str(&style(index));
            }
            let all = format!("{xml}</w:styles>");
            let read = Hiding::read_bytes(all.as_bytes(), &limits).expect("as many as fit");
            assert_eq!(read.paragraph_style(Some(&format!("s{}", fit - 1))), last);
            xml.push_str(&style(fit));
            let end = xml.len() as u64;
            xml.push_str(&style(fit + 1));
            xml.push_str("</w:styles>");
            let error = Hiding::read_bytes(xml.as_bytes(), &limits).expect_err("refused");
            assert!(
                matches!(error, StylesError::TooManyStyles { read } if read == end),
                "{error:?}"
            );
        }
    }

    /// Opening and extraction refuse a styles part that names more ids than are numbered as
    /// too large, with its declared size and how far it was read.
    #[test]
    fn opening_refuses_a_part_naming_more_ids_than_are_numbered_as_too_large() {
        let mut styles = format!(r#"<w:styles xmlns:w="{W}">{HIDING_DEFAULT}"#);
        for index in 0..=MOST_NAMES {
            styles.push_str(&format!(r#"<w:style w:styleId="s{index}"/>"#));
        }
        let read = styles.len() as u64;
        styles.push_str("</w:styles>");
        let bytes = docx(&styles);
        let refused = |error: &crate::OpenError| {
            matches!(
                error,
                crate::OpenError::PartTooLarge { name, size, limit }
                    if name == "word/styles.xml" && *size == styles.len() as u64 && *limit == read
            )
        };
        let error = Document::open(bytes.as_slice()).expect_err("refused");
        assert!(refused(&error), "{error:?}");
        assert_eq!(error.code(), "part_too_large");
        let error =
            crate::extract_text(&bytes, &Limits::default(), std::io::sink()).expect_err("refused");
        assert!(
            matches!(&error, crate::ExtractError::Open(error) if refused(error)),
            "{error:?}"
        );
    }

    const HIDING_DEFAULT: &str = r#"<w:style w:type="paragraph" w:default="1" w:styleId="N"><w:rPr><w:vanish/></w:rPr></w:style>"#;

    /// A package with an empty body and styles part `styles`.
    fn docx(styles: &str) -> Vec<u8> {
        use std::io::{Cursor, Write};

        let parts = [
            (
                "[Content_Types].xml",
                r#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#
                    .to_owned(),
            ),
            (
                "_rels/.rels",
                concat!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/>"#,
                    r#"</Relationships>"#
                )
                .to_owned(),
            ),
            (
                "word/document.xml",
                format!(r#"<w:document xmlns:w="{W}"><w:body><w:p/></w:body></w:document>"#),
            ),
            (
                "word/_rels/document.xml.rels",
                concat!(
                    r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
                    r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/>"#,
                    r#"</Relationships>"#
                )
                .to_owned(),
            ),
            ("word/styles.xml", styles.to_owned()),
        ];
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for (name, xml) in parts {
            zip.start_file(name, crate::package::deflated())
                .expect("an entry starts");
            zip.write_all(xml.as_bytes()).expect("an entry is written");
        }
        zip.finish().expect("the archive is finished").into_inner()
    }

    #[test]
    fn table_styles_hide_through_their_own_and_their_conditional_properties() {
        let hiding = read(concat!(
            r#"<w:style w:type="table" w:styleId="Hidden"><w:rPr><w:vanish/></w:rPr></w:style>"#,
            r#"<w:style w:type="table" w:styleId="HiddenHeader"><w:tblStylePr w:type="firstRow"><w:rPr><w:vanish/></w:rPr></w:tblStylePr></w:style>"#,
            r#"<w:style w:type="table" w:default="1" w:styleId="TableNormal"/>"#
        ));
        assert_eq!(hiding.table_style(Some("Hidden")), Some(true));
        assert_eq!(hiding.table_style(Some("HiddenHeader")), Some(true));
        assert_eq!(hiding.table_style(None), None);
    }

    #[test]
    fn only_attributes_in_the_wordprocessingml_namespace_count() {
        let hiding = read(concat!(
            r#"<w:style xmlns:type="urn:q" w:type="character" w:styleId="H"><w:rPr><w:vanish x:val="0"/></w:rPr></w:style>"#,
            r#"<w:style w:type="character" w:styleId="J"><w:rPr><w:vanish xmlns:val="0"/></w:rPr></w:style>"#
        ));
        assert_eq!(hiding.character_style("H"), Some(true));
        assert_eq!(hiding.character_style("J"), Some(true));
    }

    /// The compact reading answers as the model, which keeps every style, on generated
    /// parts: short and long chains, cycles, bases that name no style or a style of another
    /// kind, ids repeated, defaults that hide or show, without an id or after other
    /// defaults, character and table styles, conditional parts, and properties out of
    /// place.
    #[test]
    fn generated_styles_read_as_the_model_reads_them() {
        let mut random = Random(0x9E37_79B9_7F4A_7C15);
        let mut twice = 0;
        for case in 0..6_000 {
            let ids: Vec<String> = match case % 4 {
                0 => (0..10 + random.below(300))
                    .map(|id| format!("s{id}"))
                    .collect(),
                1 => (0..40).map(|id| format!("c{id}")).collect(),
                _ => ["a", "b", "c", "d", "Normal", "TableNormal"]
                    .map(str::to_owned)
                    .into(),
            };
            let xml = generated_styles(&mut random, &ids, case % 4 == 1);
            twice += usize::from(agrees_with_the_model(xml.as_bytes()));
        }
        assert!(twice > 100, "the second reading ran {twice} times");
    }

    /// The compact reading answers as the model on the styles of the fixtures and, when
    /// `DOCXEE_CORPUS` names a directory, of every `.docx` file in it.
    #[test]
    fn the_styles_of_the_fixtures_and_the_corpus_read_as_the_model_reads_them() {
        agrees_with_the_model(include_bytes!(
            "../../tests/fixtures/word-like/word/styles.xml"
        ));
        let mut documents = vec![
            include_bytes!("../../tests/fixtures/textutil/report-en.docx").to_vec(),
            include_bytes!("../../tests/fixtures/textutil/contract-ru.docx").to_vec(),
        ];
        if let Some(corpus) = std::env::var_os("DOCXEE_CORPUS") {
            for entry in std::fs::read_dir(corpus).expect("the corpus is a directory") {
                let path = entry.expect("the corpus lists").path();
                if path
                    .extension()
                    .is_some_and(|extension| extension == "docx")
                {
                    documents.push(std::fs::read(&path).expect("a corpus file reads"));
                }
            }
        }
        for bytes in documents {
            let Ok(document) = Document::open(bytes) else {
                continue;
            };
            if let Some(name) = &document.styles {
                agrees_with_the_model(&document.part(name).expect("the styles part reads"));
            }
        }
    }

    /// Asserts that the compact reading of styles part `xml` answers as the model for every
    /// id the part has or names, an id it does not, and no id, and returns whether it read
    /// the part twice.
    fn agrees_with_the_model(xml: &[u8]) -> bool {
        let limits = Limits::default();
        let model = model::Model::read(xml);
        let (hiding, twice) = match Hiding::read(xml, &limits).expect("reads").0 {
            FirstReading::Done(hiding) => (*hiding, false),
            FirstReading::Again(second) => (second.read(xml, &limits).expect("reads"), true),
        };
        let xml = String::from_utf8_lossy(xml);
        assert_eq!(hiding.document_default, model.document_default, "{xml}");
        let ids = model.ids.iter().map(|id| Some(&**id));
        for id in ids.chain([None, Some("Missing")]) {
            assert_eq!(
                hiding.paragraph_style(id),
                model.paragraph_style(id),
                "paragraph style {id:?} of {xml}"
            );
            assert_eq!(
                hiding.table_style(id),
                model.table_style(id),
                "table style {id:?} of {xml}"
            );
            if let Some(id) = id {
                assert_eq!(
                    hiding.character_style(id),
                    model.character_style(id),
                    "character style {id:?} of {xml}"
                );
            }
        }
        twice
    }

    /// A styles part whose styles take their ids and bases from `ids`. A `chained` part
    /// defines most ids once, in order or in reverse, and mostly of one kind, each style
    /// naming the next id as its base, so that chains run through most of `ids`, are cut
    /// by a style of another kind, one that sets something or one that names no base, and
    /// close on themselves past the last id.
    fn generated_styles(random: &mut Random, ids: &[String], chained: bool) -> String {
        const SWITCHES: [&str; 8] = [
            "",
            r#" w:val="0""#,
            r#" w:val="false""#,
            r#" w:val="off""#,
            r#" w:val="1""#,
            r#" w:val="on""#,
            r#" w:val="true""#,
            r#" x:val="0""#,
        ];
        const KINDS: [&str; 7] = [
            "",
            r#" w:type="paragraph""#,
            r#" w:type="paragraph""#,
            r#" w:type="character""#,
            r#" w:type="table""#,
            r#" w:type="numbering""#,
            r#" w:type="other""#,
        ];
        let mut xml = format!(r#"<w:styles xmlns:w="{W}" xmlns:x="urn:x">"#);
        if random.below(4) == 0 {
            let switch = SWITCHES[random.below(SWITCHES.len())];
            xml.push_str(&format!(
                "<w:docDefaults><w:rPrDefault><w:rPr><w:vanish{switch}/></w:rPr></w:rPrDefault></w:docDefaults>"
            ));
        }
        let styles = if chained {
            ids.len()
        } else {
            random.below(2 * ids.len().min(20) + 1)
        };
        let main_kind = KINDS[random.below(5)];
        let reverse = random.below(2) == 0;
        for number in 0..styles {
            let mut attributes = String::new();
            if chained && random.below(10) != 0 {
                attributes.push_str(main_kind);
            } else {
                attributes.push_str(KINDS[random.below(KINDS.len())]);
            }
            if random.below(5) == 0 {
                let default = [
                    r#" w:default="1""#,
                    r#" w:default="0""#,
                    r#" w:default="true""#,
                ];
                attributes.push_str(default[random.below(default.len())]);
            }
            let mut children = String::new();
            if chained {
                let at = if reverse { styles - 1 - number } else { number };
                // Now and then the id before, so that some ids are defined twice.
                let at = at.saturating_sub(usize::from(random.below(8) == 0));
                attributes.push_str(&format!(r#" w:styleId="{}""#, ids[at]));
                if random.below(8) != 0 {
                    let next = &ids[(at + 1) % ids.len()];
                    children.push_str(&format!(r#"<w:basedOn w:val="{next}"/>"#));
                }
                if random.below(10) == 0 {
                    let switch = SWITCHES[random.below(SWITCHES.len())];
                    children.push_str(&format!("<w:rPr><w:vanish{switch}/></w:rPr>"));
                }
            } else if random.below(10) != 0 {
                attributes.push_str(&format!(r#" w:styleId="{}""#, random.pick(ids)));
            }
            let more = if chained { 0 } else { random.below(4) };
            for _ in 0..more {
                let switch = SWITCHES[random.below(SWITCHES.len())];
                let child = match random.below(9) {
                    0 | 1 => format!(r#"<w:basedOn w:val="{}"/>"#, random.pick(ids)),
                    2 => "<w:basedOn/>".to_owned(),
                    3 | 4 => format!("<w:rPr><w:b/><w:vanish{switch}/></w:rPr>"),
                    5 => format!(
                        r#"<w:tblStylePr w:type="firstRow"><w:rPr><w:vanish{switch}/></w:rPr></w:tblStylePr>"#
                    ),
                    6 => format!("<w:pPr><w:rPr><w:vanish{switch}/></w:rPr></w:pPr>"),
                    7 => format!("<x:rPr><w:vanish{switch}/></x:rPr>"),
                    _ => format!(
                        r#"<w:style w:styleId="{}"><w:rPr><w:vanish{switch}/></w:rPr></w:style>"#,
                        random.pick(ids)
                    ),
                };
                children.push_str(&child);
            }
            if children.is_empty() && random.below(2) == 0 {
                xml.push_str(&format!("<w:style{attributes}/>"));
            } else {
                xml.push_str(&format!("<w:style{attributes}>{children}</w:style>"));
            }
        }
        xml.push_str("</w:styles>");
        xml
    }

    /// Pseudo-random numbers (xorshift64*), the same on every run.
    struct Random(u64);

    impl Random {
        fn below(&mut self, bound: usize) -> usize {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            let value = self.0.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 32;
            usize::try_from(value).expect("32 bits fit in a usize") % bound
        }

        fn pick<'a>(&mut self, items: &'a [String]) -> &'a str {
            &items[self.below(items.len())]
        }
    }

    /// The reading the compact one replaced, which kept every style of each kind in a map,
    /// with what it resolves to: the model the compact reading must agree with on every id.
    mod model {
        use std::collections::{HashMap, HashSet};

        use quick_xml::events::Event;

        use super::super::{Kind, Local, on};
        use crate::Limits;
        use crate::xml::{Scanned, Scanner, skip_byte_order_mark};

        #[derive(Default)]
        pub(super) struct Model {
            paragraph_styles: HashMap<Box<str>, Option<bool>>,
            character_styles: HashMap<Box<str>, bool>,
            table_styles: HashMap<Box<str>, Option<bool>>,
            default_paragraph_style: Option<Box<str>>,
            default_table_style: Option<Box<str>>,
            pub(super) document_default: Option<bool>,
            /// Every id a style has or names as its base.
            pub(super) ids: Vec<Box<str>>,
        }

        impl Model {
            pub(super) fn read(mut input: &[u8]) -> Self {
                skip_byte_order_mark(&mut input).expect("reads");
                let limits = Limits::default();
                let mut scanner = Scanner::new(input, &limits);
                let mut styles: Vec<RawStyle> = Vec::new();
                let mut document_default = None;
                let mut path: Vec<Local> = Vec::new();
                loop {
                    let Scanned {
                        space,
                        event,
                        namespaces,
                        ..
                    } = scanner.next().expect("reads");
                    let (element, empty) = match &event {
                        Event::Start(element) => (element, false),
                        Event::Empty(element) => (element, true),
                        Event::End(_) => {
                            path.pop();
                            continue;
                        }
                        Event::Eof => break,
                        _ => continue,
                    };
                    let local = if space.word_uri().is_some() {
                        Local::of(element.local_name().as_ref())
                    } else {
                        Local::Other
                    };
                    let value = |name: &str| namespaces.attribute(element, space, name);
                    match (path.as_slice(), local) {
                        ([Local::Styles], Local::Style) => styles.push(RawStyle {
                            kind: match value("type").as_deref() {
                                None | Some("paragraph") => Some(Kind::Paragraph),
                                Some("character") => Some(Kind::Character),
                                Some("table") => Some(Kind::Table),
                                Some(_) => None,
                            },
                            id: value("styleId").map(|id| id.into_owned().into()),
                            default: value("default").is_some_and(|value| on(&value)),
                            based_on: None,
                            vanish: None,
                            conditional_vanish: false,
                        }),
                        ([Local::Styles, Local::Style], Local::BasedOn) => {
                            if let Some(style) = styles.last_mut() {
                                style.based_on = value("val").map(|id| id.into_owned().into());
                            }
                        }
                        ([Local::Styles, Local::Style, Local::RPr], Local::Vanish) => {
                            if let Some(style) = styles.last_mut() {
                                style.vanish = Some(value("val").as_deref().is_none_or(on));
                            }
                        }
                        (
                            [Local::Styles, Local::Style, Local::TblStylePr, Local::RPr],
                            Local::Vanish,
                        ) => {
                            if let Some(style) = styles.last_mut() {
                                style.conditional_vanish |= value("val").as_deref().is_none_or(on);
                            }
                        }
                        (
                            [
                                Local::Styles,
                                Local::DocDefaults,
                                Local::RPrDefault,
                                Local::RPr,
                            ],
                            Local::Vanish,
                        ) => document_default = Some(value("val").as_deref().is_none_or(on)),
                        _ => {}
                    }
                    if !empty {
                        path.push(local);
                    }
                }
                let mut model = Self {
                    document_default,
                    ids: styles
                        .iter()
                        .flat_map(|style| [style.id.clone(), style.based_on.clone()])
                        .flatten()
                        .collect(),
                    ..Self::default()
                };
                for kind in [Kind::Paragraph, Kind::Character, Kind::Table] {
                    let resolved = resolve_chains(&styles, kind);
                    let default = styles
                        .iter()
                        .find(|style| style.kind == Some(kind) && style.default)
                        .and_then(|style| style.id.clone());
                    match kind {
                        Kind::Paragraph => {
                            model.paragraph_styles = resolved;
                            model.default_paragraph_style = default;
                        }
                        Kind::Character => {
                            model.character_styles = resolved
                                .into_iter()
                                .filter_map(|(id, set)| Some((id, set?)))
                                .collect();
                        }
                        Kind::Table => {
                            model.table_styles = resolved;
                            model.default_table_style = default;
                        }
                    }
                }
                model
            }

            pub(super) fn character_style(&self, id: &str) -> Option<bool> {
                self.character_styles.get(id).copied()
            }

            pub(super) fn paragraph_style(&self, id: Option<&str>) -> Option<bool> {
                styled(
                    &self.paragraph_styles,
                    id,
                    self.default_paragraph_style.as_deref(),
                )
            }

            pub(super) fn table_style(&self, id: Option<&str>) -> Option<bool> {
                styled(&self.table_styles, id, self.default_table_style.as_deref())
            }
        }

        fn styled(
            styles: &HashMap<Box<str>, Option<bool>>,
            id: Option<&str>,
            default: Option<&str>,
        ) -> Option<bool> {
            match id.and_then(|id| styles.get(id)) {
                Some(set) => *set,
                None => default.and_then(|id| styles.get(id)).copied().flatten(),
            }
        }

        fn resolve_chains(styles: &[RawStyle], kind: Kind) -> HashMap<Box<str>, Option<bool>> {
            let by_id: HashMap<&str, &RawStyle> = styles
                .iter()
                .filter(|style| style.kind == Some(kind))
                .filter_map(|style| Some((style.id.as_deref()?, style)))
                .collect();
            let mut resolved: HashMap<&str, Option<bool>> = HashMap::with_capacity(by_id.len());
            for &start in by_id.keys() {
                let mut path = Vec::new();
                let mut seen = HashSet::new();
                let mut current = start;
                let set = loop {
                    if let Some(set) = resolved.get(current) {
                        break *set;
                    }
                    let Some(style) = by_id.get(current) else {
                        break None;
                    };
                    if !seen.insert(current) {
                        break None;
                    }
                    path.push(current);
                    let own = if style.conditional_vanish {
                        Some(true)
                    } else {
                        style.vanish
                    };
                    if own.is_some() {
                        break own;
                    }
                    match style.based_on.as_deref() {
                        Some(next) => current = next,
                        None => break None,
                    }
                };
                for id in path {
                    resolved.insert(id, set);
                }
            }
            resolved
                .into_iter()
                .map(|(id, set)| (id.into(), set))
                .collect()
        }

        struct RawStyle {
            kind: Option<Kind>,
            id: Option<Box<str>>,
            default: bool,
            based_on: Option<Box<str>>,
            vanish: Option<bool>,
            conditional_vanish: bool,
        }
    }
}
