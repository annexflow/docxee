# ADR 0010: An empty block is filled after what it holds, and only where Word shows the text

- **Status:** accepted
- **Date:** 2026-12-03

## Context

`replace_text` needs a fragment to find. The blanks of a form and the cells of a table
template have none: an empty paragraph after "Name:", an empty cell next to "Date". A
program that fills templates, the first consumer's agent above all, needs an edit that
writes text where there is none.

Text the index reads as empty is not always an empty place. A paragraph can hold hidden
text, a field, a picture, a content control or a tracked change and still read as no text. A
cell can hold alternate content with a table inside, an imported document (`w:altChunk`) or
custom XML around its paragraphs, none of which the outline shows; it can continue a merge,
so that Word shows the cell above or before it in its place; and its insertion or deletion,
or its row's, can be a tracked change. Text written next to such content, or into such a
cell, is text the caller did not see placed, or text no reader sees.

Where the run goes is a choice too. An empty paragraph often holds marks without text:
bookmarks that name the blank, permission ranges that make it editable in a protected
document, comment ranges, proofing marks, a comment's reference.

## Options considered

For what counts as empty:

1. **The outline's text.** A paragraph or cell whose text is empty is filled. Everything
   above, from hidden text to a merged cell, would be filled too.
2. **The text, and the markup.** A paragraph's tree may hold only what carries no text
   and stays where it is; a cell's own markup only its properties, its blocks and such
   marks; and no cell on the way may continue a merge.

For reading a cell's own markup:

1. **Record it in the index**: whether the cell continues a horizontal merge, whether
   its or its row's properties record a tracked change that a fill refuses, and the first
   of its children that a fill refuses, four bytes for every cell. A cell's entry is its
   blocks and twelve bytes of grid (ADR 0008), forty bytes on a 64-bit target with four
   of them padding, so the four bytes cost no memory there.
2. **Read the cell from its row's bytes** when a fill needs it, streamed in constant
   memory as a deletion reads its block (ADR 0006), from the row's byte range and
   namespace scope that the index records. Every fill then reads the main part up to
   each cell on its address's way, once more than the paragraph it writes. Measured on
   2026-12-03 on the 50,000-paragraph document of
   [docs/performance.md](../performance.md), a batch of 1,000 fills of cells took 4.9 s,
   half of it in these reads.

For a batch of fills:

1. **Each fill streams its paragraphs** out of the main part as every other edit does,
   reading the part up to each of them: the batch above took 2.3 s, growing with the
   number of fills times the size of the part.
2. **Read every paragraph the batch's fills parse in one pass** before the first edit,
   and keep their original XML until the batch ends: the batch above takes 70 to 80 ms.
   What the read-ahead holds grows with the batch, though, up to the whole main part: a
   batch that named 400 paragraphs that read as empty but hold 50 KB of alternate content
   each held 19.2 MiB before its first fill was refused, where one fill alone peaks at
   0.2 MiB.
3. **Read them ahead a window at a time, in document order**: from the first paragraph a
   fill needs and does not have at hand, the planned paragraphs after it and then those
   before it, at most a fixed budget of them, in place of the window before. A batch in
   document order, or in the reverse, reads the part once for each window and holds one
   window at a time. A batch in another order reads a whole window again whenever a fill
   misses it, as far as the farthest planned paragraph that fits: measured on 2026-12-03,
   12,000 fills of blanks at the start of a 40 MiB main part, in a shuffled order and with
   one more blank at the end of the part, took 6.4 s, where the same fills alone took 1.0 s.
4. **Read them ahead a window at a time, in the order of the batch**: the paragraphs of the
   fill that needs one not at hand and of the fills after it in the batch, whole fills, at
   most a fixed budget of them, in place of the window before. A window reads the part up to
   the farthest paragraph it holds, which the fill of that paragraph reads up to alone as
   well, so a batch that applies, in any order, reads no more of the part than its fills
   alone: the shuffled batch above takes 0.22 s.

For a cell that continues a merge:

1. **Fill it.** Word does not show the text.
2. **Fill the cell where the merge starts instead.** The address would name one block and
   the edit write into another, which a caller planning from the outline cannot predict.
3. **Refuse it** with a code of its own, `merged_cell`.

For where the run goes:

1. **First in the paragraph**, before the marks. A bookmark that names the blank would
   name the place before the text, and the run would land between a paragraph's
   properties and the marks a reader expects first.
2. **Last in the paragraph**, after everything it holds. Nothing moves.
3. **Last, except inside a bookmark or permission range that starts and ends in the
   paragraph.** Nothing moves either, and the text lands in the range made for it.

For the run's formatting:

1. **No properties**: the paragraph's style alone. Text typed into a blank formatted bold
   would come out plain.
