# ADR 0014: The outline reports each paragraph's style

- **Status:** accepted
- **Date:** 2026-12-03

## Context

A language model that reads a document through the outline sees each block's address and
text, and nothing that tells a heading from body text, a title from a list item. Word keeps
that in the paragraph style. A paragraph's `w:pStyle` names a style of the styles part by
its id (`w:styleId`). A document made in another language translates the ids of built-in
styles (`Überschrift2`) but not their names (`w:name`, `heading 2`), and a custom style has
whatever id and name its author gave it. `set_paragraph_style` takes a `ParagraphStyle`, of
a catalogue of some of Word's built-in styles, and finds the document's style by its name.

Four things constrain how the outline reports a style:

- **What Word shows.** A paragraph without a `w:pStyle`, or naming an id the styles part
  has no paragraph style of, has the default paragraph style. The index already resolves
  a paragraph's style that way for what it hides ([ADR 0002](0002-hidden-text.md)).
- **Memory.** Opening a 50,000-paragraph document holds 11.1 MiB, an entry of 48 bytes
  per paragraph besides its text ([docs/performance.md](../performance.md)). A string per
  paragraph, even a short one, adds 16 bytes and an allocation to each entry.
- **Two readers.** The index reads a paragraph as it streams by, and an edit reads it as a
  tree. They must agree on which `w:pStyle` counts, as they agree on text (rule 4 of
  `AGENTS.md`).
- **Edits.** `set_paragraph_style` changes styles and may add one to the styles part,
  `insert_markdown` writes headings, `insert_row` copies the paragraph properties of its
  template, any paragraph edit rewrites the paragraph, and a refused batch undoes all of
  it.

## Options considered

What to report:

1. **The id the paragraph names.** Cheap and exact, but a translated or custom id tells a
   reader little, and an id that names no style tells it something Word does not show.
2. **The name only.** Loses the id, which the markup and a person editing the styles go
   by.
3. **The id, the name and the `ParagraphStyle` of that name, of the style that applies.**

What a paragraph naming a missing style reports:

1. **The id as written, without a name.** It describes a style the reader does not see,
   and one that cannot be set.
2. **The default paragraph style, as Word shows it.** `None` only when there is neither:
   no styles part, or no default and no style of that id.

How the index keeps it:

1. **The resolved style, looked up while indexing.** The pass would take the styles' names
   besides what they hide, and so would extraction and the index of inserted blocks,
   which share it. The tree reads the id, so an edit would resolve it again, and
   comparing the two readings would compare resolutions rather than markup.
2. **The id as written, as a string in each paragraph:** 16 bytes and an allocation each.
3. **The position of the id in a list of the ids the document names, in a `u32`:** the
   paragraph grows from 48 to 56 bytes, 0.4 MiB on 50,000 paragraphs.
4. **The same position in a `u16`, in two bytes the paragraph had to spare.** More than
   65,534 distinct ids do not fit. Only a document built for it names that many, since
   Word writes ids of styles the document has; refusing such a document, or narrowing
   another field of the entry to make room, were the alternatives to keeping the
   positions that do not fit in a map by paragraph.
5. **A cache filled on the first walk of the outline.** Every edit that changes a style
   would have to invalidate it, batch undo included.

Where the names come from, and which are kept:

1. **The pass that reads what styles hide,** keeping the first name of every paragraph
   style beside what it collects. That pass keeps no style that says nothing about hiding
   ([ADR 0009](0009-streaming-text-extraction.md)); a name for each brings the cost of
   every style back, about 80 bytes a style, though a document's paragraphs name a few.
2. **A reading of the styles part once the main part is indexed,** for the names of the
   styles the paragraphs name and of the default paragraph style. Every open pays for
   another reading of the part, whether or not anyone asks for a style.
3. **A reading on the first `Block::style` that needs a name,** kept in a `OnceLock` as
   the styles that other parts reference are kept. Only a caller that asks pays for it,
   but `Block::style` takes `&self` and returns no error, so a reading that failed could
   only report no names, or panic. It would read the styles part as edits left it, every
   edit that adds a style or names another would have to update or reset what was read,
   and an accessor that otherwise costs a lookup would take the time of a reading once.

## Decision

Report the id, the name and the `ParagraphStyle` of that name, of the style that applies; a
missing or unknown id reports the default paragraph style. Keep the written id's position in
two spare bytes, and resolve it when a caller asks.

