# docxee

Edit DOCX files in Rust while preserving the original bytes of untouched paragraphs and
package parts.

## Quick start

docxee requires Rust 1.89 or later. Add it to your project with `cargo add docxee@0.1`.
To create documents or insert blocks from Markdown, use
`cargo add docxee@0.1 --features markdown`.

This example replaces a phrase in the second paragraph. The phrase must occur exactly
once in that paragraph, even if it spans several runs.

```rust,no_run
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut document = docxee::Document::open(std::fs::read("contract.docx")?)?;

    for block in document.blocks() {
        println!("{} {}", block.address(), block.text());
    }
    // p1  Supply agreement No. 17
    // p2  Delivery is due within 15 days of signing.
    // t1.r2.c3  4 500
    // ...

    document.replace_text(&"p2".parse()?, "15 days", "30 days")?;
    std::fs::write("contract-edited.docx", document.save()?)?;
    Ok(())
}
```

To let a reviewer accept or reject the replacement in Word, call
`document.set_tracking(Some(docxee::Tracking::new("Legal review")?))` before
`replace_text`. By default, docxee applies the replacement directly.

The [API reference](https://docs.rs/docxee/0.1/docxee/) covers all features. During
0.x, a minor release can introduce breaking changes.

## How it differs

Most DOCX libraries read a document into their own model and write it back from that model.
Whatever the model does not represent is lost on save, including in paragraphs no edit
touched: theme fonts, revision IDs, content control settings, compatibility markup.

docxee does not have a document model. It keeps:

- **every part as its original bytes.** A part no edit reached is copied from the source
  archive without decompressing it: same compressed bytes, compression method, CRC and
  timestamp. The archive comment is kept as well.
- **every untouched paragraph as its original bytes.** The main part is written back as
  the original bytes with only the edited paragraphs spliced in and the deleted blocks
  left out.
- **the edited paragraph as an XML tree** ([`xot`](https://crates.io/crates/xot)), not as a
  model. Elements, attributes and namespace declarations the crate does not understand
  are kept where they were.

Writing an edited paragraph normalizes only what XML itself treats as equivalent:
`<a></a>` becomes `<a/>`, character references become characters (except tab, line feed
and carriage return in attributes and carriage return in text, which stay references so
that a parser reads the same value back), and attribute quoting is unified.

It is also small and fast: opening indexes the main part in one pass straight from the
decompressor and keeps only the index and the archive, so a document of 50,000 paragraphs,
a main part of 39 MiB, opens in about 100 ms with a 14.3 MiB peak and holds 11.2 MiB
besides its archive. Extracting its text takes as long and needs 0.1 MiB besides the
text. See [docs/performance.md](https://github.com/annexflow/docxee/blob/main/docs/performance.md).

## What it does

- **Open within limits.** Part size (checked against the archive directory before
  decompressing), total size, number of parts (read from the end of the archive before
  its directory is parsed), XML nesting depth and attributes per element (checked by a
  streaming pass before a tree is built) are all bounded, and DTDs are refused. See
  `Limits`.
- **Read what Word reads, or refuse.** A package that two readers could read differently is
  refused rather than guessed at: a part name repeated in the archive, directory records
  the end record does not count, a second main document or styles part, a relationship
  target that names no part, a declared encoding other than UTF-8, text outside the root
  element. A relationship type that only ends like a known one is ignored, as Word
  ignores it.
- **Address blocks.** `p3` is the third paragraph of the body, `t1.r2` the second row of
  the first table, `t1.r2.c3` the third cell of that row, `t1.r2.c3.p1` the first
  paragraph in that cell, `sdt1` the first block-level content control. Kinds are counted
  separately, and a cell's `c` counts the cells of its row as the markup has them.
  Addresses hold within one version of the document.
- **Read the grid of a table.** The outline lists each row before its cells, with the text
  of its cells. `Block::grid` tells where a cell sits: its grid column after
  `w:gridBefore` and the spans before it, how many columns (`w:gridSpan`) and rows
  (`w:vMerge`) it spans, and whether it continues the cell above, which Word does not
  show as a cell of its own. See [ADR 0008](https://github.com/annexflow/docxee/blob/main/docs/adr/0008-table-structure.md).
- **Read text.** One line per paragraph, `w:tab` as a tab, `w:br` and `w:cr` as a line
  feed, `w:noBreakHyphen` as a non-breaking hyphen (U+2011), only the text of `w:t`
  elements: no field codes (Word shows a field's result), no tracked deletions, no text
  boxes.
- **Tell headings from body text.** `Block::style` gives the style of a paragraph: its id,
  its name as the styles part writes it (`heading 2`, `Body Text`, or a custom name),
  and the `ParagraphStyle` of that name when docxee's catalogue has one, which
  `set_paragraph_style` takes. A paragraph that names no style, or a style the document
  lacks, has the default paragraph style, as in Word. A paragraph keeps its style in two
  bytes, not as a string, and the document keeps the names of the default paragraph
  style and of the styles its paragraphs name or its edits set, no others. See
  [ADR 0014](https://github.com/annexflow/docxee/blob/main/docs/adr/0014-styles-in-the-outline.md).
- **Leave hidden text out, and say so.** Text that Word does not show (`w:vanish` or
  `w:specVanish` on the run, its character, paragraph or table style, the document
  defaults) is not part of the text and cannot be searched or edited, and an edit may not
  span it; `has_hidden_text()` tells a caller it is there. The same holds for text in the
  code of a field. A program that reads
  documents for someone else then sees what that person sees, not instructions hidden
  from them. See [ADR 0002](https://github.com/annexflow/docxee/blob/main/docs/adr/0002-hidden-text.md).
- **See where changes are tracked.** The text is what Word shows with every tracked change
  accepted. `Block::has_tracked_changes` tells whether a block holds any, insertions,
  deletions and moves of text or changes of formatting, and `Document::has_tracked_changes`
  whether the document's body does. `Block::mark_change` tells whether a paragraph's mark
  was inserted, deleted or moved: a paragraph joined to the next one stays a block of its
  own until the change is accepted. See [ADR 0015](https://github.com/annexflow/docxee/blob/main/docs/adr/0015-tracked-changes.md).
- **Record replacements as tracked changes.** After `set_tracking` with a `Tracking`, an
  author and an optional date, `replace_text` deletes the fragment and inserts the new text
  as tracked changes that a person accepts or rejects in Word; inside the author's own
  insertion it replaces in place, as Word does. A fragment inside another author's change
  is refused, and so is every edit that cannot be recorded yet, rather than applied
  untracked. A new change takes an id above every id of the document.
  `word_tracks_changes` and `requires_tracked_changes` report what the document asks of
  Word, which docxee does not change. See [ADR 0015](https://github.com/annexflow/docxee/blob/main/docs/adr/0015-tracked-changes.md).
- **Extract text for search and language models.** `extract_text` writes the text of a
  document to any `io::Write` as it reads the main part, without opening a `Document`: the
  archive is borrowed, not copied, and memory does not grow with the length of the document.
  It grows, as opening's does, with the styles that say something about hiding rather than
  with how many styles there are, though when the default style of a kind says something,
  every style of that kind counts; with the relationships of the main part, the largest XML
  event and the longest paragraph; `extract_text` says how much. The package is checked and
  refused as opening refuses it. A paragraph is a line as above, so a document without
  tables reads exactly as `text()`; a table is a Markdown table whose cells keep their grid
  columns and whose first row is as wide as its grid, with a cell's paragraphs joined with
  `<br>`, its `|` escaped, and a nested table written into its cell. Text that Word does not
  show is left out and flagged: hidden text and field codes as everywhere else, and the text
  of a cell that a vertical merge covers. The text is at most seven times as long as the
  main part. `extract_text_to_string` appends to a `String`. See
  [ADR 0009](https://github.com/annexflow/docxee/blob/main/docs/adr/0009-streaming-text-extraction.md).
- **Walk and search lazily.** `blocks()` is an iterator, so `blocks().skip(n).take(m)` is
  one page of a long document; `find()` yields the paragraph and byte range of each
  occurrence, overlapping ones included.
- **Replace text inside a block, and nothing else.** The fragment may span several runs;
  the new text takes the formatting of the run where the fragment starts, and the text
  around it stays as written. The edit is refused with a typed error when the fragment is
  missing or occurs more than once. Use `replace_all` or `Edit::replace_all` to replace all
  non-overlapping matches in the block from left to right. A refusal leaves the whole
  block unchanged. Both operations refuse a fragment that would cut a
  field, a bookmark, a comment range, a permission range, a content control, a tracked
  change, a hyperlink, ruby, inline markup, a page break or alternate content. And it is
  refused when the fragment has content between its ends that is not text, such as a
  symbol, a picture, a formula or a note reference, since replacing would move that
  content, and when a `w:t` it touches holds anything but text, such as an XML comment,
  which writing the text anew would drop. An edit that would change the text anywhere
  else is refused as well. See
  [ADR 0003](https://github.com/annexflow/docxee/blob/main/docs/adr/0003-edits-refuse-what-they-would-move.md).
- **Fill empty paragraphs and cells.** `fill_text` writes text into a paragraph or a table
  cell that has none, such as a blank of a form or a cell of a table template, where
  `replace_text` has no fragment to find. The text goes into a new run at the end of the
  paragraph, a cell's first, formatted as the paragraph mark, as Word formats text typed
  there; tabs and line feeds become `w:tab` and `w:br`. Marks without text stay where they
  are, but a bookmark or permission range that starts and ends in the paragraph takes the
  text inside it, so a bookmarked blank names what fills it. A block with text, a table, a
  row, a content control and a cell that continues a merge are refused, and so are a cell
  whose insertion, deletion or change of merge is tracked (`w:cellIns`, `w:cellDel`,
  `w:cellMerge`), a cell of a row whose insertion or deletion is, a paragraph or cell that
  holds hidden text, a field, a link, a picture, alternate content or anything else its text
  does not show, and text the mark or the styles would hide. See
  [ADR 0010](https://github.com/annexflow/docxee/blob/main/docs/adr/0010-filling-empty-blocks.md).
- **Format a fragment, and only it.** `format_text` turns bold, italic, a single
  underline or strikethrough on or off for a fragment found as `replace_text` finds it.
  Runs are split only where the fragment starts or ends inside them, so the text outside
  it keeps its formatting, and every other property of a run stays. Formatting moves
  nothing, so bookmarks, comment ranges, hyperlinks and page breaks may lie inside the
  fragment. It is refused when the fragment would cross a field, a content control, a
  tracked change or ruby, lies in alternate content, or has hidden text or content that is
  not text between its ends.
- **Set paragraph styles by built-in name.** `set_paragraph_style` gives every paragraph of
  a block one of Word's built-in styles (`Title`, `heading 1` to `heading 9`, `Quote`,
  list styles and others). The style is found in `styles.xml` by its built-in name,
  whatever id a document made in another language gives it, or added there as a plain
  definition without rewriting the rest of the part, under an id that no style has and
  no paragraph names. A table, a name that two readers could take for different styles,
  a style that would hide or show text, and a paragraph whose properties are a tracked
  change, whose rejection would undo the style as well, are refused.
- **Insert and replace pictures.** `insert_picture` puts a PNG, JPEG or GIF file inline
  right after a fragment of text, sized from its header or to a width in points, with its
  description for screen readers. `replace_picture` swaps the file of a block's picture,
  counted as a reader sees them; the picture keeps its width, and only it changes, even
  when Word made one relationship serve several copies. The media part, its relationship
  and its content type are added by splicing; a media part nothing names anymore is left
  out of the saved file, with its `Override`. A picture that Word shows from a second
  file, such as an SVG version, is refused rather than half replaced.
- **Delete blocks whole.** `delete_block` takes out a paragraph, a table, a table row or a
  block-level content control with everything inside it, and saving leaves its bytes out
  of the main part. It is refused when the block holds one end of a bookmark, a
  permission range or a field, a comment, a tracked move or a section break, when it
  would leave the body, a cell or a content control empty, or the body or a cell ending
  with a table, and when it comes right after a paragraph whose mark is a tracked
  deletion or the source of a move, which accepting the change would join to another
  block. A block that lies wholly inside a range may go. See
  [ADR 0006](https://github.com/annexflow/docxee/blob/main/docs/adr/0006-blocks-deleted-whole.md).
- **Insert and delete table rows.** `insert_row` adds a row before or after a row, as Word's
  "Insert row" does: a copy of that row's and its cells' properties with one empty paragraph
  in each cell, taking the properties of the cell's first paragraph. Ids, tracked changes,
  section breaks and the conditional formats recorded for the row's own place are left out
  of the copy. A cell continues a vertical merge only where the merge runs through the
  place, and the row repeats as a header only among the table's leading header rows. The
  call returns the new row's address; its cells are filled with the edits that write text.
  `delete_block` deletes a row whole, and a merge the row was inside covers one row less. A
  row held by a row-level content control, such as a repeating section, the only row of a
  table, and an edit that would cut, end or join a vertical merge are refused. See
  [ADR 0012](https://github.com/annexflow/docxee/blob/main/docs/adr/0012-rows-inserted-and-deleted.md).
- **Write a new document from Markdown.** With the `markdown` feature,
  `Document::from_markdown` writes a document from CommonMark with tables and
  strikethrough and opens it for editing. Headings take Word's built-in heading styles,
  links to the web and to mail become hyperlinks, list markers are text, list items are
  indented and quotes carry a bar on their left; a picture becomes its description, and
  raw HTML other than an inline `<br>` stays text.
  The text is written straight into the main part as it is parsed, without a tree of
  its own. A text longer than the limit, or with tables the parser would pad with more
  empty cells than the text has bytes, is refused before it is parsed.
- **Insert blocks written from Markdown.** With the same feature, `insert_markdown` writes
  Markdown as blocks before or after a block, in the document's own styles: a paragraph
  takes the default style and a heading the document's `heading 1` to `heading 6`, found
  by its built-in name or added. Only inline formatting, the indent of lists and quotes
  and the bar of a quote are written on the text, and a table spans the width of what
  holds it. The blocks are numbered with the others of their container, and the call
  returns their addresses. An empty paragraph keeps a new table from touching another
  table or ending the body or a cell. The insertion is refused inside a complex field,
  right after a paragraph whose mark is a tracked deletion or the source of a move, which
  accepting the change would join to the new blocks, and where the document's styles
  would hide the new text. Saving writes the blocks at their place and every other byte
  as it was. See
  [ADR 0007](https://github.com/annexflow/docxee/blob/main/docs/adr/0007-blocks-inserted-from-markdown.md).
- **Apply batches against a revision.** `apply(revision, edits)` applies all edits or none,
  and refuses a batch planned against an older revision of the document, so addresses
  read earlier cannot land on blocks that moved. Every address of a batch names a block
  or row of that revision: deleting or inserting blocks or rows early in the batch does
  not renumber the ones that later edits name.
- **Report errors as stable codes.** Every error a call returns has a `code()` such as
  `fragment_ambiguous` or `cuts_bookmark` that never changes between releases, and a
  message that is complete on its own. An edit refusal names the block it is about.

## What it does not do

- Render, lay out or convert documents. There is no PDF output and no page model.
- Accept or reject tracked changes. Use Word to review them. With tracking enabled,
  docxee records text replacements and refuses other edits with `tracking_unsupported`.
- Read or edit headers, footers, footnotes, endnotes, comments or text boxes yet.
- Tell list items from other paragraphs: numbering (`w:numPr`) is not read yet.
- Create documents from scratch, other than from Markdown.
- Open encrypted documents, or XML parts that are not UTF-8.
- Validate a document against the OOXML schemas.

## Plan

Every kind of edit goes through one editing core
([ADR 0004](https://github.com/annexflow/docxee/blob/main/docs/adr/0004-one-editing-core.md)). Next, in order:

1. Tables: rows, cells, their text and simple properties. Rows have addresses, cells
   their place in the grid, and rows are inserted and deleted; editing cells comes next.
2. Extend tracking beyond text replacements and support accepting and rejecting changes
   ([ADR 0015](https://github.com/annexflow/docxee/blob/main/docs/adr/0015-tracked-changes.md)).

## Safety

The crate forbids unsafe code. It is meant to open untrusted uploads: the limits
are checked before the work they guard, and the hostile-input suite
(`tests/hostile`) opens ZIP bombs with lying headers, deep nesting, entity expansion,
attribute and namespace floods, fields left open over tens of thousands of paragraphs,
and packages built to be read differently by another reader, under an allocation cap
that aborts the test run if decompression or parsing outgrows it.
The same suite holds a large document to the size of its main part, and, with the
`markdown` feature, a new document to the length of its Markdown text: a text past the
limit, or with tables the parser would pad past its length, is refused before it is
parsed, the writer stops at the part limit, and no table, link or nesting makes the
output grow more than in proportion to the text, or the XML deeper. Inserting the
longest text the limits allow, a batch of five thousand insertions and one of three
thousand links stay within the same kind of cap and deadline, and so do two thousand rows
inserted in one batch, rows edited deep in a very large table under a long vertical merge,
and copies of a row of a hundred thousand cells under a root that declares as many
namespaces as Word's, or of a row whose thousand cells share a name of a mebibyte, each
within eight times the row's bytes and 400 bytes a cell. Extracting text refuses
every hostile package with the error opening gives, writes a large document, a row of a
hundred thousand cells and tables nested 64 deep under a cap of half a mebibyte, and
writes no more than seven times the markup of the shortest tables that ask for empty
cells. A batch of five thousand fills of table cells and one fill of a cell of twenty
thousand paragraphs apply within the same kind of deadline, a batch of seven thousand
fills in a shuffled order takes less than twice as long as in document order, and a batch
of fills holds a mebibyte of what it reads ahead however much it names.

## Development

```sh
cargo fmt --all -- --check
cargo clippy --all-targets --locked -- -D warnings
cargo clippy --all-targets --all-features --locked -- -D warnings
cargo test --all-features --locked
cargo deny --locked check
```

The round-trip tests also run over any directory of `.docx` files named by
`DOCXEE_CORPUS`, for documents whose licence keeps them out of this repository:

```sh
DOCXEE_CORPUS=~/docx-corpus cargo test --test editing roundtrip
```

`cargo run --example outline -- file.docx` prints the blocks of a document;
`cargo run --example extract -- file.docx` prints its extracted text;
`cargo run --example replace -- in.docx out.docx p2 "old" "new"` performs one replacement;
`cargo run --features markdown --example markdown -- in.md out.docx` writes a new document
from Markdown; `cargo run --release --example measure` measures time and memory of each
operation.

Fuzz targets for cargo-fuzz, on nightly, live in [fuzz](https://github.com/annexflow/docxee/blob/main/fuzz/README.md):
`cargo +nightly fuzz run open_bytes` after `fuzz/seed.sh`.

Why the crate is built this way, and what was tried first: [docs/adr](https://github.com/annexflow/docxee/tree/main/docs/adr/).

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/annexflow/docxee/blob/main/LICENSE-APACHE) or
[MIT license](https://github.com/annexflow/docxee/blob/main/LICENSE-MIT) at your option.

Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in this crate by you, as defined in the Apache-2.0 license, shall be dual
licensed as above, without any additional terms or conditions.