2. **The paragraph mark's run properties**, as Word formats text typed into an empty
   paragraph.

## Decision

Option 2 for what counts as empty and for the run's formatting; option 1 for reading a
cell; option 3 for merges and for the run's place; option 4 for a batch.

**A paragraph** is empty when its text is empty, hidden text included, and it holds
nothing but its properties as its first child, runs without text (their properties,
empty `w:t` elements, rendered page breaks and comment references), and marks that carry
none: bookmarks, comment ranges, permission ranges and proofing marks. Anything else is
refused with the code a replacement across it would get (ADR 0003): hidden text, a
field, a hyperlink, a content control, a tracked change, inline markup, ruby, alternate
content, and content that is not text, an unknown element included. A paragraph mark
that is a tracked deletion or the source of a move is refused too, since accepting the
change would join the text to the next paragraph; one that is an insertion or the
destination of a move is filled. A paragraph inside a complex field that began before it
is refused (`inside_boundary`): the field's code would hide the text, or Word would write
its result anew.

**A cell** is filled in its first paragraph, and is empty when each of its paragraphs is
and its own children are only its properties (`w:tcPr`, as the first), paragraphs, and
the marks above. Tables and content controls are the outline's to see (`table_block`,
`cuts_content_control`); the rest is recorded by the index. Alternate content is refused
as `cuts_alternate_content`, custom XML as `cuts_markup`, tracked changes and the ends of
moves as `cuts_tracked_change`, and an imported document, cell properties out of their
place or an element docxee does not know as `cuts_inline_content`. The record leaves
paragraphs, tables and content controls to the outline, which knows what the cell holds
after edits deleted or inserted blocks; no edit changes the rest of a cell's markup. A
cell of a table an edit inserted is recorded as the index reads the table's XML. A cell
without a paragraph, where Word expects one at the end of every cell (ADR 0006), is
refused as `malformed_block` rather than given a code of its own: no caller acts on it
differently from other markup out of its place.

**A tracked change on a cell or row** is refused as `cuts_tracked_change`, as a deleted
paragraph mark is, when the cell's properties record its insertion (`w:cellIns`), its
deletion (`w:cellDel`) or a change to its vertical merge (`w:cellMerge`), or its row's
properties (`w:trPr`) record the row's insertion or deletion (`w:ins`, `w:del`). A reviewer
who rejects the insertion or accepts the deletion removes the cell or the row, and the text
with it, and whether Word shows a cell whose merge changed waits on the reviewer; ADR 0003
refuses what a reviewer's decision would remove. Every block inside such a cell or row is
refused too. An inserted paragraph mark is not such a change: rejecting it joins its
paragraph to the next and keeps the text, so a paragraph whose mark is an insertion is
filled. Only the properties as they stand count, read as the grid reads a cell's, not the
earlier ones recorded in `w:tcPrChange` or `w:trPrChange`.

**Properties out of their place** count for no fill, as the grid does not read them (ADR
0008): a `w:tcPr` after the first of a cell's blocks, a second `w:tcPr`, and a `w:trPr`
after the first cell of its row. A fill of a paragraph in such a cell or row is checked as
if they were not there. A fill of the cell itself refuses, as `cuts_inline_content`, a
`w:tcPr` that is not the cell's first child, as it refuses any other markup among the cell's
children, and passes over a `w:trPr` out of its place, which is not among them.

**A merge** is refused (`merged_cell`) when the block to fill is, or lies in, a cell that
continues one: a cell that `GridPlace::continues_above` reports (ADR 0008), or whose
properties, the first `w:tcPr` before its blocks as the grid reads them, have a
`w:hMerge` as a direct child with no value or any value but `restart`. The standard reads
a `w:hMerge` without a value as continuing, and a fill reads an unknown value the same
way rather than guess what Word makes of it. Every cell on the address's way is checked,
so a paragraph or a nested table's cell inside a continuation is refused as well, and the
merge is named before anything else the cell holds.

**The run** goes at the end of the paragraph, after everything it holds. The one
exception is a bookmark or permission range whose start and end are both children of the
paragraph, matched by kind and `w:id`: the run goes right before the first such end, and
so lies inside every range open there. A bookmark that names a blank then names the text,
a cross-reference to it shows the text, and a permitted region of a protected document
covers it. Comment ranges and references do not take the run: a comment made on an empty
paragraph keeps its place before the text and does not come to cover it, unless its range
holds such a bookmark or permission range. A range that starts here and ends in another
paragraph, or ends here, stays as it lies; the run at the end falls inside the first and
outside the second.

