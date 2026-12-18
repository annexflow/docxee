//! Edits of a fixture, one at a time through their own methods or several as a batch, each
//! naming a block of the outline, often an empty one, and, mostly, a fragment cut from that
//! block's text, with tracking turned on and off between them.
//!
//! After an edit or batch that applies, the revision moves by one, and the saved document
//! opens again and reads as the edited one: the same outline, block texts, styles and
//! text. After one that is refused, the revision stays, the document reads as before, and
//! it saves to the same bytes as before. While tracking, an edit made alone that is not a
//! replacement is refused as one tracking cannot record.

#![no_main]

use arbitrary::Arbitrary;
use docxee::{
    Address, BlockKind, Document, Edit, EditError, Format, ParagraphStyle, Picture, Position,
    Tracking,
};
use docxee_fuzz::{CONTRACT_RU, PNG, REPORT_EN, Reading, Session, limits, word_like};
use libfuzzer_sys::fuzz_target;

/// Most steps an input takes: each one saves the document and opens it again.
const MAX_STEPS: usize = 8;

/// Most edits of one batch.
const MAX_BATCH: usize = 8;

#[derive(Debug, Arbitrary)]
struct Input {
    fixture: Fixture,
    steps: Vec<Step>,
}

/// The document the edits start from.
#[derive(Debug, Arbitrary)]
enum Fixture {
    WordLike,
    ContractRu,
    ReportEn,
}

impl Fixture {
    fn bytes(&self) -> &'static [u8] {
        match self {
            Self::WordLike => word_like(),
            Self::ContractRu => CONTRACT_RU,
            Self::ReportEn => REPORT_EN,
        }
    }
}

#[derive(Debug, Arbitrary)]
enum Step {
    /// One edit, through its own method.
    Alone(Action),
    /// Edits applied as one batch, planned on the current revision or on a later one that
    /// does not exist.
    Batch { actions: Vec<Action>, stale: bool },
    /// Tracking turned on under an author, when it is one, or off.
    Track(Option<String>),
}

/// The block an action names.
#[derive(Debug, Arbitrary)]
enum Place {
    /// The block at this position of the outline, counted modulo its length.
    Outline(u16),
    /// The block at this position among those whose text is empty or holds only line
    /// feeds, such as an empty paragraph or cell, counted modulo their number.
    Empty(u16),
    /// An address as a caller could write it, of a block or of none.
    Written(String),
}

/// The text an action names inside its block.
#[derive(Debug, Arbitrary)]
enum Fragment {
    /// Characters of the block's text: `chars` plus one from character `start`, both
    /// counted modulo what the text has.
    Cut { start: u16, chars: u8 },
    /// Any text, which the block may hold once, several times or not at all.
    Written(String),
}

#[derive(Debug, Arbitrary)]
enum Style {
    Normal,
    Title,
    Subtitle,
    Heading(u8),
    Quote,
    IntenseQuote,
    ListParagraph,
    ListBullet,
    ListNumber,
    Caption,
    NoSpacing,
}

impl Style {
    fn paragraph_style(&self) -> ParagraphStyle {
        match self {
            Self::Normal => ParagraphStyle::Normal,
            Self::Title => ParagraphStyle::Title,
            Self::Subtitle => ParagraphStyle::Subtitle,
            Self::Heading(level) => {
                ParagraphStyle::heading(level % 9 + 1).expect("levels run from 1 to 9")
            }
            Self::Quote => ParagraphStyle::Quote,
            Self::IntenseQuote => ParagraphStyle::IntenseQuote,
            Self::ListParagraph => ParagraphStyle::ListParagraph,
            Self::ListBullet => ParagraphStyle::ListBullet,
            Self::ListNumber => ParagraphStyle::ListNumber,
            Self::Caption => ParagraphStyle::Caption,
            Self::NoSpacing => ParagraphStyle::NoSpacing,
        }
    }
}

#[derive(Debug, Arbitrary)]
enum Action {
    ReplaceText {
        all: bool,
        place: Place,
        fragment: Fragment,
        replacement: String,
    },
    FillText {
        place: Place,
        text: String,
    },
    FormatText {
        place: Place,
        fragment: Fragment,
        bold: Option<bool>,
        italic: Option<bool>,
        underline: Option<bool>,
        strike: Option<bool>,
    },
    SetParagraphStyle {
        place: Place,
        style: Style,
    },
    DeleteBlock {
        place: Place,
    },
    InsertRow {
        place: Place,
        after: bool,
    },
    InsertMarkdown {
        place: Place,
        after: bool,
        markdown: String,
    },
    InsertPicture {
        place: Place,
        after: Fragment,
        description: String,
        width: Option<f64>,
    },
    ReplacePicture {
        place: Place,
        index: u8,
    },
}