- `Block::style` returns a `BlockStyle` for a paragraph and `None` for tables, rows, cells
  and content controls. `BlockStyle::id` is the style's `w:styleId`, `BlockStyle::name` its
  first `w:name` as written, `None` without one, and `BlockStyle::builtin` the style of
  `ParagraphStyle`'s catalogue whose name it is, ignoring ASCII case, as
  `ParagraphStyle::from_name` reads it. That is the match `set_paragraph_style` requires of
  the style it finds, so a style read from one block can be set on another. The catalogue
  holds some of Word's built-in styles, so `builtin` is `None` for the others (`Body Text`,
  `toc 1`), and for aliases after a comma (`heading 1,H1`), spaces around the name and other
  languages' names (`Заголовок 1`). Setting it is still refused when the styles part has
  several styles of that name, or a style with several names (`style_conflict`).
- `BlockStyle` is `Copy`. Its fields are private, so it needs no `#[non_exhaustive]` to
  grow, but `Copy` is a promise to callers: taking it back breaks every caller that uses a
  style after passing it on. A field added later must therefore be `Copy` too, a string
  borrowed from the document or a plain value, never an owned `String` or `Vec`.
- The `w:pStyle` that counts is the first `w:pStyle` child of the `w:pPr` that is the
  paragraph's first child element, both matched by namespace, transitional or strict;
  without a `w:val`, the paragraph names no style. `ParagraphReader` and
  `ParagraphTree::style_id` read it alike, and it is the same element that decides what
  the paragraph's style hides.
- The style that applies is resolved as `Hiding` resolves it: of styles sharing an id, the
  last; a style without `w:type` is a paragraph style; the default is the first paragraph
  style that `w:default` turns on. Ids are compared exactly. Which style of an id applies,
  which default, and whether case counts are open questions (below).
- `StyleIds` keeps each id the paragraphs name once, in an interner of its own of the kind
  that keeps the ids of the styles part (`Names`), numbered from 1 in the order they are
  first named, 0 standing for none: an id costs its length and 13 to 19 bytes, up to twice
  that while the buffers grow. `Paragraph::style` holds the number in a `u16`; a number that
  does not fit is held as `u16::MAX`, and the number itself in a map by paragraph. A main
  part whose paragraphs name more ids than a `u32` numbers is refused as too large
  (`OpenError::PartTooLarge`, with how far it was read as the limit), as a styles part that
  names too many is, and an edit that would make them name one more is refused as breaking a
  limit (`EditError::UnusablePart`). Either takes a main part of tens of gigabytes.
  Extraction keeps no ids, so it reads such a part: the one exception to extraction refusing
  what opening refuses.
- Names are read once the main part is indexed, in a reading of the styles part of their own
  (`styles::read_names`): the first `w:name` of each paragraph style whose id `StyleIds`
  holds, and of the default paragraph style. `StyleNames` keeps them by id, with the
  default's id; no other style is kept, and a name is copied only for a style kept. The
  catalogue's style of a name is looked up when a caller asks. A name is kept whole, however
  long, as `BlockStyle::name` reports it. Opening pays for the reading, rather than the
  first call to `Block::style`: a part that fails it refuses the document as the first
  reading would, and an edit records only the style it names. Extraction reports no styles
  and does not take that reading; the readings of what styles hide read no names.
- Every paragraph edit reads the id again from the edited tree in
  `Document::edit_paragraph`, and its journal entry keeps the number it replaced, which
  undo restores. Only `set_paragraph_style` makes a paragraph name an id it did not name,
  and `insert_markdown` names its headings' styles through it: the style it finds by its
  name, or the definition it adds, is recorded in `StyleNames` with its name as the part
  writes it (`StyleNames::learn`), since the reading on open passed over styles that no
  paragraph named. Edits only add styles, so a record stays true. An undone batch leaves
  the record of a definition it added, which nothing reaches: no paragraph named the id,
  and the same style always gets the same free id. Inserted blocks and new rows, each
  read back by an index of its own, bring their ids into the document's list. A new row's
  paragraphs name what its template's first paragraphs name, so their names are recorded
  already.

List membership (`w:numPr`) is left for later. Whether a paragraph is a list item depends
on numbering properties that the paragraph style or its bases can carry, on a numbering
instance whose id 0 removes numbering, and on `numbering.xml` for whether the list is
bulleted or numbered. Reporting `w:numPr` as written would call a paragraph styled
`List Bullet` no list item, and reporting it right takes a reading of the numbering part.
The two bytes the paragraph had to spare now hold its style, so a level would also grow
the entry.

