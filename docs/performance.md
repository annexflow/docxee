# Performance and memory

How long each operation takes and how much memory it needs, how that was measured, and
what keeps it that way.

## How a document uses memory

- **The archive.** `Document` keeps the bytes it was opened from, because saving copies
  untouched entries straight out of them. Handing over a `Vec<u8>` avoids a copy.
- **The index.** One streaming pass over the main part records the block structure and,
  for every paragraph, its byte range, its namespace scope and its text. The text is most
  of the index.
- **Nothing else.** The main part is never in memory whole: the index pass reads it
  through a 64 KiB buffer straight from the decompressor. An edit streams out the one
  paragraph it changes and parses it as a tree; saving streams the main part again and
  splices the edited paragraphs in.

Peaks are transient: opening holds the index as it grows, saving holds the output archive.

## Measurements

Measured on 2026-12-02 on an Apple M5 Pro with `cargo run --release --example measure`,
which generates Word-like documents: paragraphs of three formatted runs with revision IDs,
a table every fifty paragraphs, and a 16 MiB incompressible image part. "Peak" is the
highest heap above what was held when the phase started; "held" is what the phase leaves
allocated. The 16 MiB archive itself is allocated before opening and counts in neither.

| Paragraphs | Main part | Open | Held after open | `blocks()` | `replace_text` | `save` |
|---:|---:|---|---:|---|---|---|
| 1,000 | 0.8 MiB | 2 ms, peak 0.4 MiB | 0.2 MiB | 0.1 ms | 0.1 ms | 3 ms, peak 17.5 MiB |
| 10,000 | 7.8 MiB | 19 ms, peak 3.4 MiB | 2.7 MiB | 0.8 ms | 0.4 ms | 12 ms, peak 17.8 MiB |
| 50,000 | 39.2 MiB | 90 ms, peak 15.6 MiB | 13 MiB | 4 ms | 1.9 ms | 55 ms, peak 18.8 MiB |

Reading from an open document costs little. On the 50,000-paragraph document: the whole
outline with every block's text length, 3.5 ms; one page of 50 blocks from the middle,
1 ms; every occurrence of a phrase, 6 ms. Hidden-text detection, which reads run and
paragraph properties while indexing, did not change the opening time.

Opening reads about 440 MiB of XML per second. On the 50,000-paragraph document the
time splits roughly into:
- quick-xml reading events from the decompressor: 50 ms. A quarter of it is checking UTF-8
  and copying events out of the read buffer, the price of never holding the part whole.
- checking every attribute and resolving namespaces, so that what opens also parses as a
  tree: about 25 ms.
- building the index: the rest.

Saving an unedited document copies the archive in well under a millisecond; saving an
edited one is dominated by recompressing the main part at the default level (47 ms of 55
here; level 3 would take 20 ms for a 10% larger part).

Earlier designs, on the 50,000-paragraph document:

| Design | Open | Peak | Held |
|---|---|---|---|
| A tree of the whole main part | 973 ms | 1.18 GiB | 597 MiB |
| Index, after decompressing the part whole | 134 ms | 55 MiB | 13 MiB |
| Index, streamed from the decompressor (current) | 90 ms | 15.6 MiB | 13 MiB |

A tree takes about fifteen times the XML it holds, and its arena doubles as it grows.

## What keeps it this way

- `tests/hostile` opens, edits and saves a 10,000-paragraph document under an allocation
  cap of the size of its main part (it needs about two thirds today); holding the part
  whole, or a tree of it, would abort the test binary.
- The same suite opens ZIP bombs, lying headers and deeply nested parts under a fixed cap.
- `cargo run --release --example measure` reproduces the table above, and
  `cargo run --release --example measure -- file.docx` measures one real document.
