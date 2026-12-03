# Performance and memory

How long each operation takes and how much memory it needs, how that was measured, and
what keeps it that way.

## How a document uses memory

- **The archive.** `Document` keeps the bytes it was opened from, because saving copies
  untouched entries straight out of them. Handing over a `Vec<u8>` avoids a copy.
- **The index.** One streaming pass over the main part records the block structure, the
  byte range and namespace scope of every block and table row, where each cell sits in
  its table's grid, and the text of every paragraph. The text is most of the index.
- **Nothing else.** The main part is never in memory whole: the index pass reads it
  through a 64 KiB buffer straight from the decompressor. An edit streams out the one
  paragraph it changes and parses it as a tree; saving streams the main part again,
  splices the edited paragraphs in, leaves the deleted blocks out and writes the inserted
  ones at their place.
- **Inserted blocks.** Blocks inserted from Markdown have no bytes in the original part,
  so the document keeps their paragraphs' XML until it is saved, as it keeps an edited
  paragraph's, with an index entry for each.

Peaks are transient: opening holds the index as it grows, saving holds the output archive.

## Measurements

Measured on 2026-12-03 on an Apple M5 Pro with `cargo run --release --example measure`,
which generates Word-like documents: paragraphs of three formatted runs with revision IDs,
a table every fifty paragraphs, and a 16 MiB incompressible image part. "Peak" is the
highest heap above what was held when the phase started; "held" is what the phase leaves
allocated. The 16 MiB archive itself is allocated before opening and counts in neither.

| Paragraphs | Main part | Open | Held after open | `blocks()` | `replace_text` | `delete_block` | `save` |
|---:|---:|---|---:|---|---|---|---|
| 1,000 | 0.8 MiB | 2 ms, peak 0.4 MiB | 0.2 MiB | 0.1 ms | 0.1 ms | 0.1 ms | 3 ms, peak 17.5 MiB |
| 10,000 | 7.8 MiB | 20 ms, peak 3.1 MiB | 2.3 MiB | 0.7 ms | 0.4 ms | 0.5 ms | 12 ms, peak 17.8 MiB |
| 50,000 | 39.2 MiB | 104 ms, peak 14.3 MiB | 11.1 MiB | 3.5 ms | 1.6 ms | 2.3 ms | 55 ms, peak 18.8 MiB |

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
nothing measurable.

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
| The same, with rows and the grid of cells, rows and cells shrunk to fit (current) | 104 ms | 14.3 MiB | 11.1 MiB |

A tree takes about fifteen times the XML it holds, and its arena doubles as it grows.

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

Pictures are not as cheap. Measured on the same day with a program outside the
repository, a batch of `insert_picture` edits of a 1 × 1 PNG, one in each paragraph of a
document of as many paragraphs, with the limit on parts raised for the largest:

| Batch | `apply` | Before |
|---|---|---|
| 1,000 pictures | 0.95 s, peak 1.9 MiB | 1.0 s, peak 68 MiB |
| 4,000 pictures | 15 s, peak 7.7 MiB | 20 s, peak 1.0 GiB |
| 10,000 pictures | 95 s, peak 22 MiB | 103 s, peak 6.4 GiB |

The memory no longer grows with the square of the count, but the time still does: each
insertion reads the drawing ids of every paragraph the batch edited, seven tenths of the
time at 4,000, and lists every part and relationship to name its file. The default limit
on parts, 4,096, holds a batch to about 4,000 pictures, since each adds one.

## What keeps it this way

- `tests/hostile` opens, edits and saves a 10,000-paragraph document under an allocation
  cap of the size of its main part (it needs about two thirds today); holding the part
  whole, or a tree of it, would abort the test binary. It deletes a table and refuses to
  delete a paragraph of fifty thousand bookmarks under half the size of the main part;
  keeping the ids the check meets would abort it.
- The same suite opens ZIP bombs, lying headers and deeply nested parts under a fixed cap,
  a chain of 20,000 styles within its deadline, 100,000 table rows that each declare a
  namespace within its memory cap, and a cell merged down 100,000 rows within the
  deadline (a version that walked up from each continuation to the top of its merge took
  37 s there). It refuses an element with a million attributes within
  the cap, and opens 40,000 paragraphs under 50,000 namespace declarations within the
  deadline (looking prefixes up by searching took a minute there).
- The index stores the complex fields open where each paragraph starts as a tree, at most
  a node per field character, and counts the open fields in their code. The suite opens
  60,000 paragraphs that each leave a field open within its memory cap (a copy of the
  open fields for each paragraph held gigabytes), and opens and edits text after 60,000
  open fields within its deadline (searching them for every child of a run took a
  quarter of a minute in a debug build).
- With the `markdown` feature, the same suite refuses before parsing a text over the limit
  and tables the parser would pad past their text (sixty small tables of 240 KiB held
  2.1 GiB of its memory), stops the writer at the part limit, writes a table padded up to
  65,536 cells and 50,000 nested quotes, lists and emphasis under its memory cap, and
  keeps the XML as shallow as a plain paragraph. It inserts the longest text the limit
  allows, in 87,000 paragraphs, under a cap of 48 MiB, and applies a batch of five
  thousand insertions after one paragraph within the deadline. It applies a batch of three
  thousand insertions of a link each within the budget of an open; writing the
  relationships part whole for each, and keeping every version for undo, held 0.7 GiB.
- `cargo run --release --example measure` reproduces the tables above (the Markdown ones
  with `--features markdown`), and `cargo run --release --example measure -- file.docx`
  measures one real document.
