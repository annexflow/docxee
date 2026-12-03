# ADR 0009: Text is extracted in its own streaming pass, tables as Markdown rows

- **Status:** accepted
- **Date:** 2026-12-03

## Context

The first consumer extracts the text of every document a user uploads, to index it for
search and to hand it to a language model. Its own extractor reads every element named
`t` in the main part, which it finds by its usual name and decompresses without a limit:
hidden text, the text of a moved-away run and the text of shapes come out with what Word
shows, and a table comes out as one line per cell paragraph, so a model can no longer
tell which value sits in which column.

Extraction runs on every upload, most of which are never edited. It asks for three
things. The text is the text `Document::text` reads, so that what is indexed is what an
edit later finds and what a person sees ([ADR 0002](0002-hidden-text.md)). A table keeps
its rows and columns. And the cost does not grow with the document beyond the text
itself: an upload is untrusted, and a server extracts many at once.

`Document::open` already reads the main part in one streaming pass, but it keeps what
editing needs: the archive it was given, and an index with every paragraph's text, byte
range and namespace scope. On a 50,000-paragraph document that is 11.1 MiB held besides
the archive, before a line of text is written.

## Options considered

For the pass:

1. **`Document::open` and then `text()`.** Exact by construction, but it holds the
   archive and the index, then builds the whole text as a string, and it reads tables as
   lines like any other paragraphs.
2. **A writer inside the index builder**, so that one pass either indexes or writes text.
   Every step of the builder would branch on the mode, and the editing core, which every
   edit relies on, would carry code that only extraction uses.
3. **A pass of its own that shares the index's rules.** The pass walks the main part as
   the index does, using the same classification of elements into blocks and the same
   paragraph reader, which decides hidden text, field codes and deleted text. It keeps
   no ranges, scopes or outline, and writes each paragraph as soon as it is read.

For tables:

1. **One line per cell paragraph**, as `text()` reads them. The structure is lost.
2. **Tab-separated rows.** A tab or line feed inside a cell is ambiguous, and nothing
   marks the header.
3. **Markdown rows**, `| a | b |`, with a delimiter row after the first. Language models
   and Markdown readers both read them, and a cell's line breaks and pipes have escapes.

For the content of a row:

1. **Hold a row, then write it.** The pass could look at the whole row before writing,
   but a row of a hundred thousand cells would be held.
2. **Write cell by cell.** What places a cell on the grid is in properties that come
   before what they place: a row's first `w:trPr` before its first cell, and a cell's
   first `w:tcPr` before its first block, which is where the index reads them
   ([ADR 0008](0008-table-structure.md)). The pass reads them where they stand and writes
   the cell as it reads it.

For a table nested in a cell:

1. **Write it after the table around it.** The cell loses what it holds.
2. **Write its cells as lines of the cell around it.** The nested structure is lost.
3. **Write its rows as lines of the cell around it, its cells separated by `\|`.**

## Decision

Option 3 for the pass, Markdown rows written cell by cell, and nested tables written into
their cell.

`extract_text(archive, limits, out)` borrows the archive bytes and writes to any
`io::Write`; `extract_text_to_string` appends to a `String`. The package is checked by
the code `Document::open` uses: the archive directory is read by one function for both,
and an `Archive` view lets the pass read the borrowed bytes without copying them into a
`Package`. The main part is found through the same relationships, its styles read for
what they hide, and its length and checksum checked at its end. A document that opening
refuses is refused with the same `OpenError`; a failing writer is `ExtractError::Write`,
code `text_unwritable`.

A paragraph outside tables is a line, as `text()` reads it, and lines are separated by a
line feed, so a document without tables reads byte for byte as `text()`. A block-level
content control's paragraphs are lines too, and the rows and cells inside one count as
rows and cells.

A table is written with a blank line before and after it. A cell's paragraphs are joined
with `<br>`, a line feed, a carriage return or the two together in them is written
`<br>`, `|` is written `\|`, and a backslash right before either or at the end of the
text is doubled, so that a reader taking `\\` for an escaped backslash does not read the
`|` after it as the end of the cell.

Cells stay in their grid columns, read as the table structure of
[ADR 0008](0008-table-structure.md) reads them: a row starts after its `w:gridBefore`,
and each cell takes the columns of its `w:gridSpan`. The pass reads rows with the
index's own `RowReader`, so the same properties count, a row's first `w:trPr` before its
first cell and a cell's first `w:tcPr` before its first block, whatever else stands before
them, such as alternate content or a bookmark; their values are read by the same rules, and
every cell starts at the grid column `Block::grid` gives it. An empty cell is written for a
column that no cell fills only where it keeps a later cell in its column: the row's
`w:gridBefore` before its first cell, and the columns past the first that a cell spans
before the next cell. The end of a row is not padded, since Markdown readers pad a short
row themselves, but they drop the cells of a row wider than the first. So the first row
is as wide as the table's `w:tblGrid`, which comes before the rows; without one, as wide
as the row with the columns its last cell spans and its `w:gridAfter`, the widest the
pass can know without holding a row. A row writes at most 63 empty cells and a grid
counts at most 63 columns, the widest table Word makes; without the cap, a few bytes of
markup would write a row of any length. A property element anywhere else in a cell or
row is not read, nor one inside alternate content, by the pass or by the index.