impl Action {
    /// The edit this action makes of a document that reads as `reading`, or `None` when
    /// its address is not one.
    fn edit(&self, reading: &Reading) -> Option<Edit> {
        let edit = match self {
            Self::ReplaceText {
                all,
                place,
                fragment,
                replacement,
            } => {
                let address = place.address(reading)?;
                let fragment = fragment.text(reading, &address);
                if *all {
                    Edit::replace_all(address, fragment, replacement.as_str())
                } else {
                    Edit::replace_text(address, fragment, replacement.as_str())
                }
            }
            Self::FillText { place, text } => Edit::fill_text(place.address(reading)?, text),
            Self::FormatText {
                place,
                fragment,
                bold,
                italic,
                underline,
                strike,
            } => {
                let address = place.address(reading)?;
                let fragment = fragment.text(reading, &address);
                let mut format = Format::new();
                for (setting, set) in [
                    (bold, Format::bold as fn(Format, bool) -> Format),
                    (italic, Format::italic),
                    (underline, Format::underline),
                    (strike, Format::strike),
                ] {
                    if let Some(on) = *setting {
                        format = set(format, on);
                    }
                }
                Edit::format_text(address, fragment, format)
            }
            Self::SetParagraphStyle { place, style } => {
                Edit::set_paragraph_style(place.address(reading)?, style.paragraph_style())
            }
            Self::DeleteBlock { place } => Edit::delete_block(place.address(reading)?),
            Self::InsertRow { place, after } => {
                Edit::insert_row(place.address(reading)?, position(*after))
            }
            Self::InsertMarkdown {
                place,
                after,
                markdown,
            } => {
                Edit::insert_markdown(place.address(reading)?, position(*after), markdown.as_str())
            }
            Self::InsertPicture {
                place,
                after,
                description,
                width,
            } => {
                let address = place.address(reading)?;
                let after = after.text(reading, &address);
                let mut picture = Picture::new(PNG).with_description(description.as_str());
                if let Some(width) = width {
                    picture = picture.with_width(*width);
                }
                Edit::insert_picture(address, after, picture)
            }
            Self::ReplacePicture { place, index } => {
                Edit::replace_picture(place.address(reading)?, usize::from(*index), PNG)
            }
        };
        Some(edit)
    }
}

/// Where an insertion goes: after its block or row, or before it.
fn position(after: bool) -> Position {
    if after {
        Position::After
    } else {
        Position::Before
    }
}

impl Place {
    fn address(&self, reading: &Reading) -> Option<Address> {
        match self {
            Self::Outline(position) => {
                let blocks = &reading.blocks;
                let at = usize::from(*position).checked_rem(blocks.len())?;
                Some(blocks[at].address.clone())
            }
            Self::Empty(position) => {
                let empty = || {
                    let blocks = reading.blocks.iter();
                    blocks.filter(|seen| seen.text.chars().all(|c| c == '\n'))
                };
                let at = usize::from(*position).checked_rem(empty().count())?;
                empty().nth(at).map(|seen| seen.address.clone())
            }
            Self::Written(address) => address.parse().ok(),
        }
    }
}

impl Fragment {
    fn text(&self, reading: &Reading, address: &Address) -> String {
        match self {
            Self::Cut { start, chars } => {
                let text = block_text(reading, address).unwrap_or_default();
                let count = text.chars().count();
                let Some(start) = usize::from(*start).checked_rem(count) else {
                    return String::new();
                };
                let length = 1 + usize::from(*chars) % (count - start);
                text.chars().skip(start).take(length).collect()
            }
            Self::Written(text) => text.clone(),
        }
    }
}

/// The text of the block at `address` as `reading` saw it.
fn block_text<'a>(reading: &'a Reading, address: &Address) -> Option<&'a str> {
    let seen = reading
        .blocks
        .iter()
        .find(|seen| seen.address == *address)?;
    Some(&seen.text)
}

