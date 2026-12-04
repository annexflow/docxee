# ADR 0015: Tracked changes are written and resolved in Word's markup, paragraph by paragraph

- **Status:** accepted
- **Date:** 2026-12-04

## Context

A caller that lets a program edit documents people then open in Word has two needs. A
person wants to review what the program changed in Word's Review pane, and accept or reject
it there: the program's edits should be recorded as tracked changes. And a person or the
program wants to resolve the changes a document already holds, written by other reviewers:
accept or reject them. The markup of tracked changes, what accepting and rejecting each
kind does and where Word departs from the standard are in
[docs/tracked-changes.md](../tracked-changes.md), with its sources and the questions only a
document made in Word can answer.

docxee meets tracked changes on every read and edit already:

- **Insertions and move destinations around runs** (`w:ins`, `w:moveTo`) are text. A
  fragment wholly inside one is replaced or formatted in place, untracked; a fragment
  across its edge is refused (`cuts_tracked_change`,
  [ADR 0003](0003-edits-refuse-what-they-would-move.md)).
- **Deletions and move sources around runs** (`w:del`, `w:moveFrom`) are skipped, with the
  field characters inside them (`names::HIDES_TEXT`), in the index and in extraction alike
  ([ADR 0009](0009-streaming-text-extraction.md)). Between a fragment's ends they refuse
  the edit, and so do the range markers of a move.
- **A paragraph mark's change** (`w:pPr/w:rPr/w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`) is
  not read: a paragraph whose mark is a tracked deletion is still its own block with its
  own line, though Word's final view joins it to the next one. `fill_text` refuses a
  paragraph whose mark is deleted or moved away, since accepting would join the new text
  to the next paragraph, and fills one whose mark is inserted or moved here
  ([ADR 0010](0010-filling-empty-blocks.md)).
- **Formatting changes** (`w:rPrChange`, `w:pPrChange`) are not read, the old properties
  included: `p13` of the `word-like` fixture holds a run whose old properties hide it.
  `format_text` refuses a run with `w:rPrChange`, and `set_paragraph_style` a paragraph
  whose `w:pPr` holds `w:pPrChange` (ADR 0003), since rejecting the older change would undo
  the edit too. `fill_text` writes its run with the mark's properties without their change
  markers.
- **Deleting a block** ([ADR 0006](0006-blocks-deleted-whole.md)) refuses a block that
  holds either half of a move, a mark's move included, any end of a custom XML move range,
  or one end of a custom XML insertion or deletion range whose other end lies outside it,
  and takes any other change with the block. Neither `delete_block` nor
  `insert_markdown` looks at the paragraph before the place: deleting or inserting a block
  right after a paragraph whose mark is a tracked deletion changes what that paragraph
  joins once the deletion is accepted, and nothing refuses it.
- **Tables.** Rows and cells read as their markup has them
  ([ADR 0008](0008-table-structure.md)). The streaming pass records for every cell whether
  it, or its row, is a tracked insertion, deletion or change of merge, and `fill_text`
  refuses such a cell and every block in it. `delete_block` takes a row with tracked
  changes of its own, and `insert_row` leaves every tracked change out of its copy
  ([ADR 0012](0012-rows-inserted-and-deleted.md)).
- **Settings.** `settings.xml` is not read. A run split off another keeps that run's
  attributes, `w:rsid*` included.
- `Revision` is a public name already: the version of a document that batches are planned
  against.

Tracked changes touch every part of the crate's design:

- **The text.** A deletion has text the person can see struck through in Word, but that
  the final document will not have.
- **One core** ([ADR 0004](0004-one-editing-core.md)). Recording a change is another tree
  edit of the same paragraph, so it should go through `Document::edit_paragraph` with the
  same checks. Resolving a change of a paragraph's mark joins two paragraphs into one: a
  change of the block structure.
- **No whole main part.** Accepting every change of a document compared by Word touches
  nearly every paragraph; held as edited XML, that is the main part again (rule 3 of
  `AGENTS.md`).
