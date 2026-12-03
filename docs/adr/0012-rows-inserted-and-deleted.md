# ADR 0012: A new row copies the row next to it with empty cells, and a row goes whole, keeping the table's merges

- **Status:** accepted
- **Date:** 2026-12-03

## Context

The commonest change to a table is a line added or taken out: an item of an invoice, a
party of a contract, a row of a schedule. [ADR 0008](0008-table-structure.md) gave rows
addresses and kept `delete_block` and `insert_markdown` from taking them (`row_block`)
until edits of rows existed. An edit of a row has to answer what neither a paragraph nor
a whole table asks.

What a new row is made of. A table's look lives in its rows and cells: widths, shading,
borders, a row's height, the alignment and style of the paragraphs in each cell. Word's
"Insert row above" and "below" copy the current row's properties into a row of empty
cells.

What a copy must not take. A row carries what belongs to it alone: ids that must stay
unique, such as `w14:paraId`; tracked changes of the row, its cells and its paragraph
marks; a section break in a paragraph's properties; the conditional formats of the table
style that its place gave it, such as the first row's, recorded in `w:cnfStyle`; and how
its cells are merged with their neighbours. Alternate content (`mc:AlternateContent`)
can stand anywhere in a property, holding other forms of it that a reader picks between.

What happens to merges. A vertical merge is a cell that starts it (`w:vMerge` with
`restart`) and the cells below that continue it ([ADR 0008](0008-table-structure.md)).
A row inserted or deleted inside one changes how far it reaches, and one at its top or
right below its end can cut it short or join it to a cell it did not hold.

What a header row is. Word repeats a table's first rows on every page when each of them
has `w:tblHeader`; the property on a row after a row without it does nothing in Word.

What wraps a row. A row-level content control or custom XML element holds one or more
rows. A repeating section is such a control: Word adds its rows from data it binds.

What lies between rows. The start or end of a bookmark, a permission range, a comment
range or a move range may stand between two rows, and the range holds the rows between
its ends; one over columns (`w:colFirst`, `w:colLast`) holds those columns of them.

What a copied property's names mean. A prefix in a property is bound on the property, on
an element around it in the row, such as the row, a cell or custom XML around cells, or
at the row's place, the table and what holds it. Markup compatibility's attributes
(`mc:Ignorable`, `mc:MustUnderstand`, `mc:ProcessContent` and the like) name prefixes in
their values, and tell a reader how to read the namespaces of what the element that
carries them holds.

Where a new row lives, how a batch names it, and what it costs, as for the blocks of
[ADR 0007](0007-blocks-inserted-from-markdown.md).

## Options considered

For what a new row holds:

1. **The text of its cells, given by the caller.** One call would add a filled line. It
   joins two edits, the row and the text, each with refusals of its own, and the text
   would need the formatting rules that `replace_text` and `insert_markdown` already have.
2. **A row built from the table's grid**, one plain cell per grid column. It loses the
   widths, shading and borders of the rows around it, and the grid (`w:tblGrid`) is not
   what Word lays out when cells override it.
3. **A copy of the row at the address, with empty cells**, as Word inserts one: the row's
   and cells' properties, and in each cell one empty paragraph with the properties of the
   cell's first paragraph. Text goes in afterwards, through the edits that write text.

For what a copy leaves out of the properties it takes:

1. **Nothing**, byte for byte. Ids would repeat, which Word reports as damage for
   paragraph ids; tracked changes would claim an author and a date for a row they never
   saw, a copied section break would add a section, and a copy of a first row would
   claim the first row's conditional formats.
2. **What belongs to the template alone**: the attributes of `w:tr`, `w:tc` and `w:p`,
   tracked changes wherever they stand in a property (`w:ins`, `w:del`, `w:moveFrom`,
   `w:moveTo`, the `*PrChange` elements, `w:cellIns`, `w:cellDel`, `w:cellMerge`,
   `w:numberingChange`), a paragraph's `w:sectPr`, `w:cnfStyle`, and alternate content,
   whose other forms of a property the index does not read and no edit keeps in step
   with the form it reads; merges are set from the place.

For where a new row is written, next to a row of the original part:

1. **At one offset between two rows**, the rows inserted there written in the order they
   came. What stands between the rows, such as the start of a bookmark, would follow or
   precede a row inserted after the first depending on whether a row was inserted before
   the second earlier.
2. **Where its address and position say**: a row inserted after a row where that row
   ends, one inserted before it where it starts.

For vertical merges where a row is inserted:

1. **Copy the template's `w:vMerge`.** A copy of a row that starts a merge would start a
   second one, and a copy of the bottom of a merge inserted below it would make the new
   row join the merge, or not, depending on which neighbour was copied.
