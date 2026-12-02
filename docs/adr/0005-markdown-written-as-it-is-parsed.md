# ADR 0005: Markdown is written into the main part as it is parsed

- **Status:** accepted
- **Date:** 2026-12-02

## Context

docxee's first consumer writes documents from Markdown that a language model produced,
and its users can steer that text. The plan in the README moves that writer into the
crate: first as a new document from Markdown, later as blocks inserted into an opened
one. The consumer's writer parsed the text with `pulldown-cmark` into a tree of blocks and
inlines, then wrote WordprocessingML from the tree.

Two measurements of `pulldown-cmark` 0.13.6, taken on 2026-12-02 in a release build on an
Apple M5 Pro, bound what any writer on top of it costs:

- Its first pass holds the structure of the whole text before the first event: about
  150 bytes per byte of text when nearly every character is markup (a mebibyte of
  `*a* `, of list items or of brackets), about 1.5 for prose.
- It pads a table row that is shorter than the header with empty cells, up to 262,144
  cells for each table, and it stops expanding reference links once the addresses it
  expanded reach the length of the text.

A third, taken on 2026-12-03 the same way, shows what the padding costs: the parser holds
the padded cells in its first pass, so sixty tables of 512 columns over 512 one-cell rows,
240 KiB of text, held 2.1 GiB before the first event.

The consumer's writer also padded every row to the header's width itself. A header of
20,000 columns over 20,000 one-cell rows, 160 KB of text, asked it for 400 million cells.

## Options considered

1. **Port the tree and the writer as they are.** The tree adds its own copy of the text
   and a node per inline on top of the parser's structure, and the writer recurses
   through it, so nesting has to be cut at a fixed depth.
2. **Write from the events as they come.** The writer holds the containers open around
   the current block (quotes, lists, items, one table row) and the paragraph being
   written, and nothing else.
3. **Another parser, or one of our own.** `comrak` builds a tree of the whole text as
   well, and a CommonMark parser of our own is a second product.

## Decision

Option 2, behind an optional `markdown` feature, so that a user who only edits documents
does not build the parser:

- **The writer streams.** Text goes into the open paragraph as it arrives, and text of
  one look shares a run, though the parser splits it at every character that could be
  markup. Quotes and list items are indentation, capped at eight levels, so the XML is as
  deep for a nested quote as for a plain paragraph and nothing recurses. A quoted
  paragraph also carries a grey bar on its left, so that a quote does not read as the
  rest of a list item.
- **A list marker is text** at the start of the item's first paragraph, `•` or the
  item's number, as the owner decided: it looks the same in every reader, and needs no
  numbering part.
- **A heading takes Word's built-in style** `heading 1` to `heading 6`, from the
  catalogue `set_paragraph_style` uses, so navigation panes and tables of contents find
  it and `set_paragraph_style` finds the style by its name later.
- **Markdown is text.** Raw HTML is written as text, except an inline `<br>`: models
  write it in table cells, where Markdown has no other way to break a line, and it
  becomes a line break. A picture is written as its description, and
  nothing the text names is loaded. Only `http`, `https` and `mailto` links become
  hyperlinks; an address past 2 KiB stays text, so the lookups of a text that uses one
  address many times stay linear whatever the parser expands. Characters XML 1.0 does not
  allow are left out.
- **A short row ends early.** A row with fewer cells than the grid says how many it
  leaves out (`w:gridAfter`) instead of being padded, so it costs no more than its text.
- **Limits run before the work.** `Limits::max_markdown_bytes`, 256 KiB by default, bounds
  the text before the parser's first pass. One pass over the lines bounds the cells the
  parser could pad tables with: each line that could be a delimiter row counts its
  columns for every line under it up to a blank line. A text whose bound passes its
  length in bytes, or 65,536 for a shorter text, is refused before parsing
  (`markdown_tables_too_sparse`). The main part and its relationships are held to
  `max_part_bytes` after every event, so the writer stops at the first event past the
  limit; the package is then opened under the same limits as any other.

The new document does not go through the editing core of
[ADR 0004](0004-one-editing-core.md): it writes a package from scratch rather than edit
one. Inserting blocks will run the same writer and splice its output through the core.

## Consequences

- Memory is the parser's first pass plus the XML written, and time is linear in the
  text. The hostile-input suite holds the cases above under its allocation cap.
- The bound on padding counts more cells than the parser adds: a row with several cells,
  a line in a quote after the table ended, or a delimiter row in a code block all count.
  A table a person writes stays far below it, since a row costs at least a few bytes of
  text and is padded by fewer cells than the header has columns. The parser's own cap is
  per table and cannot be lowered from outside.
- The limit on the text weighs the worst case against long texts. At 256 KiB, markup in
  every character costs the parser about 36 MiB, in line with what opening a large
  document costs, and prose of that length is 50 to 85 pages. The first default, 1 MiB,
  reached 181 MiB at peak. The longest answers a model gives can pass 256 KiB, in a
  script of two bytes a character such as Cyrillic; a caller that takes them, or trusts
  its text, raises the limit.
- A table inside a list item or quote is indented as a whole; one cell holds one
  paragraph, as GitHub's tables do.
- Word's numbering, footnotes, task lists and definition lists are not written. Each can
  come later without changing what is written today.