- **Refusing what two readers read differently** (rule 10). Changes have ids that must not
  collide, moves have two halves paired by name, and Word departs from the standard in
  places.

## Options considered

For how a caller sees changes:

1. **The text with all changes accepted, as today**, plus flags on blocks and a list of
   changes read on demand.
2. **The original text**, all changes rejected.
3. **Both, with inline markers** around inserted and deleted text. Every caller would have
   to handle the markers, the risk [ADR 0002](0002-hidden-text.md) rejected for hidden
   text.

For who decides that an edit is tracked, and as whom:

1. **A tracking mode on the document**, set by the caller with an author and an optional
   date, like Word's Track Changes switch. Every edit and batch after it is recorded.
2. **A tracked twin of every edit method** and of `apply`.
3. **A flag on every `Edit`.**

For how a change is named when it is accepted or rejected:

1. **Its `w:id`**, refused where the document repeats it.
2. **A number docxee gives each change** in document order, valid for one revision, like
   block addresses.
3. **A block address and an id.**

For changes that join or remove blocks (a paragraph mark, a row, a move):

1. **Refuse them**, and resolve only changes inside one paragraph.
2. **Resolve them through new primitives of the core** that keep the block structure and
   the journal: joining a paragraph to the next sibling, removing a row, removing a marker
   between blocks.

For accepting or rejecting every change of a large document:

1. **One paragraph edit per paragraph**, held as edited XML until saving.
2. **A transform applied while saving streams the main part**, recorded in the journal,
   with the index brought up to date by one streaming pass.

## Decision