2. **Never continue a merge.** A row inserted inside a merge would cut it in two: the
   cells below would continue the new, unmerged cell, and the merge the caller did not
   name would change.
3. **Continue exactly where a merge runs through the place**, from the row above into
   the row below: the new cell there continues it, the merge covers one row more, and no
   other cell of the new row is merged. Where that cannot hold, refuse.

For vertical merges where a row is deleted:

1. **Repair the merge**: when the deleted row holds a merge's top, make the next row's
   cell start it. That rewrites a row the caller did not name, which
   [ADR 0006](0006-blocks-deleted-whole.md) refuses for blocks ("no byte outside it
   changes").
2. **Let the merge shrink where the row was inside it, and refuse otherwise.**

For header rows:

1. **Copy `w:tblHeader` as it is.** A row inserted after the last header row, the usual
   way to add the first line of an empty table, would repeat on every page.
2. **Never copy it.** A row inserted between two header rows would cut the repeated rows
   short.
3. **Keep it only when the row below the new one is one of the leading header rows**, so
   the new row joins them; never add it.

For wrapped rows:

1. **Copy or delete the wrapper with the row.** A copied repeating section would
   duplicate its id and binding, and Word rebuilds such rows from its data.
2. **Copy the row out of the wrapper**, or delete it from inside: the wrapper would hold
   rows it does not know, or none.
3. **Refuse a wrapped row** as the template or the row deleted.

For the prefixes a copied property uses:

1. **Declare them on each property** where they are bound otherwise inside the new row
   than where the template stands. A prefix the template's row binds once and every cell
   uses is then declared in every cell: a 64 KiB name on a row of 900 cells made a copy of
   56 MiB, and a 1 MiB name used by a thousand cells peaked at 3 GiB before the size of
   the part refused it.
2. **Bind on the new row what its cells share**, as the first property that used it
   found it, and declare on a property only what the row binds otherwise. What a copy
   declares, on its row and its properties, is then bounded by the row's own bytes, or
   the copy is refused.

For markup compatibility: keep its attributes on the elements a copy keeps and bind the
prefixes they name, as the names of the elements are bound. On an element the copy
leaves out around a property, such as the row or a cell, an attribute would no longer
apply to the copy: moving it onto the property writes an attribute the template's
property never had, while refusing such a template refuses nothing that documents Word
writes, which carry these attributes on their root.

For a range open where a row is inserted: refuse the insertion, which needs the table
read up to the place for ranges left open there, columns and all; or let the new row
join the range, as a block inserted inside one does.

For the only row of a table: delete it and leave a `w:tbl` without rows, which Word
reports as damage; or refuse, so the table is deleted as a whole.

## Decision

Option 3 for what a new row holds, 2 for what a copy leaves out, 2 for where it is
written, 3 for merges where a row is inserted, 2 where one is deleted, 3 for header rows,
3 for wrapped rows and 2 for prefixes; markup compatibility is kept with what a copy
keeps and refused around it, a range open at the place takes in the new row, and the
only row is refused.

**Insertion.** `insert_row(address, position)` and `Edit::insert_row` insert a row before
or after the row at `address`, in its table, and return the new row's address. The new
row takes the template's first `w:tblPrEx` and `w:trPr`, each cell's first `w:tcPr`, and
in each cell one paragraph with the `w:pPr` of the cell's first paragraph, as it is now:
an edited paragraph's from its edit, an inserted one's as written, read from the bytes
otherwise. A cell whose content starts with a table takes the properties of its first
paragraph after it. The paragraph mark's run properties come along, and so does
numbering (`w:numPr`): a copied list item is an empty item of the same list, as in Word.
Nothing of the cells' content comes along: no text, picture, field, bookmark, nested
table or content control.

A copy leaves out of these properties, wherever it stands in them, what option 2 names:
the attributes of `w:tr`, `w:tc` and `w:p`, tracked changes, a paragraph's `w:sectPr`,
`w:cnfStyle` and `mc:AlternateContent`, each with what it holds. Everything else is
copied as it is written: elements and attributes of other namespaces, elements docxee
does not know, comments and processing instructions. An element left with nothing in it
is written empty.

A cell takes `<w:vMerge/>`, where the schema orders it among its properties, exactly where
the row below has a cell that continues a merge from the row above. The template's own
`w:vMerge` and its legacy horizontal merge (`w:hMerge`) are left out. The insertion is
refused (`vertical_merge`) when the row below continues a merge at a grid column where the
new row has no cell starting, which would cut the merge, or when a cell of the row below
continues a merge that has no cell above it, and the new row has a cell starting there for
it to join. A continuation joins the first cell starting at its column in the row above, as
the index reads it, also where columns that add up to the largest value make several cells
start at one. Finding the cell at the top of the merge a new cell continues walks up the
merge, a step per row of it above the place.

`w:tblHeader` stays on the copy only when the row below the new one, and every row above
it, repeat as headers; otherwise it is left out. A `w:tblHeader` that is off counts as
absent.

A row held by a row-level content control or custom XML is refused as the template
(`wrapped_row`); a row next to it may be copied. The insertion is also refused inside a
complex field (`inside_boundary`), for a template with no cell or whose namespaces a copy
cannot keep, as below (`malformed_block`), and for a new row that would break the
document's limits (`unusable_part`). An address that names a block other than a
row is `not_a_row`; one that names nothing is `no_such_block`. `insert_markdown` still
refuses a row (`row_block`): blocks go next to a block, rows next to a row.

Prefixes are kept as the template writes them, and each means inside the new row what it
means where the template uses it. A prefix the place binds keeps that binding, and so does
the default namespace, which the place binds to none where nothing declares it; but `w`,
which the new row binds to the document's WordprocessingML namespace on its `w:tr` where the
place binds it otherwise or not at all. A prefix the place does not bind is pinned by the
first copied property that uses it bound on the row or around the cells, to the namespace
bound there, and declared once on the new `w:tr`: a name the template's row declares and
every cell uses costs the new row what it cost the template. A property declares on its own
start tag a prefix that is bound for it otherwise than the new row binds it, and one bound
in its cell, whose declaration is so copied into at most the cell's two properties and never
pinned. A paragraph edited before the copy is read from its edit, with its cell's bindings
and the markup compatibility around it read where it stands in the row's bytes, so that an
edit changes nothing of what its copy means. All a copy declares, on its `w:tr` but for `w`
and on its properties, may take no more bytes than the row, counted as written, escapes
included: past that the copy is refused (`malformed_block`), as it is when its pins would
give the new `w:tr` more declarations than an element may carry (`unusable_part`). A new row
thus takes at most twice the bytes of the row it copies, and a few dozen bytes a cell for
the elements it writes. A strict document gets the strict namespace, since the row is
written in the document's own.

Markup compatibility's attributes on the elements a copy keeps are kept, and the prefixes
they name are bound as the names of elements are: the prefixes of `mc:Ignorable` and
`mc:MustUnderstand`, and of the qualified names of `mc:ProcessContent`,
`mc:PreserveElements` and `mc:PreserveAttributes`. Such an attribute on an element the copy
leaves out around a copied property, the row, a cell, custom XML or a content control around
cells, or the paragraph whose properties are copied and what holds it in its cell, would no
longer apply to the copy, which is refused (`malformed_block`). Other values that hold a
qualified name, such as `xsi:type`, are copied as written and their prefixes are not bound:
nothing in the markup says a value is one, so a prefix used only there may name another
namespace in the copy, or none.

The row is written and its size checked against the document's limits, then read back by
the index's own pass in a table, with the place's bindings in scope rather than declared
around it, so that however many there are they meet no limit on an element's
attributes. Only then does anything of it reach the document: it must read as one row
with the template's cells at the same grid columns and spans, one empty paragraph in
each, continuing a merge exactly where intended and repeating as a header exactly when
decided.

**Deletion.** `delete_block` takes a row whole, with what was inserted inside it, under the
refusals of [ADR 0006](0006-blocks-deleted-whole.md) read from the row's own bytes: one end
of a bookmark, a permission range, a field or a tracked change, a comment or a move, and a
section break. It also refuses the only row of a table (`required_block`), a wrapped row
(`wrapped_row`), and a row whose deletion would change a merge otherwise than by that row
(`vertical_merge`): the row holds the cell at the top of a merge that the row below
continues; or the row below continues a merge with no cell above it, and the row above has a
cell starting there that it would join. A merge the row was inside covers one row less. A
row with tracked changes of its own may go: it leaves no change behind that needs it.

A header row that a deleted row kept from leading the table becomes a leading one, which
Word then repeats. That follows from rows the caller named; changing the rows below
would not.

**Where a new row lives.** As an inserted block of
[ADR 0007](0007-blocks-inserted-from-markdown.md): it sits among its table's rows with an
empty byte range at the offset where it is written, its paragraphs join the index with
ids past the others and their XML is kept as an edited paragraph's, and its own markup
is kept as the pieces around its cells' paragraphs. A row inserted after a row of the
original part is written where that row ends, one inserted before it where it starts,
and one next to a new row where that row is; rows at one offset are written in the order
of the table's rows, and the table's rows keep the order of their offsets, which finding
the rows at an offset relies on. A table inserted from Markdown keeps its rows the same
way, written with the table, so its rows are copied and deleted like any other.

So where a row lands depends only on its address and position: what stands between two
rows of the part stays after the rows inserted after the first and before those
inserted before the second, whatever order they came in. A row inserted where a
bookmark, a permission range, a comment range or a move range is open joins it, as a
block inserted inside one does, and a range over columns takes in the new row's cells at
its columns. None is refused: the range's ends stay where they were, and finding the
ranges open at the place would read the table up to it for every insertion. Nothing in
the new row is marked as moved, so a move range open at the place holds a row that its
move did not carry.

**Addresses.** In a batch, every address names a row of the base revision, found again by
where its element starts, or for a new row by a serial number. A row the batch inserts
after a row goes after the rows it already inserted after that row, and before those it
inserted before the next one; a row inserted before a row goes right before it. A row
the batch inserted after a row that it deleted since stays where that row ended, after
the rows inserted after the row before it. Outside
a batch, a row inserted after a row goes right after it, as Word inserts one. The rows
after a new or deleted row are renumbered for the next call or batch.

**What another edit may assume of a new row.** It holds its copied properties and an
empty paragraph per cell, nothing else: no alternate content, no `w:altChunk`, no tracked
change or move range, no element in a cell other than `w:tcPr` and `w:p`, and no text.
Its properties hold what the template's held less what a copy leaves out, so an edit of
its paragraphs meets nothing an edit of the template's would not. A new cell that
continues a merge is reported so by `Block::grid` (`GridPlace::continues_above`), as a
cell read from the file would be, since a new row has no bytes in the original part to
read it from. A copied `w:hMerge` would have been seen by nothing that reads cells, so it
is left out rather than reported: ADR 0008 does not model horizontal merges.

**Cost.** Copying a row of the original part streams the part up to the row, as a paragraph
edit streams up to its paragraph, and reads the template as it streams: each property is
copied into one string for the row as its events are read, with the declarations it needs
and without what a copy leaves out, and the cells' content is skipped. No tree is built and
no binding in scope is kept with a property; the row's pins are at most as many as an
element may carry, and all a copy declares at most the row's bytes. The new row's string is
given its room before it is written, so that it does not double past what the row needs.
What a copy reads, writes and keeps follows the row's bytes and its cells:
`tests/hostile/rows.rs` holds a copy to eight times the row's bytes and 400 bytes a cell at
its peak, and to four and a half times them and 300 bytes a cell held, what it keeps for the
next copy included, with cells of nothing but an empty paragraph, with a name of 1 MiB that
a thousand cells share, and with properties that declare all the bytes the row allows,
rebinding a prefix in every cell or quoting a name. Those are the costly rows: an ordinary
row peaks at about three times its bytes, one whose copy declares all it may at about six,
and one whose long name is pinned on the new row at about eight. The bindings in scope at
the place are looked up by prefix and given to each reading as in scope, so a copy also
reads in proportion to them, as opening does. The string and a few offsets per cell are
kept, so that copying the same row again, as a batch adding lines does, streams nothing; a
copy that is refused keeps nothing. A deletion reads the part up to the row's end. The
index's vectors of paragraphs and of the table's rows grow by an eighth when full instead of
doubling, so one new row in a long document does not keep room for a second copy of its
index.

## Consequences

- A program adds or removes a line of a table with one call, and the new line looks like
  the line it was copied from.
- Filling the new row is a second edit, in a later call or batch: a batch's addresses name
  rows of its base revision, which the new row is not one of.
- Some valid tables cannot get a row at some places: inside a merge whose row below has
  no cell where the merge runs, and next to cells that continue a merge with no top.
- A copy leaves out ids and tracked changes it cannot keep correct. Numbering is copied,
  so a copied list item continues the list. A reader that takes a cell's conditional
  formats from `w:cnfStyle` rather than from the table style finds none on a new row.
- A row inserted inside a bookmark, a permission range, a comment range or a move range
  becomes part of it, and is not marked as moved.
- A template whose row or cells carry markup compatibility's attributes is refused, and so
  is one whose copy would declare more bytes of namespaces than the row holds.
- A prefix used only in a value, such as that of `xsi:type`, is not bound for the copy, and
  may mean something else there.
- On the 50,000-paragraph document of [docs/performance.md](../performance.md), copying
  a row of its last table takes 5 ms and a batch of a thousand copies about a fifth of a
  second. A row of 100,000 cells of empty properties, 3.9 MiB, under a root that
  declares as many namespaces as Word's, is copied in about 60 ms with a peak of ten
  times its bytes, and one of 100,000 cells of an empty paragraph, 1.8 MiB, with a peak
  of eighteen times them: a copy costs about three times the row's bytes and 300 bytes a
  cell at its peak, and holds about twice them and 230 bytes a cell, for the index
  entries of the cell and its paragraph and for the markup kept around the paragraph.
  A row whose copy declares all the row's bytes allow peaks at about six times them.
  Reading the template as trees, keeping the bindings in scope with each property, took
  3.2 s and 1.9 GiB for the first row.
