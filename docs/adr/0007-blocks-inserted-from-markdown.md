# ADR 0007: Blocks are inserted from Markdown in the document's styles, and saved where they stand

- **Status:** accepted
- **Date:** 2026-12-03

## Context

The first consumer's agent writes new text as Markdown. Inserting it into a document a
user uploaded is the first edit that adds blocks, and
[ADR 0004](0004-one-editing-core.md) asks that it keep what every edit keeps: untouched
paragraphs keep their bytes, the main part is never held whole, and a refused batch
leaves the block structure as it was. [ADR 0005](0005-markdown-written-as-it-is-parsed.md)
already writes Markdown as WordprocessingML for new documents. Five questions remain.

What the new blocks look like. A new document has docxee's own styles: Arial, headings of
its own definition. A document a user uploaded has its own fonts and headings, in its own
language.

Where the blocks live until the document is saved. They have no bytes in the original
main part, which saving streams.

What an address means. Inserted blocks are numbered with the others of their container,
and [ADR 0006](0006-blocks-deleted-whole.md) made every address of a batch name a block of
the batch's base revision.

What the place can hold. Word joins two tables that touch, and expects a paragraph at the
end of the body and of a cell. A place may lie inside a complex field that runs over
several paragraphs. A cell's table, or the document's defaults, may hide text. The
place's scope may bind `w` to another namespace, or `r` to none.

What the blocks may cost. A Markdown text can make tens of thousands of paragraphs.

## Options considered

For the look:

1. **docxee's own look, as in a new document.** The blocks would stand out in Arial in a
   document set in Times, with headings that navigation panes may not know.
2. **The document's own styles.** A paragraph takes the default paragraph style. A heading
   takes the document's style of the built-in name `heading N`, found and added as
   `set_paragraph_style` finds and adds it. What styles cannot say is written on the text.

For where the blocks live:

1. **Rewrite the main part when inserting.** That would hold the part whole, or stream it
   once for every insertion.
2. **Keep them in the outline as inserted blocks**, with their XML beside the index, as
   edited paragraphs are kept, and write them at their place when saving.

For addresses, in a batch:

1. **Blocks the batch inserts get addresses later edits can name.** That would contradict
   ADR 0006: a caller would have to number blocks the batch has not inserted yet.
2. **Addresses name blocks of the base revision**, as for deletions.

## Decision

Option 2 for each.

**The look.** A paragraph names no style. A heading names the document's `heading 1` to
`heading 6`, whatever id the document gives it, and a heading level the styles part lacks
gets Word's definition once. Only inline formatting is written on runs: bold, italic,
strikethrough, code in a monospace font, and the colour and underline of a link. The
indent of a list item or a quote and the bar of a quote are written on the paragraph,
since no built-in style says them. A table spans the width of what holds it, its columns
in equal shares, since the width of the page is not known: `5000` fiftieths of a per cent
in a transitional document, `100%` in a strict one. A strict document gets the strict
vocabulary throughout: `start` and `end` for the sides of indents, borders and
alignments, and strict relationship types. A paragraph's border keeps `left`, which the
strict schema still names so.

**Where the blocks live.** An inserted block sits in its container's outline with an
empty byte range at the offset of the original part where it is written. Its paragraphs
join the index with ids past the original ones, and their XML is kept as an edited
paragraph's is, so every edit reaches them through the one editing core. An inserted
table keeps its own markup around its cells' blocks. Saving copies the original bytes up
to an offset where blocks were inserted, writes them in outline order, and goes on.
Deleting an inserted block takes it out of the outline. Deleting an original block takes
out the blocks inserted inside it too. Undoing an insertion takes the blocks, their
paragraphs and the scope they declared back out.

The blocks are written by the writer of new documents and read back by the index's
streaming pass, wrapped in a document of their own. So their text and structure come
from the same reading as every other block's, and no block joins the outline until the
whole insertion has passed its checks; a refusal takes back the heading styles and
relationships it added.

**What the place can hold.** An empty paragraph goes between a new table and a table next
to it, and after a new table that would end the body or a cell. It is one of the blocks
returned, so the caller sees it. The insertion is refused:

- when the place lies inside a complex field (`inside_boundary`): the blocks would join
  its code or its result;
- when text of the blocks would be hidden (`changes_hidden_text`), in a cell whose table
  hides text or anywhere the default table style hides a new table's cells;
- when the address names a cell (`cell_block`), when the text writes no block
  (`empty_markdown`), and when the text is too long or its tables too sparse to parse
  within the document's limits (`markdown_insert_too_large`,
  `markdown_insert_tables_too_sparse`).

The blocks declare `w`, and `r` when they hold links, where the place's scope does not
bind them to the document's namespaces. A link's relationship takes an id past every id
of the relationships part and every reference of the main part.

**Addresses.** The insertion returns the addresses of the new blocks. In a batch, every
address names a block of the base revision. Blocks inserted next to one place keep the
batch's order: an insertion after a block goes after what the batch already inserted
there. Blocks inserted in one place share its offset, so a later batch finds an inserted
paragraph by its id and an inserted table by a serial number, not by the offset alone.

## Consequences

- Inserted text looks like the document around it, and its headings appear in navigation
  panes and tables of contents.
- The document holds an inserted block as XML until it is saved, about five times its XML
  with the index entries: 25 MiB for 87,000 one-letter paragraphs, the most the default
  limit on the text allows. Inserting costs about what writing a new document from the
  same text costs ([docs/performance.md](../performance.md)).
- The limits on nesting depth and attributes are checked on the blocks as written, not on
  the blocks in their place. The writer nests no deeper than a table in a cell, as for
  pictures.
- A block inserted in a batch can be edited only by a later batch or call.
