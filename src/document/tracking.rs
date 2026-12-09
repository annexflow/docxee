//! Tracking mode: the author and date that edits are recorded under as tracked changes, the
//! ids new changes take, and what the settings part asks of Word. See ADR 0015.

use std::io::{BufRead, BufReader};
use std::sync::OnceLock;

use quick_xml::events::Event;

use super::edit::{Journal, Overwritten};
use super::relationships::{self, Relationships};
use super::{Document, relationship_target, resolve_target};
use crate::package::Archive;
use crate::xml::{ScanError, Scanned, Scanner, skip_byte_order_mark};
use crate::{EditError, Limits, OpenError};

/// The longest author a change is recorded under, in characters: the limit Word sets on a
/// comment's author.
const MAX_AUTHOR: usize = 255;

/// The relationship type of a settings part, transitional and strict.
const SETTINGS: [&str; 2] = [
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/settings",
    "http://purl.oclc.org/ooxml/officeDocument/relationships/settings",
];

/// Who edits are recorded under as tracked changes, and when, once
/// [`Document::set_tracking`] turns tracking on.
///
/// The author is required. The date is optional and given by the caller, year to second;
/// docxee reads no clock, and writes the date as given with a trailing `Z`, as Word wrote
/// local time before it added `w16du:dateUtc`. Word for the web reads such a date as UTC
/// and shows it in the reader's time zone, so a time in UTC shows right there; whether
/// Word for desktop shifts it is not checked. A change without a date shows none.
///
/// ```
/// use docxee::Tracking;
/// let tracking = Tracking::new("Legal review")?.with_date("2026-12-04T15:30:00")?;
/// assert_eq!(tracking.date(), Some("2026-12-04T15:30:00"));
/// # Ok::<(), docxee::TrackingError>(())
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Tracking {
    author: String,
    /// `YYYY-MM-DDThh:mm:ss`, checked.
    date: Option<String>,
}

impl Tracking {
    /// Tracking under `author`, without a date.
    ///
    /// The author is refused when it is empty, longer than 255 characters, or holds a
    /// character that XML does not allow, such as most control characters.
    pub fn new(author: impl Into<String>) -> Result<Self, TrackingError> {
        let author = author.into();
        if author.is_empty() {
            return Err(TrackingError::new("the author is empty".to_owned()));
        }
        let length = author.chars().count();
        if length > MAX_AUTHOR {
            return Err(TrackingError::new(format!(
                "the author has {length} characters, more than {MAX_AUTHOR}"
            )));
        }
        if let Some(character) = author.chars().find(|&c| !is_xml_char(c)) {
            return Err(TrackingError::new(format!(
                "the author contains {character:?}, which XML does not allow"
            )));
        }
        Ok(Self { author, date: None })
    }

    /// The same tracking with changes dated `date`, written `YYYY-MM-DDThh:mm:ss` (such as
    /// `2026-12-04T15:30:00`): a day of the Gregorian calendar from year 1 to 9999, and a
    /// time from `00:00:00` to `23:59:59`. Anything else is refused, a time zone included.
    pub fn with_date(self, date: &str) -> Result<Self, TrackingError> {
        check_date(date).map_err(|reason| {
            TrackingError::new(format!(
                "the date {date:?} is not a date and time written YYYY-MM-DDThh:mm:ss: {reason}"
            ))
        })?;
        Ok(Self {
            date: Some(date.to_owned()),
            ..self
        })
    }

    /// The author changes are recorded under.
    pub fn author(&self) -> &str {
        &self.author
    }

    /// The date changes are recorded with, as given, if any.
    pub fn date(&self) -> Option<&str> {
        self.date.as_deref()
    }
}

/// An author or a date that [`Tracking`] cannot record changes under.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
#[error("invalid tracking: {message}")]
pub struct TrackingError {
    message: String,
}

impl TrackingError {
    fn new(message: String) -> Self {
        Self { message }
    }

    /// A stable machine-readable name of the failure, `invalid_tracking`; see
    /// [`OpenError::code`](crate::OpenError::code).
    pub fn code(&self) -> &'static str {
        "invalid_tracking"
    }
}