A cell whose `w:vMerge` continues a merge is covered by the cell of the row right above
that starts at the same grid column, whatever that cell's own `w:vMerge`, as Word reads
it ([MS-OI29500] 2.1.547). It is written empty, and its text, which Word does not show,
is left out and counted as hidden text. One with no cell starting at its column above,
in the first row, after a skipped column or under a wider cell, is a cell of its own, as
`Block::grid` tells. A row remembers where the cells of the row above start for the
first 128 grid columns, two words of memory, where the index holds the row above whole;
past them, a continuation is taken to be covered, so that text is never shown for want
of memory. That is the one place where the pass and `Block::grid` can differ, and only
in a table wider than Word makes.

## Consequences

- Extracting holds the archive directory, the read buffers, the decompressor, the
  paragraph being read and a few words for each open table: on the 50,000-paragraph
  document 0.1 MiB besides the text, against 14.3 MiB for opening. It takes as long as
  opening, about 100 ms there, as both are dominated by scanning the XML. What it holds
  does not grow with the length of the document. It grows, as opening's does, with the
  styles that say something about hiding, not with how many styles there are. While the
  styles part is read, it holds the ids of the styles that set `w:vanish` or name a base
  and of the bases they name, about twenty bytes each besides their length and up to
  twice that as their tables grow, so that a million styles that each name the next as
  their base need 29 MiB. For the whole pass it holds each style whose answer differs
  from what an id naming no style gets, about seventeen bytes besides its id, so that a
  million that each hide keep 23 MiB. A style that sets nothing and names no base costs
  nothing, unless the default style of its kind sets something: then every such style of
  that kind answers otherwise and is held for the whole pass, and the styles part is
  read a second time, up to the last of them, so that a million of them under a default
  style that hides need 25 MiB and keep 23 MiB. Two million that set nothing under no
  such default need 0.1 MiB, where keeping every style needed 409 MiB. It grows with the
  relationships part of the main part, which is read whole; with the largest XML event
  of the main part, about twice its size, as the scanner reads each event whole; with
  the longest paragraph, whose text it holds besides; with the depth of nesting, which
  the limits bound; and with the complex fields open at once, a byte each. This decision
  caps none of them: they cost extraction what they cost opening.
  The values of grid properties are read where the scanner holds them, not copied, so a
  long one costs what any long attribute costs. The measurements are in
  [docs/performance.md](../performance.md).
- The text is at most seven times as long as the main part. Each byte written is paid
  for by the markup behind it, counted in the default namespace, where markup is
  shortest: a character of text writes at most four bytes, `<br>` for a line feed; a
  `<tc/>` of five bytes writes a cell of at most six, its separator and its column of
  the delimiter row; a `<tr/>` or `<p/>` of four or five writes a line break or an empty
  cell. Empty cells are the rest: a row writes at most 63, each two bytes, ` |`, and
  four more, `---|`, in the delimiter row of a first row, or four bytes, ` \| `, in a
  table nested in a cell. Asking for them takes a `w:gridBefore`, `w:gridSpan` or
  `w:gridAfter` in a row's or cell's properties, or ten bytes a column of `w:tblGrid`.
  The most a byte of markup writes is a table of one row whose only content is a
  `w:gridAfter` of 63: 56 bytes of markup write a first row and a delimiter row of 63
  cells each, 64 pipes to a line, 383 bytes with the blank line, 6.8 times as many.
  Nested rows that each skip 63 columns before a cell write 5.0 times their markup, as
  a nested table writes no delimiter row. The hostile suite extracts each shortest form
  under a writer that refuses more than seven times its markup.
- The pass and the index walk the main part with separate loops. They share the
  classification, the paragraph reader and the row reader, and a change to what the
  index reads as a block, a row or a cell is made in both. A test builds the text the
  pass must write from the opened document, each line from `text()` and each cell at
  the grid column of `Block::grid` with the text of `Block::text`, and holds the
  extracted text to it for every fixture, every corpus document and a few hundred
  generated ones, whose tables put properties where the schema does and does not, and
  the same documents with bytes broken, which both refuse with the same code.
- When an error is returned, the writer may already hold the beginning of the text: a
  part that decompresses to another size than declared, or with another checksum, is
  refused only at its end. A caller discards the text on error;
  `extract_text_to_string` does that itself.
- A table without `w:tblGrid` whose first row is narrower than a later one loses the later
  row's last cells in a Markdown renderer; read as text, they are all there. Word writes
  a grid for every table.
- The text of a cell that continues a vertical merge is left out and flagged, though
  `text()` reads it. The legacy `w:hMerge` is not read: a cell it merges is a cell of its
  own.
- A cell ending with an empty paragraph, such as the one Word puts after a nested table,
  ends with `<br>`. The separator between the cells of a nested table reads like an
  escaped `|` with spaces around it in a cell's text.
- Only the text of cells is escaped. A paragraph outside tables is written as `text()`
  reads it, so a line that looks like Markdown, `# Heading` or `| a |`, stays as written;
  a caller that renders the text as Markdown treats it as untrusted.

[MS-OI29500]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/70e3977f-3686-456a-896f-b98b9a3be08e