/// What a document must read as after `edits` apply to it, beyond what every edit
/// promises.
enum Expected {
    /// Nothing more: the edits add, remove or rewrite text.
    Anything,
    /// What it read as before: formatting and pictures change no text.
    Unchanged,
    /// What it read as before but for paragraph styles: a paragraph style changes no
    /// text. The paragraphs of the block at `address`, when one edit set `style` on it,
    /// report that style.
    Restyled {
        set: Option<(Address, ParagraphStyle)>,
    },
    /// The same blocks, the one at `address` reading as `text`: a replacement or a fill.
    Rewritten { address: Address, text: String },
}

impl Expected {
    fn of(edits: &[&Edit], reading: &Reading) -> Self {
        let keeps_text = |edit: &&Edit| {
            matches!(
                edit,
                Edit::FormatText { .. }
                    | Edit::SetParagraphStyle { .. }
                    | Edit::InsertPicture { .. }
                    | Edit::ReplacePicture { .. }
            )
        };
        if edits.iter().all(keeps_text) {
            if !edits
                .iter()
                .any(|edit| matches!(edit, Edit::SetParagraphStyle { .. }))
            {
                return Self::Unchanged;
            }
            let set = match edits {
                [Edit::SetParagraphStyle { address, style, .. }] => Some((address.clone(), *style)),
                _ => None,
            };
            return Self::Restyled { set };
        }
        let (address, text) = match edits {
            [
                Edit::ReplaceText {
                    address,
                    fragment,
                    replacement,
                    ..
                },
            ] => (
                address,
                replaced(block_text(reading, address), fragment, replacement),
            ),
            [Edit::FillText { address, text, .. }] => {
                (address, filled(block_text(reading, address), text))
            }
            _ => return Self::Anything,
        };
        match text {
            Some(text) => Self::Rewritten {
                address: address.clone(),
                text,
            },
            None => Self::Anything,
        }
    }

    /// Checks that `after`, what the edited document reads as, is what `before` became.
    fn check(&self, before: &Reading, after: &Reading) {
        match self {
            Self::Anything => {}
            Self::Unchanged => assert_eq!(after, before, "the edits change no text"),
            Self::Restyled { set } => {
                let unstyled = |reading: &Reading| {
                    let mut reading = reading.clone();
                    for seen in &mut reading.blocks {
                        seen.style = None;
                    }
                    reading
                };
                assert_eq!(
                    unstyled(after),
                    unstyled(before),
                    "a paragraph style changes no text"
                );
                let Some((address, style)) = set else {
                    return;
                };
                let printed = address.to_string();
                let inside = format!("{printed}.");
                for seen in &after.blocks {
                    let at = seen.address.to_string();
                    if seen.kind == BlockKind::Paragraph
                        && (at == printed || at.starts_with(&inside))
                    {
                        let builtin = seen.style.as_ref().and_then(|seen| seen.builtin);
                        assert_eq!(builtin, Some(*style), "{at} has the style set");
                    }
                }
            }
            Self::Rewritten { address, text } => {
                let blocks = |reading: &Reading| {
                    let blocks = reading.blocks.iter();
                    blocks
                        .map(|seen| (seen.address.clone(), seen.kind))
                        .collect::<Vec<_>>()
                };
                assert_eq!(
                    blocks(after),
                    blocks(before),
                    "a replacement or a fill keeps the blocks"
                );
                assert_eq!(
                    block_text(after, address),
                    Some(text.as_str()),
                    "{address} reads as replaced or filled"
                );
            }
        }
    }
}

/// `text` with the only occurrence of `fragment` replaced, as a replacement reads, when
/// that can be told from the text alone: it holds no carriage return, and the fragment
/// occurs in it once, overlapping occurrences and those across paragraphs counted.
fn replaced(text: Option<&str>, fragment: &str, replacement: &str) -> Option<String> {
    let feeds = |text: &str| text.replace("\r\n", "\n").replace('\r', "\n");
    let (text, fragment) = (text?, feeds(fragment));
    if text.contains('\r') || fragment.is_empty() {
        return None;
    }
    let mut starts = text
        .char_indices()
        .map(|(start, _)| start)
        .filter(|&start| text[start..].starts_with(&fragment));
    let (Some(start), None) = (starts.next(), starts.next()) else {
        return None;
    };
    let end = start + fragment.len();
    Some([&text[..start], &feeds(replacement), &text[end..]].concat())
}