/// Whether XML 1.0 allows `c` (the `Char` production).
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{d7ff}' | '\u{e000}'..='\u{fffd}' | '\u{10000}'..)
}

/// Checks a date written `YYYY-MM-DDThh:mm:ss`, saying what is wrong with it.
fn check_date(date: &str) -> Result<(), &'static str> {
    let bytes = date.as_bytes();
    let shape = bytes.len() == 19
        && bytes.iter().enumerate().all(|(at, &byte)| match at {
            4 | 7 => byte == b'-',
            10 => byte == b'T',
            13 | 16 => byte == b':',
            _ => byte.is_ascii_digit(),
        });
    if !shape {
        return Err("its form differs");
    }
    let number = |range: std::ops::Range<usize>| {
        bytes[range]
            .iter()
            .fold(0u32, |number, &digit| number * 10 + u32::from(digit - b'0'))
    };
    let (year, month, day) = (number(0..4), number(5..7), number(8..10));
    let (hour, minute, second) = (number(11..13), number(14..16), number(17..19));
    if year == 0 {
        return Err("there is no year 0");
    }
    if !(1..=12).contains(&month) {
        return Err("the month is not from 01 to 12");
    }
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let days = match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    };
    if !(1..=days).contains(&day) {
        return Err("the month has no such day");
    }
    if hour > 23 || minute > 59 || second > 59 {
        return Err("the time is not from 00:00:00 to 23:59:59");
    }
    Ok(())
}

/// Where the ids of new tracked changes start and go on: above every numeric `w:id` of
/// the document, then one by one (ADR 0015, D6).
#[derive(Default)]
pub(super) struct ChangeIds {
    /// The largest number a `w:id` holds in the headers, footers, notes and comments that
    /// the main part's relationships name, read on the first tracked edit, or why they
    /// could not be read.
    stories: OnceLock<Result<u64, EditError>>,
    /// The id the next change takes, once a tracked edit took one. A journal entry
    /// restores it, so a refused batch leaves no trace in later ids.
    next: Option<u64>,
}

/// The ids one edit hands to the changes it writes, from the first free one.
pub(super) struct NewIds {
    next: u64,
    /// The main part, which a refusal names.
    main: String,
}

impl NewIds {
    /// The next id, refused as an unusable part past `i32::MAX`: ids are `xsd:integer`,
    /// but a reader may take them as signed 32-bit numbers, as it may drawing ids.
    pub(super) fn take(&mut self) -> Result<u64, EditError> {
        if self.next > i32::MAX as u64 {
            return Err(EditError::UnusablePart {
                name: self.main.clone(),
                message: format!(
                    "its ids of tracked changes and annotations leave none up to {} for a new change",
                    i32::MAX
                ),
            });
        }
        self.next += 1;
        Ok(self.next - 1)
    }
}

/// What the settings part asks of Word about tracked changes.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Settings {
    /// `w:trackRevisions` on.
    tracks: bool,
    /// `w:documentProtection` with `w:edit="trackedChanges"`, enforced.
    requires: bool,
}

impl Document {
    /// Records every later edit as a tracked change under `tracking`, or, with `None`,
    /// applies edits untracked again, as they are applied by default.
    ///
    /// Tracking is not an edit: it does not move the [`Revision`](crate::Revision), and a
    /// batch is tracked or not as a whole. While tracking is on, [`Document::replace_text`]
    /// records the text it replaces as a deletion and the new text as an insertion, which
    /// a person accepts or rejects in Word. Every other edit is refused, with
    /// [`EditError::TrackingUnsupported`], rather than applied untracked, until it can be
    /// recorded.
    ///
    /// A fragment wholly inside insertions recorded under the same author, compared as
    /// written, is replaced in place, untracked, as Word does: tracking under the name of a
    /// person changes that person's pending insertions without a trace.
    ///
    /// Turning tracking on does not change what the document asks of Word:
    /// [`Document::word_tracks_changes`] and [`Document::requires_tracked_changes`] report
    /// it.
    ///
    /// ```
    /// # fn run(document: &mut docxee::Document) -> Result<(), Box<dyn std::error::Error>> {
    /// use docxee::Tracking;
    /// document.set_tracking(Some(Tracking::new("Legal review")?));
    /// document.replace_text(&"p2".parse()?, "15 days", "30 days")?;
    /// document.set_tracking(None);
    /// # Ok(()) }
    /// ```
    pub fn set_tracking(&mut self, tracking: Option<Tracking>) {
        self.tracking = tracking;
    }

