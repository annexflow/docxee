# ADR 0008: Rows are blocks of the outline, and a cell's place in the grid is read beside its address

- **Status:** accepted; the refusal of rows by `delete_block` is replaced by
  [ADR 0012](0012-rows-inserted-and-deleted.md), and what a fill makes of `w:hMerge` and of
  tracked changes to the table's structure, which this record leaves unmodelled, is in
  [ADR 0010](0010-filling-empty-blocks.md)
- **Date:** 2026-12-03

## Context

[ADR 0006](0006-blocks-deleted-whole.md) refused to delete a cell (`cell_block`) and left
rows and cells to the table edits of the plan. Before rows can be inserted or deleted,
the outline has to say two things it did not.

What a row is. `t1.r2` was a parse error: a row appeared only as the first half of a
cell's step, `r2.c3`. An edit of a row needs an address for it, a batch has to find the
row again after deleting a block before its table, and the edit needs the bytes of the
row's `w:tr` element, the namespaces in scope there and whether a content control or
custom XML wraps it.

Where Word shows a cell. A cell's `c` counts the `w:tc` elements of its row. When the
cell before it spans two grid columns (`w:gridSpan`), `t1.r2.c2` sits in grid column 3,
and a row's `w:gridBefore` shifts every cell of the row. A cell whose `w:vMerge`
continues the cell above it is not shown as a cell of its own: the cell above covers
its row. A program planning edits from the outline, a language model above all, could
put a value in the wrong column, or write into a cell that Word never shows.

## Options considered

For rows:

1. **Rows only in addresses.** `t1.r2` parses and edits accept it, but `blocks()` does
   not list it. A caller would have to make up addresses the outline never shows.
2. **Rows as blocks of the outline**, listed before their cells, with the text of their
   cells. The outline grows by one block per row.

For what a row holds:

1. **A row as a container of cells**, with `t1.r2.c3` as two steps and `t1.r2.p1`
   meaning something. A row holds cells, not blocks: there is no paragraph of a row.
2. **A row that holds nothing of its own.** A row's address ends there, `t1.r2.p1` is a
   parse error, and a cell keeps its one step `r2.c3`.

For a cell's column:

1. **`c` counts grid columns.** A cell that spans two columns would have two addresses, a
   continuation would have the address of the cell above or none, a `w:gridBefore`
   would leave addresses that name nothing, and an address would change meaning with
   properties the caller does not see.
2. **`c` keeps counting `w:tc` elements, and the grid is told beside it.** Every `w:tc`
   has one address, found from the markup alone, and `Block::grid` gives its
   `GridPlace`: the grid column, the column and row spans, and whether the cell continues
   the one above.

For vertical merges:

1. **Resolved when asked**, by walking up from a cell to the top of its merge. A merge of
   n rows costs the square of n over the outline, and the original bytes would be read
   again.
2. **Read while indexing.** Each open table keeps the cells of the row above, each with
   the cell at the top of the merge it belongs to. A continuation adds one row to that
   cell. Every cell costs one step, and a cursor over the row above only moves forward.

## Decision

Option 2 for each.

**Rows.** `t1.r2` is the second row of `t1` and the last step of its address. The
outline lists a table, then each row followed by its cells and their blocks. A row's
text and hidden text are those of its cells, as a cell's are those of its paragraphs.
Edits that change the text or paragraphs of a block, such as `replace_text`,
`format_text`, `set_paragraph_style` and the picture edits, take a row's paragraphs as
they take a cell's; a row that holds a table is refused by `set_paragraph_style` as a
cell that holds one is (`table_block`). Edits that take or add whole blocks,
`delete_block` and `insert_markdown`, refuse a row (`row_block`) as they refuse a cell,
until edits of rows exist. In a batch, a row's address is anchored on its table and the
row's step, as a cell's is.

The index records each row's byte range, the scope its `w:tr` sits in and whether a
row-level content control or custom XML element holds it, which an edit of the row alone
would cut. A row of an inserted table has an empty range, as the table does.

**The grid.** The streaming pass reads the first `w:trPr` of a row, before its cells, for
`w:gridBefore`, and the first `w:tcPr` of a cell, before its blocks, for `w:gridSpan` and
`w:vMerge`; only direct children count, so the old values in a `w:tcPrChange` are not
read. Values are read by namespace, as every other attribute the index reads, so strict
documents are read the same way. A cell starts at the grid column after the row's
`w:gridBefore` and the spans of the cells before it.

A value that is not a decimal number, a span of zero and a `w:vMerge` value other than
`restart` or `continue` count as absent. A number too large for 32 bits counts as the
largest, and columns add up without overflowing, so no value panics or allocates. Each
cell takes twelve bytes for its column, its span and its row span, a row span of zero
marking a continuation.

**Continuations.** A cell whose `w:vMerge` has no value or `continue` joins the cell of
the row right above that starts at the same grid column. The standard ignores a
continuation when that cell neither starts nor continues a merge; Word interprets it
anyway ([MS-OI29500] 2.1.547), and docxee follows Word: it joins the cell above
whatever that cell's `w:vMerge`. A continuation with no cell starting at its column in
the row above, as in the first row, after a `w:gridBefore` or under a wider cell, is a
cell of its own, which the cells below may continue. This follows Microsoft's note; no
check has opened such a file in Word, and Cocoa's reader ignores vertical merges
altogether.

**What is not modelled.**

- `w:hMerge`, the horizontal merge of older documents: a cell it merges is reported as a
  cell of its own.
- `w:tblGrid` and `w:gridAfter`: the widths of the columns, and whether the grid has as
  many columns as the cells claim, are not read. A span past the grid is reported as
  written.
- A continuation is matched by the grid column it starts at, not by its span.
- Tracked changes to the table's structure (`w:cellIns`, `w:cellDel`, `w:cellMerge`, a
  row's `w:ins` and `w:del`): rows and cells are read as the markup has them.

## Consequences

- A program reading the outline sees every row and where every cell sits, and can leave
  continuations alone.
- The outline has a block more per row: walking the outline of the 50,000-paragraph
  document of [docs/performance.md](../performance.md) takes 3.5 ms instead of 3. Rows
  and cells keep no room to grow once read, which more than pays for what they record:
  the index of that document holds 11.1 MiB instead of 11.6.
- Edits of rows find a row's bytes, scope and wrapper in the index; a row inside a
  content control or custom XML can be refused without reading the part.
- A caller that needs a cell's column asks for its place in the grid; its address does
  not say.
- The text of a cell that continues a vertical merge is still read, searched and edited
  like any other text, although Word does not show it. Whether to treat it as hidden
  text, as [ADR 0002](0002-hidden-text.md) treats text that Word hides, is an open
  decision for a later change; `GridPlace::continues_above` lets a caller leave it alone
  until then.

[MS-OI29500]: https://learn.microsoft.com/en-us/openspecs/office_standards/ms-oi29500/70e3977f-3686-456a-896f-b98b9a3be08e