/// `text`, which a block that read as `empty` was filled with, as the block reads after
/// the fill: a fill writes into the first of the block's paragraphs, which all read as
/// empty, and a carriage return in `text` counts as a line feed.
fn filled(empty: Option<&str>, text: &str) -> Option<String> {
    let feeds = text.replace("\r\n", "\n").replace('\r', "\n");
    Some(feeds + empty?)
}

/// Whether an edit applied; a refusal's message is formatted on the way, as a caller
/// reporting it would.
fn report<E: ToString>(result: Result<(), E>) -> bool {
    result.map_err(|error| error.to_string()).is_ok()
}

/// Makes `edit` through its own method, as a caller editing one thing at a time does.
fn apply_alone(document: &mut Document, edit: Edit) -> Result<(), EditError> {
    match edit {
        Edit::ReplaceText {
            address,
            fragment,
            replacement,
            ..
        } => document.replace_text(&address, &fragment, &replacement),
        Edit::ReplaceAll {
            address,
            fragment,
            replacement,
            ..
        } => document
            .replace_all(&address, &fragment, &replacement)
            .map(drop),
        Edit::FillText { address, text, .. } => document.fill_text(&address, &text),
        Edit::FormatText {
            address,
            fragment,
            format,
            ..
        } => document.format_text(&address, &fragment, format),
        Edit::SetParagraphStyle { address, style, .. } => {
            document.set_paragraph_style(&address, style)
        }
        Edit::InsertPicture {
            address,
            after,
            picture,
            ..
        } => document.insert_picture(&address, &after, &picture),
        Edit::ReplacePicture {
            address,
            index,
            bytes,
            ..
        } => document.replace_picture(&address, index, bytes),
        Edit::DeleteBlock { address, .. } => document.delete_block(&address),
        Edit::InsertRow {
            address, position, ..
        } => {
            let row = document.insert_row(&address, position)?;
            assert!(
                document
                    .block_text(&row)
                    .is_some_and(|text| text.trim().is_empty()),
                "the new row {row} is in the outline, empty"
            );
            Ok(())
        }
        Edit::InsertMarkdown {
            address,
            position,
            markdown,
            ..
        } => {
            let inserted = document.insert_markdown(&address, position, &markdown)?;
            assert!(
                !inserted.is_empty(),
                "an insertion that applies adds blocks"
            );
            for address in inserted {
                assert!(
                    document.block_text(&address).is_some(),
                    "the inserted block {address} is in the outline"
                );
            }
            Ok(())
        }
        edit => unreachable!("every kind of edit is made above: {edit:?}"),
    }
}

fuzz_target!(|input: Input| {
    let Ok(document) = Document::open_with_limits(input.fixture.bytes(), &limits()) else {
        panic!("the fixtures open with the fuzzing limits");
    };
    let mut session = Session::new(document);
    for step in input.steps.iter().take(MAX_STEPS) {
        let reading = session.reading();
        match step {
            Step::Alone(action) => {
                let Some(edit) = action.edit(reading) else {
                    continue;
                };
                let expected = Expected::of(&[&edit], reading);
                session.edit(
                    true,
                    |document| {
                        let untracked = document.tracking().is_some()
                            && !matches!(edit, Edit::ReplaceText { .. } | Edit::ReplaceAll { .. });
                        let result = apply_alone(document, edit);
                        assert!(
                            !untracked || matches!(result, Err(EditError::TrackingUnsupported)),
                            "while tracking, an edit other than a replacement is refused"
                        );
                        report(result)
                    },
                    |before, after| expected.check(before, after),
                );
            }
            Step::Batch { actions, stale } => {
                let edits: Vec<Edit> = actions
                    .iter()
                    .take(MAX_BATCH)
                    .filter_map(|action| action.edit(reading))
                    .collect();
                let expected = Expected::of(&edits.iter().collect::<Vec<_>>(), reading);
                session.edit(
                    !edits.is_empty(),
                    |document| {
                        let base = document.revision();
                        let planned = if *stale {
                            (base.number() + 1).into()
                        } else {
                            base
                        };
                        report(document.apply(planned, &edits).map(drop))
                    },
                    |before, after| expected.check(before, after),
                );
            }
            Step::Track(author) => {
                let tracking = match author {
                    Some(author) => match Tracking::new(author.as_str()) {
                        Ok(tracking) => Some(tracking),
                        Err(_) => continue,
                    },
                    None => None,
                };
                session.set_tracking(tracking);
            }
        }
    }
});