    /// Who edits are recorded under, while tracking is on.
    pub fn tracking(&self) -> Option<&Tracking> {
        self.tracking.as_ref()
    }

    /// Whether the document asks Word to track the changes a person makes: the settings
    /// part turns `w:trackRevisions` on.
    ///
    /// docxee never changes the setting, and tracks its own edits only as
    /// [`Document::set_tracking`] asks. The settings part is the one the main part's
    /// relationships name, read on the first call as the package was opened, since no edit
    /// writes it. A document without one, whose relationship names no part, or whose part
    /// does not scan, asks nothing. One whose relationships name two settings parts is
    /// refused when it opens, as [`OpenError::AmbiguousRelationship`]: readers could
    /// disagree on what it asks.
    pub fn word_tracks_changes(&self) -> bool {
        self.settings().tracks
    }

    /// Whether the document is protected so that Word records every change a person makes
    /// as a tracked one: the settings part has a `w:documentProtection` whose `w:edit` is
    /// `trackedChanges` and whose `w:enforcement` is on.
    ///
    /// docxee does not enforce the protection, which Word applies to people: a caller that
    /// honours it calls [`Document::set_tracking`] before editing. The settings part is
    /// read as [`Document::word_tracks_changes`] reads it.
    pub fn requires_tracked_changes(&self) -> bool {
        self.settings().requires
    }

    fn settings(&self) -> Settings {
        *self.settings.get_or_init(|| self.read_settings())
    }

    /// Reads what [`Document::settings`] keeps.
    fn read_settings(&self) -> Settings {
        let Some(name) = &self.settings_part else {
            return Settings::default();
        };
        self.package
            .archive()
            .stream_part(name, |input| {
                Ok(read_settings(BufReader::new(input), &self.limits))
            })
            .ok()
            .flatten()
            .unwrap_or_default()
    }

    /// Refuses an edit that has no tracked form yet while tracking is on: it is never
    /// applied untracked.
    pub(super) fn refuse_while_tracking(&self) -> Result<(), EditError> {
        match self.tracking {
            Some(_) => Err(EditError::TrackingUnsupported),
            None => Ok(()),
        }
    }

    /// The ids of the changes a tracked edit writes, from the first free one: one past the
    /// last a tracked edit took, or else past the largest numeric `w:id` of the main part,
    /// as indexed, and of the headers, footers, notes and comments that its relationships
    /// name, read once. Edits write no ids but those of the changes they track, so a new
    /// id is above every id of the document.
    pub(super) fn new_change_ids(&self) -> Result<NewIds, EditError> {
        let next = match self.change_ids.next {
            Some(next) => next,
            None => {
                let stories = self
                    .change_ids
                    .stories
                    .get_or_init(|| self.story_ids())
                    .clone()?;
                self.index.word_ids.max(stories).saturating_add(1)
            }
        };
        Ok(NewIds {
            next,
            main: self.main.clone(),
        })
    }

    /// Keeps the ids an edit took from `ids`, recording in `journal` where they went on
    /// from before.
    pub(super) fn keep_change_ids(&mut self, ids: NewIds, journal: &mut Journal) {
        journal.push(Overwritten::ChangeIds(self.change_ids.next));
        self.change_ids.next = Some(ids.next);
    }

    /// Puts back where ids of new changes went on from, as a journal entry recorded it.
    pub(super) fn restore_change_ids(&mut self, next: Option<u64>) {
        self.change_ids.next = next;
    }

