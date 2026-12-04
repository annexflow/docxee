# Performance and memory

How long each operation takes and how much memory it needs, how that was measured, and
what keeps it that way.

## How a document uses memory

- **The archive.** `Document` keeps the bytes it was opened from, because saving copies
  untouched entries straight out of them. Handing over a `Vec<u8>` avoids a copy.
- **The index.** One streaming pass over the main part records the block structure, the
  byte range and namespace scope of every block and table row, where each cell sits in
  its table's grid and what a fill needs to know of its markup, the tracked changes each
  paragraph holds, in the two bytes that say whether its text is hidden, and the text of
  every paragraph. The text is most of the index. Each paragraph keeps the style it names in
  two bytes, as the position of the id in a list that holds each id the document names
  once.
- **What the styles hide.** Of the styles part the document keeps the styles whose
  answer about hiding differs from what an id naming no style gets, usually none. A
  style that says nothing about hiding costs nothing, however many there are, unless
  the default style of its kind says something, which makes every such style of that
  kind answer otherwise (the numbers are under [Text extraction](#text-extraction)).
- **The names of the styles in use.** The name of each paragraph style that a paragraph
  names, and of the default paragraph style, which the outline reports, read in a reading of
  the styles part of their own once the main part is indexed. A name kept costs its length,
  up to the styles part, as names are kept whole, however long; a style that no paragraph
  names costs nothing ([ADR 0014](adr/0014-styles-in-the-outline.md)).
- **Nothing else.** The main part is never in memory whole: the index pass reads it
  through a 64 KiB buffer straight from the decompressor. An edit streams out the one
  paragraph it changes and parses it as a tree, and a batch of fills streams out the
  paragraphs it fills a mebibyte at a time; saving streams the main part again,
  splices the edited paragraphs in, leaves the deleted blocks out and writes the inserted
  ones at their place.
- **Inserted blocks and rows.** Blocks inserted from Markdown and rows copied from a row
  have no bytes in the original part, so the document keeps their paragraphs' XML until
  it is saved, as it keeps an edited paragraph's, with an index entry for each, and a new
  row's markup around its cells. It also keeps the properties of the last row of the
  original part it copied, so that copying that row again reads nothing.

Peaks are transient: opening holds the index as it grows, saving holds the output archive.

## Measurements

Measured on 2026-12-03 on an Apple M5 Pro with `cargo run --release --example measure`,
which generates Word-like documents: paragraphs of three formatted runs with revision IDs,
a table every fifty paragraphs whose last row ends in two empty cells, an empty paragraph
ten from the end, and a 16 MiB incompressible image part. "Peak" is the
highest heap above what was held when the phase started; "held" is what the phase leaves
allocated. The 16 MiB archive itself is allocated before opening and counts in neither.

| Paragraphs | Main part | Open | Held after open | `blocks()` | `replace_text` | `delete_block` | `save` |
|---:|---:|---|---:|---|---|---|---|
| 1,000 | 0.8 MiB | 2 ms, peak 0.4 MiB | 0.2 MiB | 0.1 ms | 0.1 ms | 0.1 ms | 3 ms, peak 17.5 MiB |
| 10,000 | 7.8 MiB | 20 ms, peak 3.1 MiB | 2.3 MiB | 0.7 ms | 0.4 ms | 0.5 ms | 12 ms, peak 17.8 MiB |
| 50,000 | 39.2 MiB | 104 ms, peak 14.3 MiB | 11.2 MiB | 3.5 ms | 1.6 ms | 2.3 ms | 55 ms, peak 18.8 MiB |

The `blocks()` column is the whole outline, rows included, with every block's text
length; the `delete_block` column deletes the table in the middle of the document, which
reads the main part up to the table's end and checks the table's own bytes, with a peak
of 0.1 MiB at every size. Reading from an open document costs little: on the
50,000-paragraph document one page of 50 blocks from the middle takes 1 ms and every
occurrence of a phrase 8 ms.

Hidden-text detection reads the properties of every run and paragraph while indexing, and
resolves the namespace of the attributes it reads. Measured back to back against the
version without it, opening the 50,000-paragraph document went from 96 ms to 101 ms.
Leaving field codes out of the text and the edit rules of
[ADR 0003](adr/0003-edits-refuse-what-they-would-move.md), measured the same way, changed
nothing measurable, and neither did recording what a fill needs of each cell's markup:
106 ms with it and 107 ms without, the median of nine runs each, taken in turn. Keeping the
style each paragraph names, and reading the names of the styles in use after the main part,
changed nothing measurable either, measured on the same day the same way, on these documents
and on a copy whose paragraphs each name one of six styles; asking every block of that copy
for its style takes 5.6 ms, against 2.9 ms for the walk alone. What many distinct ids or
many named styles cost is in [ADR 0014](adr/0014-styles-in-the-outline.md). Flagging the
tracked changes of every paragraph ([ADR 0015](adr/0015-tracked-changes.md)), measured the
same way on 2026-12-04 in two rounds of nine runs, added 1.5 ms and 0.4 ms to the 106 ms
of opening the 50,000-paragraph document, and nothing to its memory or to extraction. Each
reader looks up the local name of an element once, for drawing ids and changes alike;
with a second lookup, the flags had cost 4 ms. Recording the largest `w:id` while
indexing, where the ids of new tracked changes go on from, measured the same way on the
same day, added 1.9 ms and 1.5 ms to opening, 1 ms to the pass of extraction, and nothing
to memory: the reader now looks at the name of every attribute it checks.

Opening reads about 380 MiB of XML per second. On the 50,000-paragraph document the
time splits roughly into:
- quick-xml reading events from the decompressor: 50 ms. A quarter of it is checking UTF-8
  and copying events out of the read buffer, the price of never holding the part whole.
- checking every attribute and resolving namespaces, so that what opens also parses as a
  tree: about 25 ms.
- building the index: the rest.

Saving an unedited document copies the archive in well under a millisecond; saving an
edited one is dominated by recompressing the main part at the default level, 6 (51 ms of
57 here; level 3 takes 20 ms for a part 10% larger).

Earlier designs, on the 50,000-paragraph document, each measured while it was current;
runs on different days differ by a few per cent:

| Design | Open | Peak | Held |
|---|---|---|---|
| A tree of the whole main part | 973 ms | 1.18 GiB | 597 MiB |
| Index, after decompressing the part whole | 134 ms | 55 MiB | 13 MiB |
| Index, streamed from the decompressor | 90 ms | 15.6 MiB | 13 MiB |
| The same, with hidden text, field codes and their checks | 102 ms | 16.6 MiB | 13.5 MiB |
| The same, with tables and content controls boxed in the outline | 104 ms | 14.7 MiB | 11.6 MiB |
| The same, with rows and the grid of cells, rows and cells shrunk to fit | 104 ms | 14.3 MiB | 11.1 MiB |
| The same, with what row edits read: header rows, continued merges, inserted rows | 104 ms | 14.3 MiB | 11.2 MiB |
| The same, with the tracked changes of every paragraph flagged (current) | 106 ms | 14.3 MiB | 11.2 MiB |

A tree takes about fifteen times the XML it holds, and its arena doubles as it grows.

### Text extraction

Measured on 2026-12-03 on the same machine and with the same command, on the same
documents: `extract_text_to_string` into an empty string, `extract_text` into
`io::sink()`, which measures the pass alone, and, for comparison, `Document::open`
followed by `text()`. The figures are the middle of three runs, which differed by about
5%, taken after the pass came to read rows with the index's `RowReader`. Neither the
extraction nor opening counts the archive, but opening takes it as a `Vec<u8>`, which a
caller holding borrowed bytes copies first; extraction borrows it.

| Paragraphs | Into a string | Held after | Into a sink | Open, then `text()` | Held after |
|---:|---|---:|---|---|---:|
| 1,000 | 2 ms, peak 0.5 MiB | 0.2 MiB | 2 ms, peak 0.1 MiB | 2 ms, peak 0.4 MiB | 0.3 MiB |
| 10,000 | 21 ms, peak 2.8 MiB | 1.8 MiB | 21 ms, peak 0.1 MiB | 21 ms, peak 3.6 MiB | 3.5 MiB |
| 50,000 | 103 ms, peak 10.9 MiB | 7.2 MiB | 102 ms, peak 0.1 MiB | 104 ms, peak 17.7 MiB | 17.2 MiB |

The pass takes as long as opening: both are dominated by scanning the XML. What it saves is
memory. Into a sink it holds the archive directory, the read buffers, the decompressor, one
paragraph and a few words for each open table, 0.1 MiB at each of these sizes; into a
string, also the string, which peaks as it grows. Opening holds the index, whose text is
most of it, and `text()` then builds the text again beside it. Measured back to back against
the version before extraction, opening the 50,000-paragraph document did not change
measurably.

What the pass holds does not grow with the length of the document. It grows, as
opening's does, with the terms below. Each was measured on 2026-12-03 as the smallest
allocation cap, found by bisection, under which extracting a document built to stress
it into a sink succeeds:

- **The styles that say something about hiding**, not how many styles there are. A
  style that sets nothing and names no base is not kept: two million of them, a 61 MB
  styles part, need 0.1 MiB, where keeping every style needed 409 MiB, and a million,
  30 MB, needed 203 MiB; opening the two million takes 0.33 s, against 1.06 s. While the
  part is read, each style that sets `w:vanish` or names a base costs its id and the id
  of the base it names, each its length and 18 to 24 bytes, up to twice that as the
  tables double; a table grows by rehashing the ids from where they are written, so the
  old one is freed before the new one is allocated. A million styles that each name the
  next as their base, a 67 MB part, need 29 MiB, and nothing of them is kept once their
  chains are resolved. What is kept for the whole pass is each style whose answer
  differs from what an id naming no style gets, its id and about seventeen bytes, and it
  is gathered while the ids read are still held: a million styles that each hide, a
  65 MB part, need 52 MiB, and opening keeps 23 MiB of them; 900,000 that each name a
  base of their own that no style has, under a default paragraph style that hides, a
  60 MB part, read 1.8 million ids and need 80 MiB, and opening keeps 22 MiB. When the
  default paragraph or table style sets something, every style of its kind that sets
  nothing and names no base answers otherwise and is kept too, and the part is read a
  second time for their ids, up to the last of them: a million of them under a default
  style that hides, a 30 MB part, need 25 MiB, and opening keeps 23 MiB.

  The second reading takes as long as the first up to where it stops. In medians of
  opening, run alternately with the version that kept every style, a 64 MB part of 1.3
  million character styles that set nothing opens in 0.31 s, against 0.77 s; under a
  default paragraph style that hides, with one paragraph style that sets nothing, it
  opens in 0.31 s when that style comes before them and in 0.61 s when it comes after
  them. Two million paragraph styles that set nothing under that default, a 61 MB part,
  open in 1.08 s, against 1.07 s.
- **The relationships part of the main part**, about its decompressed size, as it is
  read whole: a million relationships, a 64 MB part, need 61 MiB.
- **The largest XML event of the main part**, about twice its size, as the scanner reads
  each event whole: a 4 MiB comment in the body needs 8.1 MiB, and so do 4 MiB of
  whitespace, a processing instruction or an attribute of a `w:sectPr`. A 4 MiB value
  of `w:gridSpan` needs the same, as the pass reads it where the scanner holds it.
- **The longest paragraph**, whose text the pass holds besides: 4 MiB of text in one
  paragraph needs 12.1 MiB.
- **The complex fields open at once**, a byte each: a paragraph of 1.5 million field
  starts, a 341 KB archive, needs 2.1 MiB, as its list of open fields grows to 2 MiB.

The pass caps none of them beyond the limits on part sizes: they cost extraction what
they cost opening.

The text is at most seven times the main part: a row writes at most 63 empty cells, and
only where they keep a later cell in its column or make the first row as wide as the
table. The most a byte of markup writes is a table of one row
whose only content is a `w:gridAfter` of 63, 6.8 times its markup; ADR 0009 counts the
rest. Why extraction is a pass of its own is in
[ADR 0009](adr/0009-streaming-text-extraction.md).

### Filling empty blocks

Measured on 2026-12-03 on the same machine and with the same command: `fill_text` on the
empty paragraph near the end and on the first empty cell of the table in the middle, then
one batch that fills the second empty cell of every table.

| Paragraphs | Paragraph near the end | Cell of the middle table | Batch of fills |
|---:|---|---|---|
| 1,000 | 0.1 ms | 0.1 ms | 20 fills, 0.3 ms |
| 10,000 | 1.0 ms | 0.5 ms | 200 fills, 5.3 ms |
| 50,000 | 4.7 ms | 2.4 ms | 1,000 fills, 72 ms, peak 0.4 MiB, holds 0.2 MiB |

The other peaks are 0.1 MiB, and the fills alone hold nothing measurable. A fill streams
the paragraph it writes out of the main part, as a replacement does, and reads the part
up to it: the cell of the middle table costs what deleting that table costs, and the
paragraph near the end twice that. A cell of several paragraphs costs one more pass, for
all the paragraphs after its first: measured on the same day with a program outside the
repository, a cell of 10,000 empty paragraphs at the end of a 51 MiB main part fills in
75 ms, where reading the part up to each paragraph took 42 s. What a cell holds besides
its blocks comes from the index.

A batch reads the paragraphs its fills parse ahead, in the order of its fills, a window of
at most 1 MiB at a time. Each paragraph counts its XML and 16 bytes, which is what the
window allocates besides the XML: a window of the smallest paragraphs, `<w:p/>`, allocates
1,048,564 bytes. A window holds thousands of blanks of a few hundred bytes each, so most of
the batch's time is finding each address's block in the outline, which every edit does. The
same batch took 2.3 s when each fill read the part up to its paragraph, and 4.9 s when each
also read its cell's row.

A window holds the paragraphs of the fill that needs one not at hand and of the fills after
it in the batch, and reads the part up to the farthest of them, which that paragraph's fill
alone would read up to as well. So a batch that applies, in any order, reads the part once
for each window and never further than its fills alone. A paragraph that a later fill parses
again once its window has passed is read alone, as that fill alone reads it, and a batch
refused part way may have read one window for fills it never reached. Measured the same way,
16,000 fills of blanks at the end of a 15 MiB main part take 1.1 s in document order, in the
reverse and shuffled alike, and 17 s one at a time; 12,000 shuffled fills of blanks at the
start of a 40 MiB part, and one more at its end, take 0.22 s, against 1.0 s one at a time.
Reading ahead in document order from the paragraph a fill missed, as an earlier version did,
took 12 s and 6.4 s for these two batches, since a fill out of order read a whole window
again.

A batch holds one window at a time: measured the same way, a batch of fills of 400
paragraphs that read as empty but hold 50 KB of alternate content each, a 19 MiB main part,
peaks at 1.1 MiB before its first fill is refused, where reading all of them ahead held
19.2 MiB. Other edits of a batch still read the part up to their paragraph, each of them.
Why fills read the part as they do is in [ADR 0010](adr/0010-filling-empty-blocks.md).

### New documents from Markdown

Measured on 2026-12-03 on the same machine with
`cargo run --release --example measure --features markdown`, on 256 KiB of Markdown, the
default limit on its length:

| Text | Main part written | `from_markdown` | Held after |
|---|---:|---|---:|
| Prose: headings, paragraphs with bold text and a link, a short list and a table | 1.9 MiB | 9 ms, peak 6.9 MiB | 2.0 MiB |
| `*a* ` over and over: markup in nearly every character | 7.3 MiB | 38 ms, peak 45.2 MiB | 2.0 MiB |

The parser's first pass is the largest share of each peak: measured alone, 2.3 MiB for the
prose and 36 MiB for the markup; the rest is the main part as it is written and the
archive. Both grow in proportion to the text: at 1 MiB, the first default, the markup
peaked at 181 MiB. The new document then holds its archive and index, like one opened from a file,
and saving it before an edit copies the archive. Why the writer streams, and why the text
is bounded before parsing, is in
[ADR 0005](adr/0005-markdown-written-as-it-is-parsed.md).

### Blocks inserted from Markdown

Measured on 2026-12-03 on the same machine and with the same command: the same texts
inserted after the first paragraph of a short document, and the document saved.

| Text | Blocks written | `insert_markdown` | Held after | `save` |
|---|---:|---|---:|---|
| Prose, as above | 1.9 MiB | 11 ms, peak 8.1 MiB | 4.1 MiB | 2 ms |
| `*a* ` over and over | 7.3 MiB | 40 ms, peak 39.9 MiB | 7.4 MiB | 2 ms |
| `a` and a blank line over and over: 87,000 paragraphs | 4.6 MiB | 38 ms, peak 34.3 MiB | 25.3 MiB | 10 ms |

An insertion costs about what writing a new document from the same text costs: the
parser's first pass, the blocks as they are written, and the index's reading of them. What
it holds afterwards is the blocks' XML and an index entry for each paragraph, about five
times the XML for the smallest paragraphs, where a new document holds an index over its
archive. Why the blocks are kept this way is in
[ADR 0007](adr/0007-blocks-inserted-from-markdown.md).

### Batches that add relationships

Measured on 2026-12-03 on the same machine and with the same command: one batch of
insertions after the first paragraph of the same short document, each writing a paragraph
with one link, and so one relationship. The second column is the code before the batch
kept the relationships part read, measured the same way.

| Batch | `apply` | Before |
|---|---|---|
| 1,000 links | 6 ms, peak 1.0 MiB | 343 ms, peak 81 MiB |
| 10,000 links | 92 ms, peak 10.8 MiB | 36 s, peak 7.9 GiB |

A batch reads the main part's relationships once and keeps them in its journal. Its first
addition writes the part whole and records the bytes the part had; each later one is
spliced into the bytes the document holds and records nothing
([ADR 0011](adr/0011-relationships-added-in-place.md)). The document then holds the part
with room to grow, up to twice its size: 0.6 MiB more after the ten thousand links.
Before, every insertion read the part, wrote it again with one more element and recorded
the version it replaced, so the batch copied and kept the part once for every edit. In an
unoptimized build, measured with a program outside the repository on a document of one
paragraph, 10,000 links take 1.7 s, about what the same insertions take without links;
before, they took 560 s.

A splice moves the bytes after the root's end tag, which Word does not follow with
anything, so a part with a long tail pays for it on every addition. Measured on the same
day with a program outside the repository, 4 MiB of spaces after the root make the ten
thousand links take 0.72 s, against 0.08 s without them.

### Batches of pictures

Measured on 2026-12-03 on the same machine and with the same command: one batch of
`insert_picture` edits of a 1 × 1 PNG, one after the text of each paragraph of a document
of as many short paragraphs, with the limit on parts raised for the largest. The second
column is the code before the batch kept the names it gives pictures, measured the same
way.

| Batch | `apply` | Before |
|---|---|---|
| 1,000 pictures | 28 ms, peak 3.1 MiB | 0.85 s, peak 3.0 MiB |
| 4,000 pictures | 0.16 s, peak 12.1 MiB | 13.9 s, peak 11.6 MiB |
| 10,000 pictures | 0.59 s, peak 32.7 MiB | 90 s, peak 31.7 MiB |

A batch reads the names in use once, the media numbers, the relationship ids and the
largest drawing id, keeps them in its journal and follows what each later edit records
([ADR 0013](adr/0013-picture-ids-kept-in-a-batch.md)). Before, every picture read the
drawing ids of every paragraph the batch had edited, seven tenths of the time at 4,000,
and listed every part and relationship to name its file. What the batch keeps for that
goes with its journal. The peak grows by what the document now keeps of each part an edit
adds besides its bytes, two copies of its name, one in lower case as the key it is found
by, so that finding the name a part is held under does not go through every part.
Measured with a program outside the repository, that is 128 to 148 bytes a picture,
depending on where the doubling of the table falls, 0.56 MiB after 4,000 pictures, held
for as long as the parts are. In an unoptimized build, measured the same way, 1,500
pictures take 0.62 s; before, they took 31 s.

Other batches of pictures, measured on the same day in a release build with a program
outside the repository, against the code before:

| Batch | `apply` | Before |
|---|---|---|
| 4,000 pictures into a document whose content types give PNG files another type | 0.17 s, peak 9.6 MiB | 14.8 s, peak 558 MiB |
| 100 pictures into a document with 20 headers of 50 KB each | 8 ms | 0.53 s |
| 4,000 pictures, each followed by the deletion of a paragraph without one | 0.43 s | 12.3 s |

Each picture of the first adds an `Override` to the content types part, which the batch
keeps and splices into as it does the relationships; before, every picture wrote the part
whole and the journal kept each version. The batch reads the headers of the second once
for their drawing ids, where before every picture read them. In the third, a deletion
keeps the drawing ids the batch read unless it takes the edited paragraph that holds the
largest.

What still grows faster than the count is the editing core, which every kind of edit in a
batch shares. Measured on the same day with a program outside the repository, on a
document of short paragraphs, a batch replacing text in each of 1,000 paragraphs takes
21 ms and in each of 10,000 takes 0.62 s; pictures add about 20 µs each to that.

The default limit on parts, 4,096, holds a batch to about 4,000 pictures, since each adds
one.

### Rows inserted and deleted

Measured on 2026-12-03 on the same machine and with the same command, on the documents of
the first table, after its phases: a row inserted after the second row of the last table
(`insert_row`), the first row of that table deleted (`delete_block`), a batch of a
thousand insertions after the row that was second, and the document saved. Each figure is
the middle of three runs.

| Paragraphs | `insert_row` | `delete_block` | 1,000 rows in a batch | `save` |
|---:|---|---|---|---|
| 1,000 | 0.2 ms, peak 0.1 MiB | 0.1 ms | 9 ms, peak 1.3 MiB | 3 ms |
| 10,000 | 1.0 ms, peak 0.7 MiB | 0.9 ms | 49 ms, peak 1.4 MiB | 13 ms |
| 50,000 | 4.8 ms, peak 3.3 MiB | 4.6 ms | 218 ms, peak 1.0 MiB | 58 ms |

An edit of a row of the original part streams the main part up to it, as a deletion of a
block does: a row of the last table, as here, costs about what reading the whole part
costs, without holding it. The new row's paragraphs join the index's list of paragraphs,
which grows by an eighth when full: on the 50,000-paragraph document the first new row
leaves 0.4 MiB of room held, and its peak is that list moved to its larger place; growing
it by doubling, as a vector does, would keep room for as many paragraphs again, eight
times as much. The batch streams the part once, for its first copy, and copies the rest
from the properties it kept: before it kept them, the same batch took 4.6 s on the
50,000-paragraph document. What remains grows with the length of the document, as the
table shows: finding each edit's row again, after the rows inserted before it, walks the
blocks of the body that come before its table.

A copy costs what the row's bytes and its cells cost, whatever the namespaces in scope:
it copies the properties as it reads them, into one string with the declarations they
need, and skips the cells' content. The same command then copies a row of 100,000 cells
under a root that declares 33 namespaces, as Word's does, copies it again and saves;
first cells of empty properties, `<w:tc><w:tcPr/><w:p><w:pPr/></w:p></w:tc>`, a row of
3.9 MiB, then cells of an empty paragraph, `<w:tc><w:p/></w:tc>`, a row of 1.8 MiB:

| Phase | Time | Peak | Held |
|---|---:|---:|---:|
| `insert_row`, 3.9 MiB | 60 ms | 38.5 MiB | 28.4 MiB |
| `insert_row` again | 33 ms | 33.1 MiB | 21.4 MiB |
| `save` | 24 ms | 0.5 MiB | 0.1 MiB |
| `insert_row`, 1.8 MiB | 31 ms | 33.2 MiB | 24.7 MiB |
| `insert_row` again | 22 ms | 29.4 MiB | 19.3 MiB |
| `save` | 18 ms | 0.5 MiB | 0.1 MiB |

A copy peaks at about three times the row's bytes and 300 bytes a cell: the copied
properties, the new row's XML, and its reading back by the index. The new row holds about
its bytes and 180 bytes a cell, for the index entries of the cell and its paragraph and
for the paragraph's XML and the markup around it, kept apart; the first copy also keeps
what it read for the next copy of the same row, which makes about twice the bytes and
230 bytes a cell. So the fewer bytes a cell has, the more a copy costs for its bytes: ten
times them for the first row, eighteen for the second. Reading the template as trees,
with the bindings in scope kept for each property and declared again around each, took
3.2 s and a peak of 1.9 GiB for the first row.

A name the row declares once and its cells share is declared once on the new row. Measured
the same day in a release build under a peak allocator, a row that declares a name of 1 MiB,
used by each of its thousand cells, is copied in 23 ms with a peak of 8.1 MiB, eight times
the row, and holds 3.3 MiB: the reader's buffer and bindings, the row's binding of the name,
the new row and its reading back each hold the name once. Declaring it on each cell's
properties instead peaked at 3 GiB. What a copy declares may take as many bytes as the row,
and a row that spends them all costs more than an ordinary one. Measured the same way, a row
of a hundred cells, 0.8 MiB, whose properties use a prefix the row binds to a long name and
the table binds otherwise, so that each property declares the name again up to the row's
bytes, peaks at six times the row on its first copy and holds four; a row of a hundred cells
that each bind a name of 500 quotation marks, which the copy writes as `&quot;`, peaks at
5.6 times the row and holds 3.7. Either new row is about twice its template, and a row that
would declare more is refused.

Saving writes each new row where it stands, at the cost of its XML. The rows and cells of
the index carry what row edits read, whether a row repeats as a header, whether a cell
continues a merge, and where an inserted row keeps its markup: opening the
50,000-paragraph document, with 5,000 rows and 15,000 cells, holds 0.1 MiB more, measured
back to back against the version before row edits. Its other times did not change
measurably. Why rows are copied and deleted this way is in
[ADR 0012](adr/0012-rows-inserted-and-deleted.md).

## What keeps it this way

- `tests/hostile` opens, edits and saves a 10,000-paragraph document under an allocation
  cap of the size of its main part (it needs about two thirds today); holding the part
  whole, or a tree of it, would abort the test binary. It deletes a table and refuses to
  delete a paragraph of fifty thousand bookmarks under half the size of the main part;
  keeping the ids the check meets would abort it.
- The same suite opens ZIP bombs, lying headers and deeply nested parts under a fixed cap,
  a chain of 20,000 styles within its deadline, holding none of it once resolved,
  100,000 table rows that each declare a namespace within its memory cap, and a cell
  merged down 100,000 rows within the deadline (a version that walked up from each
  continuation to the top of its merge took 37 s there). It refuses an element with a
  million attributes within the cap, and opens 40,000 paragraphs under 50,000 namespace
  declarations within the deadline (looking prefixes up by searching took a minute
  there). It extracts and opens a document of a million styles that set nothing under a
  cap of a quarter of a mebibyte each; keeping every style took 203 MiB there. It reads
  50,000 styles that set nothing within the deadline, once, again to their end for one
  paragraph style after them under a default paragraph style that hides, and again for
  all of them under that default.
- The index stores the complex fields open where each paragraph starts as a tree, at most
  a node per field character, and counts the open fields in their code. The suite opens
  60,000 paragraphs that each leave a field open within its memory cap (a copy of the
  open fields for each paragraph held gigabytes), and opens and edits text after 60,000
  open fields within its deadline (searching them for every child of a run took a
  quarter of a minute in a debug build).
- The same suite applies a batch of five thousand fills of the empty cells of a 5 MiB table,
  whose blanks take two windows, within its deadline (reading the part up to each cell took
  25 s there in an unoptimized build, and reading it for each fill past the first window
  33 s), and fills a cell of twenty thousand empty paragraphs after 3 MiB of text within its
  deadline (reading the part up to each paragraph took 166 s). A batch of fills of 10 MiB of
  paragraphs that hold alternate content is refused under a cap of 4 MiB; reading all of
  them ahead would abort it. A batch of seven thousand fills of blanks that take two
  windows, before 6 MiB of text, in a shuffled order and then a fill of a blank at the end
  of the part, takes less than twice as long as the same batch in document order and less
  than the fills alone (reading ahead in document order from the paragraph a fill missed
  took ten times as long in an unoptimized build, 13.6 s against 1.35 s).
- With the `markdown` feature, the same suite refuses before parsing a text over the limit
  and tables the parser would pad past their text (sixty small tables of 240 KiB held
  2.1 GiB of its memory), stops the writer at the part limit, writes a table padded up to
  65,536 cells and 50,000 nested quotes, lists and emphasis under its memory cap, and
  keeps the XML as shallow as a plain paragraph. It inserts the longest text the limit
  allows, in 87,000 paragraphs, under a cap of 48 MiB, and applies a batch of five
  thousand insertions after one paragraph within the deadline. It applies a batch of three
  thousand insertions of a link each within the budget of an open; writing the
  relationships part whole for each, and keeping every version for undo, held 0.7 GiB.
- The same suite applies a batch of 1,500 pictures, one in each paragraph, within its
  deadline and the budget of an open; reading every name in use again for each picture
  took 31 s there. It applies 1,500 more into a document whose content types give PNG
  files another type, so that each adds an `Override`; writing the content types part
  whole for each, and keeping every version for undo, held 81 MiB.
- The same suite inserts two thousand rows in one batch next to a row of a document of
  10,000 paragraphs, under a cap of about a kibibyte a row and within its deadline, and
  deletes and inserts rows deep in a table of 100,000 rows under a vertical merge that runs
  down all of them, saving included, under a quarter of the size of the main part. A new row
  that doubled the index's list of paragraphs asked for 18.3 MiB at once there, past the
  cap. It copies rows of 100,000 cells under a root that declares 33 namespaces, cells of
  empty properties and cells of an empty paragraph, twice each, every copy under a cap of
  eight times the row's bytes and 400 bytes a cell and holding under four and a half times
  them and 300 bytes a cell, what the first keeps for the next included, and saves the
  document under a cap of the row's bytes; copying through trees took 1.9 GiB there. A row
  that declares a name of 64 KiB, or of 1 MiB, used by each of its 900 or 1,000 cells is
  copied under the same caps and saved at twice the row: declaring it in each cell wrote
  56 MiB for the first, and peaked at 3 GiB for the second, and writing the second's new row
  without giving it its room first went past the cap. So are rows whose properties declare
  all the bytes the row allows, rebinding a prefix in each cell or quoting a name. A copy
  whose cells would declare a name again each past the row's bytes is refused under the cap,
  as is one that would pin on its row a name of quotes that escaping makes six times longer,
  and one whose row would declare 100,000 prefixes within the deadline, where finding each
  among those declared before grew with their square.
- The same suite extracts text under a cap of half a mebibyte: a document of 10,000
  paragraphs and 200 tables, a main part over three mebibytes, a row of a hundred
  thousand cells, and tables nested sixty-four deep. Holding the main part, an index of
  it or a row would abort it. The shortest markup for each way of asking for empty
  cells, in the default namespace, and text made only of line feeds are extracted under
  a writer that refuses more than seven times the markup, and every hostile package
  opening refuses is refused with the same error.
- `cargo run --release --example measure` reproduces the tables above (the Markdown ones
  with `--features markdown`), and `cargo run --release --example measure -- file.docx`
  measures one real document.