**Its properties** are a copy of the paragraph mark's `w:rPr`, without the elements that
record the mark's own revisions (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`,
`w:rPrChange`), which would make the text a change nobody made. The copy keeps the
namespaces declared on the `w:rPr` and takes those of the `w:pPr` around it, with the
prefixes its `mc:Ignorable` names, since under the run the `w:pPr` is no longer an
ancestor. Text the copy, the styles or the document defaults would hide is refused
(`changes_hidden_text`), as ADR 0002 keeps hidden and shown text apart.

A row is refused (`row_block`): it holds several cells, and which to fill is the caller's
choice. A table and a block-level content control are refused as `table_block` and
`cuts_content_control`. A block with text is refused (`block_not_empty`), a page break
alone included, since the index reads it as a line feed: a fill never overwrites or adds
to text.

**Alone**, a fill reads the other paragraphs of a cell in one pass over the main part,
parsing and checking them one at a time, and then the paragraph it writes, as every edit
reads its paragraph.

**A batch** plans, before its first edit, the paragraphs that its fills would parse, found
from the fills' addresses in the base revision, in the order of its fills and each paragraph
once, with the first fill that parses it, leaving out those with hidden text, which a fill
refuses. A fill whose planned paragraphs are not all at hand reads, in one pass over the
main part and in place of the window read before, the original XML of the paragraphs planned
by it and by the fills after it in the batch, whole fills, while they fit in 1 MiB, counting
16 bytes for each paragraph besides its XML: what the window keeps of it, its index and
where its XML ends in one buffer of the window's size. The pass reads the part up to the
farthest paragraph of the window, which that paragraph's fill alone would read up to as
well. A later fill that parses a paragraph again, once its window has passed, reads it
alone. The plan takes eight bytes for each edit of the batch and for each planned
paragraph, and up to twice that for the paragraphs while it is made; it and the window are
dropped when the batch ends. A paragraph that an earlier edit of the batch changed is parsed
as that edit left it; the original XML never takes its place. A fill whose paragraphs take
more than the window, or a read that fails, reads them alone, which reports what it meets;
after a failed read the batch reads nothing more ahead.

## Consequences

- A caller fills a form's blanks by the addresses of the outline, one at a time or in a
  batch with other edits, and the outline reads back the text it wrote.
- Alone, a fill reads the main part at most twice, once for the other paragraphs of its
  cell and once for the paragraph it writes, and reads no bytes of the cell: a fill of a
  paragraph costs what a replacement costs. On the 50,000-paragraph document, a fill
  takes 2.4 ms for a cell of the table in the middle, as long as deleting that table, and
  4.7 ms for a paragraph near the end. A cell of 10,000 empty paragraphs at the end of a
  51 MiB main part fills in 75 ms; reading the part up to each of them took 42 s.
- A batch of fills that applies reads the main part once for each window, whatever the order
  of its fills, and a window reads it no further than one of its fills alone would, so the
  batch reads no more of the part than its fills alone. A paragraph that a later fill parses
  again once its window has passed is read alone, as that fill alone reads it. A batch
  refused part way may have read one window more than its edits alone: for the fills after
  the refused edit, or for a fill whose text is refused before it reads anything. A window
  holds thousands of blanks of a few hundred bytes each: the 1,000 fills above take 70 to
  80 ms, most of it finding each address's block in the outline, which every edit does, and
  16,000 fills of blanks at the end of a 15 MiB main part take 1.1 s in document order, in
  the reverse and shuffled alike, where they took 12 s shuffled with option 3 and take 17 s
  alone. Other edits of a batch still read the main part up to their paragraph, each of
  them.

- A batch holds one window at a time, whatever it names: the batch of 400 fills of
  paragraphs that hold alternate content peaks at 1.1 MiB, against 0.2 MiB for one fill
  alone.
- Every cell's index entry holds four bytes more, which fill its padding on a 64-bit target;
  on a 32-bit one the entry grows by four bytes. Opening a document like Word's takes as
  long as before. Measured on 2026-12-03 with a program outside the repository, a table of
  nothing but cells, 33 to 55 MiB of them, opens up to 4% slower, and 6 to 8% slower when
  every cell has a `w:hMerge`, whose value the index reads as it reads a `w:vMerge`'s. The
  attribute lookup both share no longer looks for a repeated attribute, which the scanner
  has refused already, and finds a prefix in the scanner's cache first, so that a table of
  `w:vMerge` cells opens 2 to 5% faster than before.
- The outline still reports a cell that `w:hMerge` continues as a cell of its own
  (ADR 0008); the index records that property for fills alone. Text already in a
  continuation cell is read, searched and replaced as before; a fill adds none.
- Writing into a paragraph that has text, into a row, into alternate content or into the
  cell where a merge starts on a caller's behalf is left to other edits.
