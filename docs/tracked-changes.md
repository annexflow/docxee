# Tracked changes in WordprocessingML

This is the markup of tracked changes in a DOCX file: the attributes and elements Word
writes, what accepting and rejecting each kind does, where Word departs from the standard,
and the questions that only a document made in Word can answer.
[ADR 0015](adr/0015-tracked-changes.md) decides how docxee reads, records and resolves
this markup; the pull requests that carry it out work from this page, and record here the
answers that documents made in Word bring.

Section numbers are those of ISO/IEC 29500-1, and of ECMA-376 Part 1 since its second
edition, as MS-OI29500 cites them [S1]. The first edition of ECMA-376 numbered them
2.13.5.x and in a different order, which older documentation uses [S8]. Every claim names
its source; a claim that no source confirms names the
[question](#questions-for-documents-made-in-word) that settles it.

## Attributes every change carries

- `w:id` (`ST_DecimalNumber`, required through `CT_Markup`): "a unique identifier for an
  annotation within a WordprocessingML document" [S6]. The prose leaves further
  restrictions to each element [S7]. Word does not allow `-1` [S4]. An id shared by a move
  element and a deletion made Word report unreadable content, and renumbering fixed it
  [S10]. Whether Word renumbers ids on save, what it does with other repeated ids and how
  large an id it accepts, no source says; question 4 records why docxee does not depend
  on it.
- `w:author` (`ST_String`): required by the schema, while the prose says what an omitted
  author means; Word follows the schema and requires it [S2], [S6]. Word limits a
  comment's author to 255 characters [S1]; whether revisions have the same limit no
  source says, and question 6 records why docxee does not depend on it.
- `w:date` (`ST_DateTime`, optional) [S6]. For comments, Word stores the user's local time
  with a trailing `Z` and reads it back as local time [S1]. Word 365 writes revisions the
  same way and adds `w16du:dateUtc` with the UTC time: `w:date="2025-05-05T19:32:00Z"
  w16du:dateUtc="2025-05-05T16:32:00Z"` [S11]. What Word shows for a date without
  `w16du:dateUtc` no source says; question 6 records why docxee writes none.
- Move containers carry `w:name`, which pairs a source with its destination; starts and
  ends pair by `w:id`. A container without its partner, and a `w:moveTo` outside a
  destination container that has a source, make a document non-conformant [S7]. How Word
  names and resolves the two halves is question 2.

## Elements, and what accepting and rejecting them does

Accepting and rejecting follow Eric White's article and Open-XML-PowerTools [S8], [S9];
PowerTools rejects a change by inverting it and then accepting.

| Element (§) | Where | Meaning | Accept | Reject |
|---|---|---|---|---|
| `ins` run content (17.13.5.18) | around runs, inside a paragraph, hyperlink or field | inline content inserted | unwrap | remove with content |
| `del` run content (17.13.5.14) | around runs | inline content deleted; text in `w:delText` (17.3.3.7), field code in `w:delInstrText` (17.16.13) | remove with content | unwrap; `w:delText` to `w:t`, `w:delInstrText` to `w:instrText` |
| `moveFrom` run content (17.13.5.22) | around runs, inside a `moveFromRange` | source of moved content | remove with content | unwrap |
| `moveTo` run content (17.13.5.25) | around runs, inside a `moveToRange` | destination of moved content | unwrap | remove with content |
| `moveFromRangeStart`/`End` (17.13.5.24/.23) | anywhere a range marker may sit, between blocks too | the source container | remove; content wholly inside goes | becomes a destination container, then accept |
| `moveToRangeStart`/`End` (17.13.5.28/.27) | the same | the destination container | remove | becomes a source container, then accept |
| `ins` paragraph (17.13.5.20) | `w:pPr/w:rPr` | the paragraph mark was inserted (Word; the standard's prose says "deleted") [S3] | remove the marker | join the paragraph with the next |
| `del` paragraph (17.13.5.15) | `w:pPr/w:rPr` | the paragraph mark was deleted: its content joins the next paragraph | join with the next; a run of such paragraphs joins into the paragraph after the last [S8] | remove the marker |
| `moveFrom` paragraph (17.13.5.21) | `w:pPr/w:rPr` | the mark moved away | as a deleted mark [S8] | remove the marker |
| `moveTo` paragraph (17.13.5.26) | `w:pPr/w:rPr` | the mark moved here; says nothing of the content [S7] | remove the marker | join with the next |
| `rPrChange` run (17.13.5.31) | last in `w:rPr` | holds the complete run properties before the change [S7] | remove | replace the properties with the held ones |
| `rPrChange` mark (17.13.5.30) | last in `w:pPr/w:rPr` | the same, for the mark | remove | replace |
| `pPrChange` (17.13.5.29) | last in `w:pPr` | holds the complete paragraph properties before the change, without the mark's run properties and section [S7] | remove | replace, keeping `w:rPr` and `w:sectPr` |
| `sectPrChange` (17.13.5.32) | in `w:sectPr` | previous section properties | remove | replace |
| `tblPrChange`, `tblPrExChange`, `trPrChange`, `tcPrChange`, `tblGridChange` (17.13.5.34/.35/.37/.36/.33) | in the table's, row's, cell's properties and grid | previous properties | remove | replace |
| `ins` numbering (17.13.5.19) | in `w:numPr` | numbering was added | remove the marker | remove `w:numPr` [S9] |
| `numberingChange` (29500-4 §14.6.1.1/.2, transitional only) | in `w:numPr`, fields | previous numbering | remove | restore |
| `ins` row (17.13.5.17) | `w:trPr` | the row was inserted | remove the marker | remove the row |
| `del` row (17.13.5.12) | `w:trPr` | the row was deleted; Word also deletes its content and marks [S8] | remove the row | remove the marker |
| `cellIns` (17.13.5.2), `cellDel` (17.13.5.1), `cellMerge` (17.13.5.3) | `w:tcPr` | a cell inserted, deleted, or its vertical merge changed | `cellDel`: remove the cell, widen the cell before by its span; `cellMerge` to `w:vMerge` [S8] | inverse |
| `customXmlInsRange*`, `customXmlDelRange*`, `customXmlMoveFrom/ToRange*` (17.13.5.4–.11) | around custom XML | custom XML markup inserted, deleted or moved | remove the markers; a deleted element is unwrapped [S8] | inverse |
| `del`/`ins` math control character (17.13.5.13/.16) | `m:ctrlPr` | a math structure deleted or inserted | `del`: remove the `m:f` [S8] | inverse |

What a writer relies on in the schema: `w:ins` and `w:del` hold run content
(`CT_RunTrackChange`: runs, inline custom XML, smart tags, content controls, `w:dir`,
`w:bdo`, range markers, nested changes and math) [S6], so a change inside a hyperlink or a
simple field wraps the runs inside it, never the hyperlink. In `w:pPr/w:rPr` the mark's
change markers come first and `w:rPrChange` last. In `w:trPr`, `w:ins` and `w:del` come
before `w:trPrChange` in the transitional schema; that order was not checked against the
published schema, and what Word writes is question 8.

## Nested changes

- Word does not support an insertion nested in an insertion [S2].
- A deletion of another author's insertion is written `w:ins/w:del/w:r/w:delText`: the
  LibreOffice project changed its export to that form to match Word [S12]. In Word's user
  interface, deleting one's own insertion removes the text with no mark. What Word writes
  when one author deletes from or inserts into another's insertion is question 5.
- The meaning does not depend on the nesting order: such a run is inserted by one author
  and deleted by another. Accepting the insertion leaves a deletion; accepting the deletion
  removes the run, insertion and all; rejecting the insertion removes the run; rejecting
  the deletion leaves an insertion. With every change accepted, and with every change
  rejected, the run is absent.

## Where Word departs from the standard

- `w:pPr/w:rPr/w:ins` means an inserted mark in Word; the standard's prose says deleted
  [S3].
- The author is required [S2].
- Dates are local time with a `Z` [S1], [S11].
- Word does not support revisions in comments; the full list of revision elements is in
  the same note [S1].
- Word does not open a file with a run outside a paragraph [S5], so a body-level `w:ins`
  that holds runs is never a file Word wrote. A `w:p` inside a body-level `w:ins`, as one
  2009 example shows [S8], is not schema-valid, but Word for the web opens it and shows
  the paragraph as inserted (question 7). docxee refuses it, and any block, row or cell
  inside a change between blocks, rows or cells, with `block_inside_change`.

## Settings and other parts

- `w:trackRevisions` in `settings.xml` (17.15.1.89 in the first edition of 29500) tells an
  application to track revisions [S6]; `w:doNotTrackMoves`, `w:doNotTrackFormatting` and
  `w:documentProtection w:edit="trackedChanges"` qualify it.
- `w:rsids`, `w:rsidRoot` and `w:rsid` (17.15.1.70–.72) list editing sessions; runs carry
  `w:rsidR`, `w:rsidRPr` and `w:rsidDel`. All are optional.
- With moves not tracked, Word records a move as a deletion and an insertion [S13].
- Changes can sit in headers, footers, notes and the styles part; PowerTools resolves all
  of them [S9].

## LibreOffice

From its bug tracker, which refused automated reads, so these come from search results and
were not opened: DOCX `moveFrom` and `moveTo` are imported since 6.1.1 (tdf#104797,
completed by tdf#123460) [S12]; tracked character formatting can be rejected since 6.4
(tdf#126206); it once wrote `w:rPrChange` without its inner `w:rPr` (tdf#124884); tracked
table and row deletions are exported to DOCX since tdf#79069. Rejecting paragraph
formatting over several paragraphs still differed from Word in tdf#126516.

## Questions for documents made in Word

No source settles these, and the decisions that depend on them wait for a document made in
Word. Decisions (D1 to D23) and steps are those of [ADR 0015](adr/0015-tracked-changes.md).
Each document goes into `tests/fixtures/` before the pull request that relies on it lands,
and `tests/fixtures/README.md` records how it was made: the version of Word and the system
it ran on, whether moves and formatting were tracked (Track Changes Options), and the steps
below. A document saved after each step shows the markup Word writes; a copy
saved after accepting or rejecting shows what resolving does. Some questions need a file
edited by hand outside Word and then opened in Word; the steps say so.

Questions 4 and 6 are settled without such a document: docxee's choice there yields a file
Word reads whatever the answer, and the answer could only widen what docxee accepts. Their
steps stay for the day docxee needs more.

### 1. Whose paragraph properties a join keeps

Eric White's article and PowerTools' code keep the following paragraph's properties,
PowerTools' own comment and its test `RP052` the first paragraph's, and the comment notes
that the answer may differ between accepting and rejecting [S8], [S9]. Until this is
answered, docxee refuses a join of two paragraphs with different properties (D16,
step 7).

In Word:

1. In a new document, write two paragraphs: the first in `Heading 1`, the second in
   `Normal`, centred. Save.
2. Turn Track Changes on, put the cursor at the end of the first paragraph and press
   Delete, so that its mark is deleted. Save.
3. Accept all changes and save a copy. Reopen the file of step 2, reject all changes and
   save a copy.
4. Reopen the file of step 1. With Track Changes on, press Enter in the middle of the
   second paragraph and give the new paragraph `Heading 2`. Save, then reject all changes
   and save a copy.

The `w:pPr` of the joined paragraph in the copies of steps 3 and 4 answers it for an
accepted deletion and for a rejected insertion.

### 2. How Word pairs the halves of a move, and whether it resolves them together

A move container without its partner makes a document non-conformant [S7], but no source
says how Word names the halves or whether resolving one resolves the other. docxee resolves
both halves as one change and refuses a half without its partner (D15, step 8).

In Word, with Track Changes on and moves tracked:

1. Select a whole paragraph, mark included, and drag it two paragraphs down, or cut it and
   paste it there, so that Word records a move. Move another paragraph the same way. Save.
2. In a copy, right-click the moved-away text of the first move and accept only that
   change. Save.
3. In another copy, reject only the moved-away text of the first move. Save.

The `w:name` of the range markers in step 1 shows how Word pairs halves, and the copies of
steps 2 and 3 whether resolving one half resolved the other.

### 3. A changed mark at the end of a container, and before a table

PowerTools removes a paragraph whose deleted mark precedes a table when nothing else is
left of it [S9]; no source says what Word writes or resolves at the end of a container.
docxee refuses a tracked insertion after the last block of a container until it can write
Word's form (D12), and joins a paragraph only with the next paragraph of its container
(D17, step 7).

In Word, with Track Changes on:

1. At the end of the last paragraph of a document, press Enter and type a paragraph. Save.
   Do the same in the last paragraph of a table cell, and save. Each file shows which mark
   Word records as inserted and where it records the new paragraph's properties.
2. Reject all changes in a copy of each file of step 1, and save.
3. Select a whole paragraph that lies right before a table, its mark included, and delete
   it. Save, then accept all changes and save a copy.
4. Put the cursor at the end of a paragraph that has text and lies right before a table,
   and press Delete. Save whatever Word does, then accept all changes and save a copy.

### 4. Revision ids: renumbering, repeated ids and the largest id (settled)

Word does not allow `-1` [S4], and an id shared by a move and a deletion made Word report
unreadable content [S10]. No source says whether Word renumbers ids on save, what it does
with other repeated ids, or how large an id it accepts. docxee gives a new change an id
above every id of the document and refuses one past `i32::MAX`, as it refuses a drawing
id (D6); it refuses a selection by an id the document repeats (D14, steps 3 and 6).

Settled on 2026-12-04 without a document made in Word, since no answer makes these choices
write a file Word refuses:

- The ids docxee writes are new, unique and counted up from the largest of the document,
  as writers count them, so they stay small unless the document already holds an id near
  `i32::MAX`. If Word accepts larger ids, docxee refuses only such a document; if it does
  not, docxee is right to.
- A change is named by its `w:id`, which docxee's own edits keep (D14). If Word renumbers
  ids on save, the file Word saved is a new document, whose changes a caller lists after
  opening it, as every listing is of the document as opened.
- A repeated id refuses a selection by id, so docxee never guesses which change Word
  would mean.

The steps below would let docxee accept more: ids past `i32::MAX`, or a selection by a
repeated id.

In Word:

1. Open a document with several tracked changes made in Word, make one more tracked edit
   and save. Compare the `w:id` values before and after.
2. Open copies of that document whose `word/document.xml` was edited by hand outside Word:
   one in which two insertions share a `w:id`, and one each in which a change's `w:id` is
   2147483647, 2147483648, 4294967295 and 4294967296. For each, record whether Word opens
   it or reports unreadable content, and save it to see the ids Word writes.

### 5. Deleting from and inserting into another author's insertion

LibreOffice writes `w:ins/w:del` to match Word [S12], but no document made in Word
confirmed the order here, nor how Word inserts inside another author's insertion. docxee
refuses a tracked edit that touches another author's change and leaves Word's behaviour
for later (D9); resolving reads nested changes as two marks on one run (step 6).

In Word:

1. Set the user name (File, Options, General) to `Author A`, turn Track Changes on, type a
   sentence into an existing paragraph, and save.
2. Set the user name to `Author B`. Delete one word of the sentence A typed, and type a
   word in the middle of it. Save.
3. Select text that starts inside A's sentence and ends in text that is not tracked, and
   delete it. Save.

### 6. The longest author, and the time Word shows without `w16du:dateUtc` (settled)

Word limits a comment's author to 255 characters [S1]; whether revisions share the limit
no source says. docxee checks an author for at most 255 characters and writes `w:date`
alone, as given, with a trailing `Z` (D5, step 3).

Settled on 2026-12-04 without a document made in Word:

- Word records comments and revisions under the same user name, so a limit for revisions
  below the 255 characters of comments is unlikely. If revisions allow more, docxee
  refuses only a longer author.
- Every revision Word wrote before it added `w16du:dateUtc` has none, and its `w:date` is
  the local time with a `Z` [S1], [S11]. docxee writes the date the same way, as given.
  Word for the web does not show it as given: it reads it as UTC (see the answer below),
  so a caller whose readers use Word for the web passes the time in UTC. Adding
  `w16du:dateUtc` (D5) stays possible if a caller needs both.

The steps below would confirm the time Word shows and whether a longer author survives a
save; neither answer changes what docxee writes.

In Word, open copies of a document with a tracked insertion whose `word/document.xml` was
edited by hand outside Word: one whose `w:author` is 255 characters long, one 256, and one
whose change has `w:date="2026-12-01T10:00:00Z"` and no `w16du:dateUtc`. For each, record
whether Word opens it, the author it shows and keeps on save, and the time the Reviewing
Pane shows for the change, with the time zone of the machine.

Answered in part on 2026-12-09 in Word for the web, in a browser on a machine at UTC+3,
with files docxee wrote: a replacement recorded with `w:date="2026-12-09T12:00:00Z"` and
no `w16du:dateUtc` showed as made at 15:00, so Word for the web reads `w:date` as UTC and
shows it in the time zone of the browser. In the same session a comment with
`w:date="2026-12-01T10:00:00Z"` showed at 2:00, eight hours earlier; which time zone Word
for the web takes for comments is not known. Word for desktop, and the longest author,
are not checked.

### 7. A paragraph inside a body-level insertion (answered)

A `w:p` inside a body-level `w:ins` is not schema-valid. If Word opens it, docxee refuses
the document, since the two would read different text (rule 10 of `AGENTS.md`, step 2).

Answered on 2026-12-09 in Word for the web: it opens such a document without a warning
and shows the paragraph as inserted by `Test`. docxee therefore refuses, when it opens a
document or extracts its text, a paragraph, table, content control, row or cell inside a
`w:ins`, `w:del`, `w:moveFrom` or `w:moveTo` between blocks, rows or cells, with the code
`block_inside_change`. The deletions and moves were not opened in Word: they are refused
because docxee could not read them as Word does either way.

In Word, open a copy of a document whose `word/document.xml` was edited by hand outside
Word so that one whole paragraph of the body is wrapped in
`<w:ins w:id="90" w:author="Test">`. Record whether Word opens it or reports unreadable
content, whether it shows the paragraph, and whether it shows it as inserted.

### 8. What Word writes for a tracked row

In the transitional schema `w:ins` and `w:del` come before `w:trPrChange` in `w:trPr`, and
Word deletes a deleted row's content and marks with it [S8]; no source says whether Word
marks the paragraph marks of an inserted row's cells too. docxee writes a tracked row as an
insertion or a deletion of `w:trPr` (step 9).

In Word, with Track Changes and formatting tracked:

1. Insert a row into a table, and change the height of another row. Save.
2. Delete a third row. Save.

## Sources

- [S1] MS-OI29500 2.1.313, Part 1 §17.13.4.2 comment: revisions not supported in comments
  (with the full list of revision elements and their sections), author at most 255
  characters, dates in local time.
  https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/2f42e7a6-a014-4392-8461-53a493241d28
- [S2] MS-OI29500, Part 1 §17.13.5.18 ins (Inserted Run Content): no nested insertions;
  author required.
  https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/960dd701-8036-4eed-b52a-774caf7075d2
- [S3] MS-OI29500 2.1.336, Part 1 §17.13.5.20 ins (Inserted Paragraph).
  https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/1d66ba8a-1eeb-4cff-ab8a-eaa79113cc89
- [S4] MS-OI29500, Part 1 §17.13.5.1 cellDel: `w:id` may not be `-1`.
  https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/cf861d38-9d02-4d8e-8fe7-450a01f33d40
- [S5] MS-OI29500, Part 1 §17.3.2.25 r: Word does not open runs outside a paragraph.
  https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/f2e9836a-5ffa-4c5d-8742-0c7a0637b277
- [S6] ECMA-376 first edition, element reference as published by docx4java: `ins`
  (Inserted Run Content, `CT_RunTrackChange`), `del` (Deleted Table Row, with `author`
  required and `date` optional in the schema), `trackRevisions`.
  https://webapp.docx4java.org/OnlineDemo/ecma376/WordML/ins_5.html,
  https://webapp.docx4java.org/OnlineDemo/ecma376/WordML/del_3.html,
  https://webapp.docx4java.org/OnlineDemo/ecma376/WordML/trackRevisions.html
- [S7] ECMA-376 Part 1 §17.13 text (a mirror with a Chinese translation): the revisions
  introduction, the subsections 17.13.5.1–.37, move containers paired by name, property
  changes holding the previous properties.
  https://hellowac.github.io/ecma-376-zh-cn/ecma-part1/chapter17/13annotations
- [S8] Eric White, "Accepting Revisions in Open XML Word-Processing Documents", MSDN,
  December 2009.
  https://learn.microsoft.com/en-us/previous-versions/office/developer/office-2007/ee836138(v=office.12)
- [S9] Open-XML-PowerTools, `RevisionProcessor.cs` (branch `vNext`): reject by reversing
  then accepting; notes on each element; the open question on joined paragraphs'
  properties.
  https://github.com/OfficeDev/Open-Xml-PowerTools/blob/vNext/OpenXmlPowerTools/RevisionProcessor.cs
- [S10] Docxodus issue #96 and pull request #98: Word's "unreadable content" from revision
  ids shared by move and deletion elements.
  https://github.com/JSv4/Docxodus/issues/96, https://github.com/JSv4/Docxodus/pull/98
- [S11] Aspose forum, "Aspose.Words revisions date": a Word-written `w:ins` with a local
  `w:date` and `w16du:dateUtc`.
  https://forum.aspose.com/t/aspose-words-revisions-date/312302
- [S12] LibreOffice bug tracker: tdf#104797, tdf#123460, tdf#126206, tdf#124884,
  tdf#126516, tdf#79069, and the commit "DOCX track changes: export w:del in w:ins".
  https://bugs.documentfoundation.org/show_bug.cgi?id=104797 (and the same address with
  each other number)
- [S13] Word VBA reference, `Document.TrackMoves`.
  https://learn.microsoft.com/en-us/office/vba/api/word.document.trackmoves