    /// The largest number a `w:id` holds in the headers, footers, notes and comments that
    /// the main part's relationships name, read as the package was opened: no edit writes
    /// those parts or relationships to them.
    fn story_ids(&self) -> Result<u64, EditError> {
        let (relationships_part, directory) = relationships::part_of(&self.main);
        let refused = |name: &str, message: String| EditError::UnusablePart {
            name: name.to_owned(),
            message,
        };
        let Some(canonical) = self.package.canonical_name(&relationships_part) else {
            return Ok(0);
        };
        let bytes = self
            .package
            .read_part(canonical)
            .map_err(|error| refused(canonical, error.to_string()))?;
        let relationships = Relationships::read(&bytes, &self.limits)
            .map_err(|message| refused(canonical, message))?;
        let mut largest = 0;
        let mut seen = Vec::new();
        for relationship in relationships.iter() {
            if !relationships::is_story(&relationship.kind) || relationship.external {
                continue;
            }
            let Some(name) = resolve_target(&directory, &relationship.target)
                .and_then(|name| self.package.canonical_name(&name).map(str::to_owned))
            else {
                continue;
            };
            if name == self.main || seen.contains(&name) {
                continue;
            }
            let scanned = self
                .package
                .stream_part(&name, |input| {
                    Ok(largest_word_id(BufReader::new(input), &self.limits))
                })
                .map_err(|error| refused(&name, format!("it does not decompress: {error}")))?;
            largest = largest.max(scanned.map_err(|message| refused(&name, message))?);
            seen.push(name);
        }
        Ok(largest)
    }
}

/// The largest number a `w:id` holds in a part read from `input`, zero when it has none,
/// refusing the part as the scanner does.
fn largest_word_id(mut input: impl BufRead, limits: &Limits) -> Result<u64, String> {
    let message = |error: ScanError| match error {
        ScanError::Xml(error) => error.to_string(),
        ScanError::Io(error) => error.to_string(),
    };
    skip_byte_order_mark(&mut input).map_err(message)?;
    let mut scanner = Scanner::new(input, limits);
    loop {
        if matches!(scanner.next().map_err(message)?.event, Event::Eof) {
            return Ok(scanner.word_ids());
        }
    }
}

/// The settings part that the relationships of `main` name, as the archive spells it, or
/// `None` when they name none or a target that names no part. Two settings relationships
/// refuse the document, as two styles relationships do.
pub(super) fn settings_part(
    archive: Archive<'_>,
    main: &str,
    limits: &Limits,
) -> Result<Option<String>, OpenError> {
    let (relationships, directory) = relationships::part_of(main);
    if archive.canonical_name(&relationships).is_none() {
        return Ok(None);
    }
    let Some(target) = relationship_target(archive, &relationships, &SETTINGS, limits)? else {
        return Ok(None);
    };
    Ok(resolve_target(&directory, &target)
        .and_then(|name| archive.canonical_name(&name).map(str::to_owned)))
}

/// What a settings part read from `input` asks about tracked changes; `None` when it does
/// not scan. Only the children of its root, `w:settings`, count, as only there does Word
/// read them; a part with another root asks nothing.
fn read_settings(mut input: impl BufRead, limits: &Limits) -> Option<Settings> {
    skip_byte_order_mark(&mut input).ok()?;
    let mut scanner = Scanner::new(input, limits);
    let mut settings = Settings::default();
    let mut depth = 0usize;
    loop {
        let Scanned {
            space,
            event,
            namespaces,
            ..
        } = scanner.next().ok()?;
        let (element, start) = match &event {
            Event::Start(element) => (element, true),
            Event::Empty(element) => (element, false),
            Event::End(_) => {
                depth = depth.saturating_sub(1);
                continue;
            }
            Event::Eof => return Some(settings),
            _ => continue,
        };
        let local = element.local_name();
        if depth == 0 && (space.word_uri().is_none() || local.as_ref() != "settings") {
            return Some(settings);
        }
        if depth == 1 && space.word_uri().is_some() {
            let value = |local| namespaces.attribute(element, space, local);
            match local.as_ref() {
                "trackRevisions" => settings.tracks = on(value("val").as_deref(), true),
                "documentProtection" => {
                    settings.requires = value("edit").as_deref() == Some("trackedChanges")
                        && on(value("enforcement").as_deref(), false);
                }
                _ => {}
            }
        }
        depth += usize::from(start);
    }
}