Option 1 for how a caller sees changes, who decides and how a change is named, option 2
for changes that join or remove blocks, and option 2 for the whole of a large document once
resolving per block has shipped with option 1. The decisions one by one, D1 to D23, are
[below](#decisions-in-brief).

**Reading.** The text stays Word's final view at the run level, so that a caller plans
edits on what the document will say. Each block says whether it holds tracked changes and
what happened to its paragraph mark, as it says whether it holds hidden text: the index
keeps flags for every paragraph, read by the streaming pass and by the paragraph tree alike
(rule 4 of `AGENTS.md`), with the unit test that compares the two readers extended to them.
`Paragraph` has no byte to spare since [ADR 0014](0014-styles-in-the-outline.md) gave its
last two to the style, so the flags share the two bytes that `hidden` and `table` take
today, which use three of their sixteen bits, and the entry stays at 48 bytes. A paragraph
whose mark is deleted stays a block of its own: an address names one element, and an edit
reaches one tree. `Document::tracked_changes()` lists the changes in one streaming pass
over the paragraphs flagged as holding any: id, kind, author, date, the block, the inserted
or deleted text and where it sits in the block's text. Deleted text that is hidden, and
deleted field code, are left out and flagged as ADR 0002 asks. Extraction reads the final
view as the index does and stays as it is (rule 18). The public names say "tracked change"
(`TrackedChange`, `ChangeKind`, `Changes`, `accept_changes`), since `Revision` is taken and
the error code `cuts_tracked_change` already says so.

**Recording.** `Document::set_tracking(Some(Tracking))` turns tracking on; `Tracking` holds
an author, required and checked (not empty, at most 255 characters, XML characters only),
and an optional date, year to second, that the caller gives and docxee writes as given with
a trailing `Z`, the way Word writes local time. docxee reads no clock. Tracking is not an
edit: it does not move the revision, and a batch is tracked or not as a whole. While
tracking:

- `replace_text` splits runs where the fragment starts and ends inside them, as
  `format_text` splits them, wraps the fragment's runs in one `w:del` with `w:t` turned
  into `w:delText`, and puts the replacement after it in a new run inside `w:ins`, with
  the properties of the run where the fragment started. An empty replacement writes only
  the deletion. A fragment wholly inside an insertion by the tracking author is replaced
  in place, as Word changes its own user's insertion.
- `format_text` adds to every run it formats a `w:rPrChange` holding a copy of the run's
  properties before the edit, as the last child of `w:rPr`.
- `set_paragraph_style` adds a `w:pPrChange` holding the paragraph's properties before the
  edit, without its mark's run properties and section properties, as the last child of
  `w:pPr`.
- `insert_picture` and `fill_text` wrap the run they add in `w:ins`.
- `delete_block` of a paragraph wraps its runs in `w:del` and marks its paragraph mark
  deleted. The block stays, with empty text, until the change is accepted.
- `insert_markdown` writes its runs inside `w:ins` and marks every paragraph mark it adds
  as inserted. After the last block of a container it is refused (`required_block`) until
  it writes Word's form there.
- `insert_row` writes its row as an insertion, `delete_block` of a row or a table marks its
  rows as deletions (`w:trPr/w:ins`, `w:trPr/w:del`), and the tables `insert_markdown`
  writes have their rows marked inserted.
- An edit that has no tracked form yet is refused, never applied untracked:
  `replace_picture`, `delete_block` of a content control, and each edit above until the
  step of the [order of work](#order-of-work) that records it.

A tracked edit refuses what its untracked twin refuses, and also any fragment that touches
a change of another author, or a run or paragraph whose formatting is already a tracked
change (`cuts_tracked_change`). Word's handling of edits inside another author's change (a
deletion nested in their insertion, their insertion split around a new one) comes later.

**Ids.** A new change takes an id larger than every numeric `w:id` of the main part,
recorded while indexing as the largest drawing id is (`Index::drawing_ids`), and of every
other part that can hold annotations: the headers, footers, notes and comments that the
main part's relationships name, which `next_drawing_id` reads for drawing ids
(`picture/ids.rs`), read once on the first tracked edit. Ids then come from a counter that
the journal restores when a batch is undone, so a refused batch leaves no trace in later
output. An id past `i32::MAX` is refused as an unusable part, as a drawing id is. docxee
writes no `w:rsid*` attributes: a run that holds text docxee writes carries none, while a
run split off another keeps that run's attributes. It never changes `w:trackRevisions`
unasked; `Document` reports whether `settings.xml` asks Word to track changes and whether
protection requires it, and the caller decides.

**Resolving.** `accept_changes(&Changes)` and `reject_changes(&Changes)`, and the two as
`Edit`s, take a selection: every change of a block, the changes with given ids, the changes
of one author, or all. A change is named by its `w:id`; a selection by an id the document
repeats is refused (`ambiguous_change`), and a block selection still works there. Rejecting
is accepting the inverse, as Open-XML-PowerTools does it: an insertion read as a deletion,
a move source as a destination, old properties as new ones. A run that is both inserted and
deleted, in either nesting, carries two marks resolved one at a time.

Resolution goes through the core:

- Changes inside one paragraph (run insertions and deletions, formatting, paragraph
  properties, a mark's change that joins nothing, inserted numbering) are paragraph edits,
  under the checks every paragraph edit makes. Two more are added: the fields open at the
  paragraph's end must not change, so `cuts_field` refuses a change that would turn field
  characters on or off; and text that would become hidden or shown refuses the change
  (`changes_hidden_text`), as `set_paragraph_style` refuses it.
- A deletion accepted, or an insertion rejected, takes its content out as `delete_block`
  takes a block: refused when that content holds one end of a bookmark, permission range,
  field or custom XML range whose other end lies outside it, or a comment's anchor; ranges
  wholly inside go with it.
- A paragraph mark deleted or moved away and accepted, or inserted and rejected, joins the
  paragraph to the next block when that block is a paragraph of the same container: the
  first paragraph's bytes are left out, as a deleted block's are, and the next paragraph is
  edited to begin with the first one's content. The join is refused when the next block is
  a table or a content control, the paragraph ends its container, or it holds a section
  break, unless nothing would be left of the paragraph, which then goes whole. Until a
  document made in Word settles whose properties the joined paragraph keeps, a join of two
  paragraphs with different properties is refused.
- A move is resolved as one change of two halves, found by the `w:name` of their range
  markers. Range markers that sit between blocks are left out as deleted blocks are. A
  half without its partner is refused (`unpaired_move`).
- Rows inserted or deleted follow the table edits of ADR 0012: a row is removed whole, by
  its byte range, and a table whose last row goes is removed under the checks
  `delete_block` makes. Cell changes (`w:cellIns`, `w:cellDel`, `w:cellMerge`), custom XML
  range changes, changes in math and changes outside the main part are listed but refused
  (`unsupported_change`).

Accepting or rejecting every change of the document, or an author's changes over the whole
document, is a transform recorded in the journal and applied by the saving pass one
paragraph at a time, with the index brought up to date by a streaming pass. Until it
exists, those selections run paragraph by paragraph and are bounded by the limits.

## Decisions in brief

Each decision names what it rejected. All are accepted.

- **D1. What a block's text shows.** Word's final view at the run level, as the index reads
  it; flags and a list of changes beside it. It is what Word's default Simple Markup view
  shows, and edits are planned on the result. Rejected: the original view; both with
  inline markers.
- **D2. A paragraph whose mark is deleted.** One block per `w:p`, flagged
  (`Block::mark_change()`), its text what remains, usually nothing. Rejected: joining it to
  the next block in the outline, which would make one address span two elements.
- **D3. Public names.** "Tracked change": `TrackedChange`, `ChangeKind`, `Changes`,
  `accept_changes`, `reject_changes`, codes ending in `_change`; `Revision` keeps its
  released meaning. Rejected: renaming `Revision` to `Version` and saying "revision" as
  OOXML does.
- **D4. Who turns tracking on.** A mode of the document, `set_tracking(Option<Tracking>)`;
  the edit methods, `Edit` and their refusals stay as they are, and a batch is tracked as a
  whole. Rejected: a tracked twin of every edit method; a flag on every `Edit`.
- **D5. Author and date.** The author required and checked (not empty, at most 255
  characters, XML characters only); the date optional, given by the caller, year to
  second, written as given with a trailing `Z`; no clock read and no `w16du:dateUtc`, so
  output stays deterministic. Rejected: a required UTC date; local time in `w:date` and UTC
  in `w16du:dateUtc`, which may come later if Word's display needs it.
- **D6. Ids of new changes.** Larger than every numeric `w:id` of the main part, recorded
  while indexing, and of the parts that can hold annotations, read once on the first
  tracked edit; a counter the journal restores; an id past `i32::MAX` refused as an
  unusable part. Every tracked edit takes ids, so a counter keeps a batch linear where
  reading the edited paragraphs again for each id would not. Rejected: ids above those of
  revision elements only; renumbering every change on save, which rewrites paragraphs no
  edit touched.
- **D7. `w:rsid*` attributes.** docxee writes none: a run holding text docxee writes
  carries none, and a run split off another keeps that run's attributes. Rejected: a
  session rsid in `settings.xml` stamped on new runs; copying them into a new run from the
  run it is made like, which claims a provenance the run does not have.
- **D8. `w:trackRevisions` and protection.** Read and reported
  (`Document::word_tracks_changes()`, and `Document::requires_tracked_changes()` for
  `w:documentProtection w:edit="trackedChanges"` enforced), never changed implicitly; an
  explicit settings edit may come later. Rejected: turning `w:trackRevisions` on whenever
  docxee tracks; refusing untracked edits when protection requires tracking.
- **D9. Tracked edits that touch existing changes.** Refused (`cuts_tracked_change`), but
  for a fragment wholly inside an insertion by the tracking author, edited in place. Word's
  full behaviour, nesting a deletion in another author's insertion and splitting their
  insertion around a new one, comes later, once the reading side handles nested marks.
  Rejected: refusing own insertions too.
- **D10. What a tracked edit refuses.** What its untracked twin refuses, plus D9: in the
  final view a deleted note reference or picture still disappears, which ADR 0003 refuses
  to do silently. Rejected: relaxing refusals because deleted content stays in the XML.
- **D11. Tracked `delete_block`.** Of a paragraph: its runs in `w:del` and its mark
  deleted; the block stays until accepted. Refused for a container's last paragraph, a
  section break, a field cut, a move and a content control. A table or row is marked
  deleted row by row once rows are tracked (step 9). Rejected: deleting untracked in
  tracking mode, which would break the promise of the mode.
- **D12. Tracked `insert_markdown` at the end of a container.** Refused
  (`required_block`) first; Word's form follows soon: the previous paragraph's mark marked
  inserted, the last new paragraph given the original mark, its new properties recorded
  with `w:pPrChange`. Rejected: marking only the new last mark inserted, which would leave
  Word and docxee disagreeing on what rejecting leaves.
- **D13. What accepting and rejecting select.** One edit with a selection: all, a block
  and what it holds, ids, or an author. Rejected: ids only; all only.
- **D14. How a change is named.** Its `w:id`; a repeated id refuses a selection by id
  (`ambiguous_change`), and a block selection reaches it. Ids survive other edits, so a
  batch can be planned from one listing. Rejected: a number docxee gives each change for
  one revision; a block address with an id.
- **D15. Moves.** Both halves resolved together, paired by `w:name`; a half alone is
  refused (`unpaired_move`), since resolving one half leaves a container without its
  partner, which the standard calls non-conformant. Rejected: each half on its own, as a
  deletion or an insertion.
- **D16. Whose properties a joined paragraph keeps.** A join of paragraphs with different
  properties is refused until a document made in Word shows whether the following
  paragraph's properties or the first's survive; then docxee does as Word does. Rejected
  for now: choosing either from Open-XML-PowerTools, which contradicts itself.
- **D17. Where a join may happen.** Only with the next paragraph of the same container; a
  paragraph left with nothing goes whole; anything else is refused. Rejected: joining into
  a following content control or table, which rewrites structure the caller did not name,
  the repair ADR 0006 refused.
- **D18. What an accepted deletion or a rejected insertion takes out.** As `delete_block`:
  one end of a range or a comment's anchor refuses, whole ranges go. Rejected: lifting
  zero-width markers out to the change's place; removing everything.
- **D19. A formatting change that would hide or show text.** Resolving it is refused
  (`changes_hidden_text`), as `set_paragraph_style` refuses it. Rejected: allowing it and
  recomputing what is hidden.
- **D20. Accepting or rejecting the whole document.** A transform applied while saving,
  the index brought up to date by one streaming pass, later edits of those paragraphs
  parsed through it; it follows resolving per block, which runs paragraph by paragraph
  within the limits. Rejected: one paragraph edit per paragraph held as XML, which holds
  about the main part when every paragraph has changes; refusing over a size.
- **D21. Where changes are kept.** Flags for every paragraph in the index, in no more than
  a byte, sharing the bytes of `hidden` and `table`; the list read on demand by one
  streaming pass over flagged paragraphs, so open time and memory stay flat. Rejected: the
  index holding every change, when a compared document can hold a hundred thousand.
- **D22. Changes outside the main part, of cells, of custom XML and in math.** Listed or
  reported, refused when resolved (`unsupported_change`). Rejected: resolving them now as
  whole-part edits or grid arithmetic; docxee does not read those parts yet, Word 2007 did
  not track cell changes, and custom XML is rare.
- **D23. Two gaps of today.** Refused with `cuts_tracked_change`: `set_paragraph_style` on
  a paragraph whose `w:pPr` holds `w:pPrChange`, done in
  [#23](https://github.com/annexflow/docxee/pull/23) and recorded in ADR 0003; and
  `delete_block` or `insert_markdown` right after a paragraph whose mark is deleted or
  moved away, the first step below. Rejected: leaving them, since both change meaning
  silently.

## Consequences

- An edit arrives in Word as a tracked change under the author the caller names, and a
  person accepts or rejects it there. Word, LibreOffice and docxee read the same markup.
- The text a caller reads does not change meaning: it is still the final view. A deleted
  paragraph shows as an empty block flagged as deleted, so the outline keeps one block per
  element and addresses keep their meaning.
- Every refusal of today stays, and tracked edits add refusals around other authors'
  changes. A caller that wants to edit inside them resolves them first. While tracking, an
  edit without a tracked form is refused rather than applied untracked.
- New error codes are a contract (rule 9): `ambiguous_change`, `no_such_change`,
  `unsupported_change`, `unpaired_move`, and two that the pull requests adding them name:
  one for a join that cannot be made, and one for an edit tracking cannot record yet.
- The index entry of a paragraph stays 48 bytes. Reading the flags costs open time, which
  the step that adds them measures.
- Some behaviour depends on what Word does where the standard is silent or wrong. Each
  such question is settled by a document made in Word before the step that depends on it
  lands, and `tests/fixtures/README.md` records how it was made. The questions, and what
  to make in Word for each, are in
  [docs/tracked-changes.md](../tracked-changes.md#questions-for-documents-made-in-word).
- Of the two gaps of today, `set_paragraph_style` over `w:pPrChange` is closed; deleting or
  inserting a block right after a paragraph whose mark is deleted or moved away is the
  first step below.

## Order of work

Each step is a pull request that compiles, is tested and ships alone. What fixes a silent
error comes first, then what a caller needs first, its own edits reviewable in Word, then
resolving changes, then structure. Steps 1, 2 and 3 need nothing and can start now. Rows
no longer wait for other work: the table edits have landed (ADR 0008, ADR 0012), so
tracking rows needs only tracking mode and resolving inside a paragraph.

1. **The remaining gap (D23).** `delete_block` and `insert_markdown` refuse, with
   `cuts_tracked_change`, to delete or insert a block right after a paragraph whose mark is
   a tracked deletion or the source of a move. The mark of the paragraph before the deleted
   block, or before the place of the insertion, is read as a paragraph edit reads its
   paragraph, until step 2 makes it a lookup. Needs nothing.
2. **Change flags in the index (D21).** Whether a paragraph holds run changes and
   property changes, and whether its mark is inserted, deleted, moved here or moved away,
   in the bytes of `hidden` and `table`. The streaming pass reads them, inside the subtrees
   it skips for text too (`w:pPr`, `w:del`), and so does `ParagraphTree`; the unit test that
   compares the readers compares the flags, and `edit_paragraph` updates them as it updates
   `hidden`, its journal entry restoring them. `Block::has_tracked_changes()`,
   `Block::mark_change()` and `Document::has_tracked_changes()` report them, and the check
   of step 1 reads them. Risks: open time, measured with `examples/measure.rs` against
   [docs/performance.md](../performance.md); the two readers disagreeing; question 7.
   Needs nothing.
3. **Tracking mode and tracked `replace_text` (D3 to D10).** `Tracking` and
   `set_tracking`; the id counter in `Document`, restored by a journal entry; the main
   part's largest `w:id` recorded while indexing, and the other parts read once on the
   first tracked edit, as `referenced_styles` is read once; `word_tracks_changes()` and
   `requires_tracked_changes()` read from `settings.xml`. The edit splits runs at the
   fragment's ends (shared with `format.rs`), wraps the runs between them in `w:del` with
   `w:t` turned into `w:delText`, and writes the replacement in a run inside `w:ins` after
   it; inside the author's own insertion it takes the untracked path. The core's text
   check holds unchanged, since deleted text is not text. Every other edit is refused while
   tracking until its step. Tests: documents made in Word, opened in Word after the edit by
   the owner; a round trip through LibreOffice; ids above every id of every part; a refused
   batch leaves the counter as it was. Risks: Word's "unreadable content" on any slip of
   the schema (runs are wrapped, never hyperlinks or simple fields: `w:ins` and `w:del`
   hold run content only); id collisions; questions 4 and 6. Needs nothing.
4. **Tracked `format_text`, `set_paragraph_style`, `insert_picture` and `fill_text`.**
   `w:rPrChange` last in `w:rPr` with the old properties; `w:pPrChange` last in `w:pPr`
   with the old `CT_PPrBase` children; the new run of `insert_picture` and `fill_text`
   inside `w:ins`. `fill_text` already writes the mark's properties without their change
   markers and refuses text the mark would hide, so it needs only the wrapper. Risks: the
   schema's order; a run or paragraph that already carries a change, refused. Needs 3.
5. **Listing changes (D1, D14, D21).** `TrackedChange` (id, kind, author, date, address,
   text, its position in the block's text, whether hidden text was left out) and
   `Document::tracked_changes()`, one streaming pass over flagged paragraphs; repeated ids
   reported as such. Risks: time on heavily revised documents, measured with
   `examples/measure.rs`; nested insertions and deletions read as two marks on one run.
   Needs 2.
6. **Resolving changes inside a paragraph (D13, D18, D19, D22).** `Changes` (a block, ids,
   an author, all), `accept_changes`, `reject_changes`, `Edit::accept_changes`,
   `Edit::reject_changes`; the codes `no_such_change`, `ambiguous_change` and
   `unsupported_change`. In the core: the check that the fields open at a paragraph's end
   do not change; the range-balance scan of `delete.rs` reused on a change's content; the
   address of an `Edit` optional for selections by id or author. Run insertions and
   deletions, nested ones too, formatting, paragraph properties, inserted numbering and
   mark changes that join nothing are resolved; everything else is refused. Risks: Word's
   behaviour in nested cases (question 5); `w:rPrChange` without its inner `w:rPr`, which
   LibreOffice once wrote, refused; repeated ids (question 4). Needs 5.
7. **Joining paragraphs, and tracked deletion and insertion of paragraphs (D2, D11, D12,
   D16, D17).** A join in the core: the first paragraph's range left out as a deleted
   block's, the next paragraph edited to start with its content and its starting field
   state, both in one journal, renumbering for batch anchors. Accepting deleted or
   moved-away marks and rejecting inserted ones; tracked `delete_block` of paragraphs;
   tracked `insert_markdown` of paragraphs, with the Markdown writer given an id source and
   the author, refused at the end of a container and for a text that writes a table until
   step 9. Risks: whose properties survive (refused when they differ, question 1); the end
   of a container and the paragraph before a table (question 3); inserted blocks on either
   side of a join. Needs 3 and 6.
8. **Moves (D15).** Range markers between blocks (`w:moveFromRangeStart` and the like at
   the level of the body or a cell) left out as ranges are, found by a streaming scan of
   the main part; both halves resolved as one change. Risks: markers between cells; halves
   in different containers; how Word pairs and resolves the halves (question 2). Needs 7.
9. **Rows and tables.** Tracked `insert_row` (`w:trPr/w:ins`), tracked `delete_block` of
   rows and tables (`w:trPr/w:del`), the tables of tracked `insert_markdown`, and resolving
   row changes by the row ranges of ADR 0012; a table whose last row goes is removed under
   the checks `delete_block` makes. Cell changes stay refused. Risks: the paragraph Word
   needs after a table; what Word writes for a tracked row (question 8). Needs 3 and 6.
10. **Resolving the whole document while saving (D20).** A journal entry holding a
    selection, applied by `splice` paragraph by paragraph; a paragraph edited later is
    parsed through it; the index brought up to date by one streaming pass. Tests: the
    hostile suite accepts and rejects every change of a large revised document under a cap
    of the main part's size. It is the largest change to the core in the plan, resolves
    what steps 7 to 9 resolve and refuses the rest, and can wait until a caller needs it.
    Needs 6.

Later, as needed: edits inside other authors' changes (D9, question 5), tracked insertion
at the end of a container in Word's form (D12, question 3), tracked `replace_picture`, an
explicit edit of `w:trackRevisions` (D8), `w16du:dateUtc` (D5, question 6), and resolving
cell changes (D22).