Extracted text stays as it is: `extract_text` does not mark headings with `#` or list
items with `-`. A document without tables extracts byte for byte as `Document::text`
reads it (rule 18 of `AGENTS.md`), and paragraph text is not escaped, so a body line that
starts with `#` would read as a heading. Whether extraction should mark headings, and how
it would escape such lines, is a question for the owner.

## Consequences

Measured on 2026-12-03 on an Apple M5 Pro with `examples/measure.rs`, built from this change
and from the change it builds on, which keeps of the styles part only what it says about
hiding (ADR 0009), and run alternately five to seven times, on its own documents and on
documents written by a script outside the repository. Times are the median run; other work
on the machine made single runs vary by a tenth and more.

- A `Paragraph` stays 48 bytes. On the 50,000-paragraph document of
  `examples/measure.rs`, whose paragraphs name no style, opening holds 11.1 MiB and peaks
  at 14.3 MiB before and after, in 126 ms before and 128 ms after. On a copy whose
  paragraphs each name one of six styles, a 41 MiB main part, it holds 11.1 MiB before
  and after and opens in 138 ms before and after. Walking that copy's outline of 65,000
  paragraphs and asking every block for its style takes 5.6 ms, against 2.9 ms for the
  walk alone, measured with a program outside the repository. `Block::style` costs one
  or two hash lookups and the comparison of the name with the catalogue's, and
  allocates nothing.
- A document whose paragraphs each name an id of their own holds each id once, in
  `StyleIds`: 50,000 paragraphs naming 50,000 ids hold 6.5 MiB after opening instead of 5.1,
  peak at 9.8 MiB instead of 8.3 and open in 28 ms instead of 24, and 100,000, of which
  34,466 do not fit in two bytes, hold 14.1 MiB instead of 10.3, peak at 20.5 MiB instead of
  16.4 and open in 58 ms instead of 48. A list of the ids beside a map from each id to its
  number, which holds every id twice, held 8.6 and 18.4 MiB. Only a document built for it
  names that many ids. The names of those ids cost nothing, as no style has them.
- The styles part costs the names of the styles in use and a second reading. A styles part
  of 200,000 named paragraph styles, 20.8 MB, whose 1,000 paragraphs name 1,000 of them,
  holds 0.2 MiB after opening instead of 0.1 and peaks at 0.4 MiB instead of 0.3; keeping
  every name, in the same reading, held 15.1 MiB and peaked at 16.4. Opening takes 178 ms
  instead of 79: the reading of names costs what the first reading does, about 200 MB of
  styles a second, a fraction of a millisecond for a styles part as Word writes it, of tens
  of kilobytes, and nothing measurable on the documents of `examples/measure.rs`. Extraction
  does not read names: on that part it peaks at 0.2 MiB and takes 81 ms, as before.
- A name kept costs its length, however long, up to the styles part: the names kept are
  distinct pieces of it, so the limit on a part's size (`Limits::max_part_bytes`) bounds
  them. 2,000 paragraphs that each name a style of a name of 10,000 bytes, a styles part of
  20.1 MB in a file of 48 KB, hold 19.4 MiB after opening instead of 0.2 and open in 31 ms
  instead of 10. Names are not cut short, since `BlockStyle::name` reports the name as the
  document writes it. Extraction reads no names: there it peaks at 0.3 MiB, as before.
- The list of ids only grows: an id no paragraph names anymore, after an edit or an
  undone batch, stays until the document is dropped. Edits add only the ids of styles
  they found or added, a few for each document.

## Open questions

Two questions for the owner, recorded without changing what docxee does. Either answer would
change the style the outline reports and what styles hide alike, since both resolve a
paragraph's style the same way.

- **Which of several styles sharing an id applies, and which of several defaults.** ECMA-376
  Part 1, §17.7.4.17, gives an id to the first style that has it and makes the last
  paragraph style that `w:default` turns on the default. docxee takes the last style of an
  id and the first default, here as in `Hiding`, and MS-WPE376 says that the last style of
  an id wins. What Word does has not been tried.
- **Whether ids are compared ignoring case.** The outline, like `Hiding`, matches a
  `w:pStyle` to a `w:styleId` exactly, while `set_paragraph_style` ignores ASCII case when
  it counts the styles that share the id of the style it found and when it picks a free id
  for a definition it adds (`free_id`, in `paragraph_style.rs`). If Word ignores case, a
  paragraph whose `w:pStyle` has `w:val="heading1"`, in a document whose style is
  `Heading1`, shows that heading, and the outline reports the default paragraph style.