/// Whether an on/off value (`ST_OnOff`) is on; `absent` when there is none.
fn on(value: Option<&str>, absent: bool) -> bool {
    match value {
        None => absent,
        Some(value) => matches!(value, "1" | "true" | "on"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authors_are_checked() {
        assert_eq!(Tracking::new("A").expect("an author").author(), "A");
        assert!(Tracking::new("x".repeat(255)).is_ok());
        assert!(Tracking::new("é".repeat(255)).is_ok());
        for refused in [String::new(), "x".repeat(256), "a\u{1}b".to_owned()] {
            let error = Tracking::new(refused).expect_err("refused");
            assert_eq!(error.code(), "invalid_tracking");
        }
        assert!(Tracking::new("tab\tand\nline").is_ok());
        assert_eq!(
            Tracking::new("a\u{fffe}").expect_err("refused").to_string(),
            "invalid tracking: the author contains '\\u{fffe}', which XML does not allow"
        );
    }

    #[test]
    fn dates_are_checked() {
        let at = |date: &str| Tracking::new("A").expect("an author").with_date(date);
        for date in [
            "2026-12-04T15:30:00",
            "0001-01-01T00:00:00",
            "9999-12-31T23:59:59",
            "2024-02-29T12:00:00",
            "2000-02-29T12:00:00",
        ] {
            assert_eq!(at(date).expect(date).date(), Some(date));
        }
        for date in [
            "",
            "2026-12-04",
            "2026-12-04T15:30:00Z",
            "2026-12-04T15:30",
            "2026-12-04 15:30:00",
            "+026-12-04T15:30:00",
            "0000-01-01T00:00:00",
            "2026-00-04T15:30:00",
            "2026-13-04T15:30:00",
            "2026-04-31T15:30:00",
            "2025-02-29T15:30:00",
            "1900-02-29T15:30:00",
            "2026-12-04T24:00:00",
            "2026-12-04T23:60:00",
            "2026-12-04T23:59:60",
            "２026-12-04T15:30:00",
        ] {
            assert!(at(date).is_err(), "{date:?}");
        }
        assert_eq!(
            at("2026-02-30T00:00:00").expect_err("refused").to_string(),
            "invalid tracking: the date \"2026-02-30T00:00:00\" is not a date and time written YYYY-MM-DDThh:mm:ss: the month has no such day"
        );
    }

    /// Only the root's children count, in the WordprocessingML namespace; an on/off
    /// element without a value is on, and protection counts only when enforced.
    #[test]
    fn settings_are_read_from_the_roots_children() {
        let read = |children: &str| {
            let xml = format!(
                r#"<w:settings xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:x">{children}</w:settings>"#
            );
            let settings = read_settings(xml.as_bytes(), &Limits::default()).expect("scans");
            (settings.tracks, settings.requires)
        };
        assert_eq!(read(""), (false, false));
        assert_eq!(read("<w:trackRevisions/>"), (true, false));
        assert_eq!(read(r#"<w:trackRevisions w:val="false"/>"#), (false, false));
        assert_eq!(read(r#"<w:trackRevisions w:val="on"/>"#), (true, false));
        assert_eq!(read("<x:trackRevisions/>"), (false, false));
        assert_eq!(read("<w:a><w:trackRevisions/></w:a>"), (false, false));
        assert_eq!(
            read(r#"<w:documentProtection w:edit="trackedChanges" w:enforcement="1"/>"#),
            (false, true)
        );
        assert_eq!(
            read(r#"<w:documentProtection w:edit="trackedChanges"/>"#),
            (false, false)
        );
        assert_eq!(
            read(r#"<w:documentProtection w:edit="readOnly" w:enforcement="true"/>"#),
            (false, false)
        );
        assert!(read_settings(&b"<w:settings"[..], &Limits::default()).is_none());
        let elsewhere = |root: &str| {
            let xml = format!(
                r#"<{root} xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:x="urn:x"><w:trackRevisions/></{root}>"#
            );
            let settings = read_settings(xml.as_bytes(), &Limits::default()).expect("scans");
            (settings.tracks, settings.requires)
        };
        assert_eq!(elsewhere("w:document"), (false, false));
        assert_eq!(elsewhere("x:settings"), (false, false));
    }
}
