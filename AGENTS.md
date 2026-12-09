# Working on docxee

docxee is a public Rust library for lossless editing of DOCX files: an edit changes what it
touches and nothing else. It is licensed `MIT OR Apache-2.0` and published on crates.io from
0.1.0; publishing a release is the owner's decision, never part of a change. Its first
consumer is a backend where an AI agent edits documents users upload; nothing about that
application (storage, versions, plans, agent tools) belongs here.

`CLAUDE.md` is a symlink to this file and `.claude/` a symlink to `.agents/`. Everything in
the repository — code, comments, documentation, commit messages — is in English.

Start with the [README](README.md) (what the crate does and does not do, and the plan),
[ADR 0001](docs/adr/0001-xml-trees-of-touched-paragraphs.md) (why it indexes the main part and
parses only the paragraphs an edit touches),
[ADR 0003](docs/adr/0003-edits-refuse-what-they-would-move.md) (what an edit may change) and
[ADR 0004](docs/adr/0004-one-editing-core.md) (the one path every kind of edit takes). Time
and memory: [docs/performance.md](docs/performance.md).

## Local skills (`.agents/skills/`)

Load the skill before the matching action:

- [`style`](.agents/skills/style/SKILL.md) — before writing or editing Rust code.
- [`prose`](.agents/skills/prose/SKILL.md) — before writing or editing documentation.
- [`check`](.agents/skills/check/SKILL.md) — before finishing work or committing.
- [`commit`](.agents/skills/commit/SKILL.md) — before writing a commit message.
- [`pr`](.agents/skills/pr/SKILL.md) — before opening a pull request.

## Where things live

| Path | What it owns |
|---|---|
| `src/package.rs`, `src/package/` | the ZIP container: limits on open (`Directory`, the one reading of the archive directory), lazy reads through an `Archive` view of bytes a `Package` owns or a caller lends, raw copy on save, a written part in its place and a new one after the last entry; `directory.rs` reads the declared entry count and counts the directory records from the bytes |
| `src/xml.rs`, `src/xml/` | the streaming scanner (`scan.rs`: namespaces, depth, DTD, references, and the largest relationship id and `w:id` it met) and the serializer (`serialize.rs`) |
| `src/document.rs` | opening through the package relationships, saving by splicing edited paragraphs into the streamed main part, leaving deleted blocks out, writing inserted blocks at their offsets, and writing edited parts |
| `src/document/edit.rs`, `edit/read.rs` | the editing core: a paragraph read or edited through its tree with the checks every kind of edit shares, and the journal a batch undoes (`edit.rs`); reading paragraphs for edits, one at a time, a cell's in one pass, and a batch's fills' ahead a window at a time, in the order of its fills (`read.rs`) |
| `src/document/delete.rs` | deleting a block whole: what keeps a block from going (a range it cuts, a comment, a move, a section break, the paragraph a container ends with), read from the block's streamed bytes, and the block put back on undo ([ADR 0006](docs/adr/0006-blocks-deleted-whole.md)); the paragraph before a block deleted or inserted, whose mark the index flags ([ADR 0015](docs/adr/0015-tracked-changes.md), D23) |
| `src/document/insert.rs`, `insert/fragment.rs` | inserting blocks written from Markdown, behind the `markdown` feature: where they go and what keeps them out (`insert.rs`), and the blocks written in the document's styles, read back by the index and turned into inserted blocks (`fragment.rs`) ([ADR 0007](docs/adr/0007-blocks-inserted-from-markdown.md)) |
| `src/document/inserted.rs` | inserted blocks and rows in the outline: written at their offset when saving, and measured |
| `src/document/row.rs`, `src/document/row/` | rows inserted and deleted: the template read from the row's streamed bytes (`template.rs`), the copy without what belongs to the template alone (`copy.rs`), where a new row goes and its read-back (`insert.rs`), a row taken out whole (`delete.rs`), and the vertical merges and header rows both keep (`merge.rs`) ([ADR 0012](docs/adr/0012-rows-inserted-and-deleted.md)) |
| `src/document/parts.rs` | parts other than the main part, read and replaced, added or removed whole; the running sums the limits on parts are checked against (`Held`) and the names added parts are held under (`added_names`), both kept as parts are written, removed and undone ([ADR 0013](docs/adr/0013-picture-ids-kept-in-a-batch.md)) |
| `src/document/part_xml.rs`, `relationships.rs`, `content_types.rs` | the relationships and content types parts, read for their children and changed by splicing one element in or one value over; a batch reads the main part's relationships and the content types part once, keeps them in its journal and splices each later addition into the bytes the document holds ([ADR 0011](docs/adr/0011-relationships-added-in-place.md), [ADR 0013](docs/adr/0013-picture-ids-kept-in-a-batch.md)) |
| `src/document/picture.rs`, `src/document/picture/` | pictures: `Picture`, insertion after a fragment (`drawing.rs`: the run split and the drawing), finding a block's pictures as a reader sees them (`locate.rs`), replacing a picture's file (`replace.rs`); the names a new picture takes, which a batch keeps and follows (`ids.rs`) |
| `src/document/image_size.rs` | the size of a PNG, JPEG or GIF file read from its header, in EMU |
| `src/document/index.rs` | the one streaming pass: block structure, byte ranges and scopes of blocks and table rows, paragraph text, the style id each paragraph names, the tracked changes of each paragraph, of the own markup of each table, row, cell and content control and between blocks of the body, and what a fill needs to know of each cell's markup and its row's; the classification of elements and the paragraph reader that extraction shares |
| `src/document/grid.rs` | where a cell sits in its table's grid: `GridPlace`, the values of `w:gridBefore`, `w:gridSpan`, `w:vMerge` and `w:gridAfter`, which properties count and where each cell starts (`RowReader`, shared with extraction), and vertical merges counted in the streaming pass ([ADR 0008](docs/adr/0008-table-structure.md)) |
| `src/document/extract.rs`, `extract/lines.rs` | text extraction without opening a document: the package checked as opening checks it and the main part walked once with the index's classification, paragraph reader and row reader (`extract.rs`), and the text written as it is read, tables as Markdown rows cell by cell (`lines.rs`) ([ADR 0009](docs/adr/0009-streaming-text-extraction.md)) |
| `src/document/names.rs` | interned element and attribute names, and the rules both readings of a paragraph share: what hides text, how a field character moves between code and result; the fields open where each paragraph starts, stored as a tree |
| `src/document/changes.rs` | the tracked changes a paragraph holds, as both readings of it note them: the elements that record a change of content or of properties, by local name, and what a change of its mark records (`MarkChange`), kept by the index in one byte ([ADR 0015](docs/adr/0015-tracked-changes.md), D21) |
| `src/document/address.rs` | the address grammar `p1`, `t1.r2`, `t1.r2.c3`, `sdt1.p2` |
| `src/document/blocks.rs` | the lazy outline with rows before their cells, what an address points at, the container an edit changes, the refusal of a row or cell where whole blocks are taken or added, block text, which blocks hold tracked changes, search |
| `src/document/search.rs` | how a fragment is matched, the same for `find`, `replace_text` and `format_text`: the only occurrence in a block, overlapping occurrences, a carriage return as a line feed |
| `src/document/batch.rs`, `batch/anchor.rs` | revisions and atomic batches of edits; a block or row of the base revision found again after a deletion or an insertion |
| `src/document/styles.rs` | which styles hide text, read from `styles.xml`, and the rule for a run that both readers share; only a style that answers otherwise than an id naming no style is kept, with its `w:basedOn` chain resolved when the part ends, and the part is read again, up to the last of them, for styles that set nothing when the default style of their kind sets something; a part naming more ids than fit in 32 bits is refused as too large; once the main part is indexed, the names of the paragraph styles that paragraphs name and of the default (`read_names`) |
| `src/document/block_style.rs` | the style each paragraph of the outline reports: `BlockStyle`, the ids paragraphs name, stored once and kept by each paragraph in two bytes (`StyleIds`), with a main part naming more than fit in 32 bits refused as too large and an edit that would name one more refused, and the names of the paragraph styles that paragraphs name and of the default, learned too from the edits that name another (`StyleNames`) ([ADR 0014](docs/adr/0014-styles-in-the-outline.md)) |
| `src/document/paragraph.rs` | one paragraph as a tree: parse with inherited namespaces, text items, the tracked changes it holds, write back |
| `src/document/replace.rs`, `replace/tracked.rs` | text replacement and its refusals: what may lie between a fragment's ends (`replace.rs`); while tracking, the fragment's runs wrapped in a deletion and the replacement in an insertion after it, or the fragment replaced in place inside the author's own insertion (`tracked.rs`) |
| `src/document/fill.rs`, `fill/cell.rs` | filling an empty paragraph or cell: what an empty paragraph may hold, and the run written at its end or inside a bookmark or permission range that starts and ends there, formatted as the paragraph mark (`fill.rs`); merges on the way to the block and what a cell to fill holds besides its paragraphs, recorded for every cell by the streaming pass in the padding of its index entry (`cell.rs`) ([ADR 0010](docs/adr/0010-filling-empty-blocks.md)) |
| `src/document/format.rs` | formatting of a fragment and its refusals: what may lie between its ends, runs split at its ends (shared with tracked replacement), run properties in schema order |
| `src/document/tracking.rs` | tracking mode: `Tracking` and the checks of its author and date, `set_tracking`, the refusal of edits without a tracked form, the ids of new changes (above every `w:id` of the main part and of its stories, read once, then a counter the journal restores), and what the settings part asks of Word ([ADR 0015](docs/adr/0015-tracked-changes.md), D4 to D8) |
| `src/document/paragraph_style.rs` | paragraph styles by built-in name: the style found in or added to the styles part, `w:pStyle` set on a block's paragraphs, and the refusals |
| `src/document/builtin_styles.rs` | the catalogue of Word's built-in paragraph styles: names, usual ids and docxee's own definitions, for setting a style and for writing new documents |
| `src/markdown.rs`, `src/markdown/` | new documents from Markdown, behind the `markdown` feature: `Document::from_markdown` and the length limit; the writer that streams parser events into the main part (`writer.rs`), runs and their look (`run.rs`), tables row by row (`table.rs`), and the parts around the main part (`package.rs`) ([ADR 0005](docs/adr/0005-markdown-written-as-it-is-parsed.md)) |
| `src/error.rs`, `src/limits.rs` | public error types with their codes, and limits |
| `tests/editing/` | round trips, replacement, filling empty blocks (`fill.rs`), formatting (`format.rs`), paragraph styles (`styles.rs`) and the style the outline reports (`block_styles.rs`, held to an independent reading of the fixtures and the corpus), block structure, hidden text, content between a fragment's ends (`inline.rs`), pictures (`pictures.rs`, and what a picture edit must leave alone in `picture_edges.rs`), deleted blocks (`delete.rs`), new documents from Markdown (`markdown.rs`), inserted blocks (`insert.rs`), rows and the grid of cells (`tables.rs`), rows inserted and deleted (`rows.rs`), tracked changes the outline reports (`tracked.rs`), tracking mode and tracked replacement (`tracking.rs`), extracted text (`extract.rs`, held to what opening reads by `extract/expected.rs` over fixtures, the corpus and `extract/generated.rs`); `compare.rs` compares packages part by part |
| `tests/hostile/` | under an allocation cap: ZIP bombs, deep nesting, DTDs, a large document, a large deleted block, a long vertical merge, a million styles and the names of those in use, and large fills (`main.rs`), archives (`container.rs`), markup (`markup.rs`) and relationships (`relationships.rs`) that two readers could read differently, pictures that declare vast sizes or hide in large blocks (`pictures.rs`), rows of a hundred thousand cells copied under Word's namespaces, a name its cells share declared once and declarations that would multiply refused, thousands of new rows in a batch and rows deep in a very large merged table (`rows.rs`), Markdown that would outgrow its text, written or inserted (`markdown.rs`), and extraction refusing what opening refuses and writing large documents, rows and nesting in constant memory (`extract.rs`) |
| `fuzz/` | fuzz targets for cargo-fuzz, a crate and workspace of its own that the package leaves out: arbitrary bytes opened, their first paragraphs edited, a row inserted and deleted and their first empty blocks filled (`open_bytes`), the same for an arbitrary main part in a valid package (`open_main_part`), edits, fills and batches of the fixtures (`edits`) and Markdown (`markdown`); the checks they share, of a reading, a save and an edit (`src/lib.rs`) and corpora seeded from the fixtures (`seed.sh`) ([README](fuzz/README.md)) |
| `examples/measure.rs` | time and heap of each operation, extraction and rows inserted and deleted included, and of writing and inserting Markdown with the feature on ([docs/performance.md](docs/performance.md)) |
| `tests/fixtures/` | fixtures and how they were made ([README](tests/fixtures/README.md)); they ship in the package with the tests and examples |
| `CHANGELOG.md` | what each release changes for users |
| `docs/adr/` | why a decision was taken and what was rejected |
| `deny.toml` | dependency checks; every exception has a date and a reason |

## What must not break

1. **An untouched part is copied, never rewritten; an untouched paragraph keeps its bytes.**
   Saving copies compressed entries from the source archive and splices edited paragraphs
   into the original main part. Any change that decompresses and recompresses untouched
   parts, or reserializes paragraphs no edit changed, breaks the promise of the crate.
2. **An edited paragraph keeps everything the crate does not understand.** Unknown elements
   and attributes, namespace declarations and whitespace in `w:t` all survive. The
   round-trip suite rewrites every paragraph of the fixtures and compares every element,
   attribute, declaration and text event with an independent parser; it is the guard for
   this rule.
3. **No whole main part in memory, and no tree of one.** The main part is indexed straight
   from the decompressor; only the paragraph an edit changes becomes a tree. Other parts
   an edit changes (styles, relationships, content types, media) are held whole. A tree takes about
   fifteen times the XML it holds; the large-document test in `tests/hostile` caps memory
   at the size of the part and fails if either comes back.
4. **The streamed text and the tree text read a paragraph the same way, and so its style
   and tracked changes.** Fragments are found in the index and cut in the tree; both follow
   `names::hides_text`, and a unit test in `index.rs` compares them on the fixture. The
   `w:pStyle` that counts is the first of a `w:pPr` that is the paragraph's first child,
   by namespace, in `ParagraphReader` and `ParagraphTree::style_id` alike: it decides
   what the paragraph's style hides and which style the outline reports. Every
   paragraph edit reads it again from the tree (`Document::edit_paragraph`) and its
   journal entry restores it, so an edit that writes `w:pPr` shows in the outline. A
   second unit test in `index.rs` compares the two readings where markup puts
   `w:pStyle` elsewhere ([ADR 0014](docs/adr/0014-styles-in-the-outline.md)). Both
   readers note every element of the paragraph by `changes.rs`, in the subtrees the text
   skips too, and take its mark from the same `w:rPr`, the first of that `w:pPr`; an edit
   reads the flags again from the tree and its journal entry restores them, and the unit
   tests in `index.rs` compare them ([ADR 0015](docs/adr/0015-tracked-changes.md), D21).
5. **Limits run before the work they guard.** Sizes are read from the archive directory
   before decompression, the entry count from the end records before the ZIP reader
   parses the directory, reading stops one byte past the declared size, and the scanner
   checks depth, DTDs, attribute counts, attributes and references before anything is
   built from a part. An edit keeps the document within the limits it was opened with,
   so that the saved file opens again.
6. **A refused edit changes nothing, and a refused batch neither.** A paragraph edit goes
   through `Document::edit_paragraph`, which writes nothing until every check passed; the
   tree is discarded on refusal. A batch records what each edit overwrote or deleted,
   paragraphs, parts, blocks and rows, deleted or inserted, alike, and where the ids of
   new tracked changes went on from, and undoes it, latest first, when a later edit is
   refused; a public edit method is a batch of one
   (`Document::run_alone`). A relationships part is recorded when the batch first writes it
   whole; relationships the batch adds after that are spliced into it and need no record of
   their own ([ADR 0011](docs/adr/0011-relationships-added-in-place.md)). The revision moves
   only when the whole edit or batch applied. What the core leaves to each kind of edit is
   listed in [ADR 0004](docs/adr/0004-one-editing-core.md).
7. **The serializer writes tab, line feed and carriage return in attributes, and carriage
   return in text, as character references.** Written literally, a parser reads spaces.
8. **Hidden text stays hidden.** Runs hidden by `w:vanish` or `w:specVanish`, their
   character, paragraph or table style, or the document defaults, and text in the code of
   a complex field, are left out of every text, search and edit, and an edit may not span
   them, in the index and in the paragraph tree alike ([ADR 0002](docs/adr/0002-hidden-text.md)).
   The index records the fields open where each paragraph starts, because a field's code
   can run on into the next paragraph. Attributes count by namespace,
   properties only as the first child of their paragraph or run, and nothing inside a
   property element is read: `tests/editing/hidden.rs` holds the tricks that must not
   reveal hidden text. A program reading for someone else must not see what that person
   cannot.
9. **Error codes are a contract.** `code()` strings never change once released; the test
   in `error.rs` lists them all, and its matches without a wildcard stop a new variant
   from compiling until it is listed.
10. **What docxee reads is what Word reads, or the package is refused.** Where two readers
    could disagree — a name repeated in the archive, records past the declared count, two
    relationships of a kind there is one of, a target that names no part, a declared
    encoding other than UTF-8, a second byte order mark, text outside the root, a block
    inside a tracked change between blocks — docxee refuses instead of picking one
    reading. Relationship types are compared whole. The
    cases live in `tests/hostile`; a check that accepts one of them again lets a document
    show the person one thing and the program another.
11. **An edit changes the text it names and nothing else.** Content between a fragment's
    ends that is not text refuses the edit instead of moving after the new text, the text
    around the fragment in a reused `w:t` is kept as written, and an edited paragraph that
    would not read as the edit says (for a replacement, before + replacement + after; for
    formatting, the text as it was) is refused
    ([ADR 0003](docs/adr/0003-edits-refuse-what-they-would-move.md)). A new kind of inline
    element is refused by default; making it pass is a decision, with a test in
    `tests/editing/inline.rs` (for formatting, in `tests/editing/format.rs`). A fill puts
    its run after the marks of an empty paragraph, or inside a bookmark or permission
    range that starts and ends there, so it moves nothing either (rule 19).
12. **A style is found by its name, and adding one changes nothing else.** A built-in
    style is looked up by `w:name`, ignoring ASCII case, never by `w:styleId`, which
    documents made in other languages translate (`Überschrift1`); a name that two readers
    could take for different styles is refused. A definition docxee adds is spliced in
    as bytes before the end of the styles part's root, takes an id that no style has or
    names and no part refers to (a paragraph naming a missing style would take it), and
    hides what an unknown id hid while indexing. Otherwise the index, which
    read the styles on open, and a reader of the saved file would see different text
    ([ADR 0004](docs/adr/0004-one-editing-core.md)); `tests/editing/styles.rs` holds the
    cases. The outline reports a style's first `w:name` as written, and its
    `ParagraphStyle` only for the exact name, ignoring ASCII case, that this lookup takes
    (`ParagraphStyle::from_name`); the outline read on open only the names of the
    styles that paragraphs named, so the style found by its name, or the definition
    docxee adds, is recorded with its name (`StyleNames::learn`)
    ([ADR 0014](docs/adr/0014-styles-in-the-outline.md)).
13. **A picture edit changes that picture and nothing else.** A relationship that other
    content of the main part uses is never pointed elsewhere, a new relationship's id is
    one that no reference of the main part names, even a broken one, a media part that
    another relationship names is never overwritten, and a new drawing's id is larger than
    every drawing id of the main part, its headers, footers, notes and comments. A picture
    whose blip names a second file, such as an SVG version, is not replaced. Word gives
    copies of one picture one relationship, and refuses a document whose drawing ids
    repeat. A batch reads those names once, keeps them in its journal and follows every
    record it gains ([ADR 0013](docs/adr/0013-picture-ids-kept-in-a-batch.md)): a new kind
    of record, or an edit that changes drawing ids, parts, `Override` elements or the main
    part's relationships without one, is followed in `src/document/picture/ids.rs` or
    drops what it affects, or a name is taken twice. `tests/editing/pictures.rs` and
    `tests/editing/picture_edges.rs` hold the cases.
14. **Markdown is text, and costs what its text costs.** Raw HTML and anything that looks
    like markup is written as escaped text, never as XML, and only an inline `<br>`
    becomes a line break; only `http`, `https` and `mailto` links become hyperlinks;
    nothing a text names is loaded. Before the text is parsed, its length is bounded by
    `Limits::max_markdown_bytes` and the empty cells the parser could pad its tables with
    by its length (`src/markdown/padding.rs`). The writer holds no tree of its own and
    stops at the first event past the part limit, nesting is indentation rather than
    deeper XML, and a short table row ends early instead of being padded
    ([ADR 0005](docs/adr/0005-markdown-written-as-it-is-parsed.md)).
    `tests/editing/markdown.rs` and `tests/hostile/markdown.rs` hold the cases.
15. **A deletion takes out a whole block, or nothing.** A paragraph, table or block-level
    content control leaves the main part with everything inside it, and no byte outside
    it changes. A block that holds one end of a bookmark, a permission range or a field, a
    comment, a tracked move or a section break is refused rather than repaired, and so is
    a deletion that would leave the body, a cell or a content control empty, or the body
    or a cell ending with a table, or that comes right after a paragraph whose mark is a
    tracked deletion or the source of a move, which accepting the change would join to
    another block ([ADR 0015](docs/adr/0015-tracked-changes.md), D23). The block's
    markup is read as it streams past, in constant memory, and the mark of the paragraph
    before it is looked up in the index. In a batch every address names a block of the
    base revision, found again by where its element starts in the original part
    ([ADR 0006](docs/adr/0006-blocks-deleted-whole.md)). A row goes under the same
    refusals and those of rule 20. `tests/editing/delete.rs` holds the cases.
16. **An insertion adds its blocks at one place and changes no other byte.** The saved
    main part is the original with the new blocks written where they stand; the blocks
    are read back by the index's own pass before anything of them reaches the document,
    and they declare the prefixes their place does not bind. A new table never touches a
    table or ends the body or a cell; a place inside a complex field or right after a
    paragraph whose mark is a tracked deletion or the source of a move (rule 15), and text
    the styles would hide, are refused; and a link's relationship id is one no reference
    of the main part names. In a batch, blocks inserted at one place keep the batch's
    order and are found again by their identity, not their shared offset
    ([ADR 0007](docs/adr/0007-blocks-inserted-from-markdown.md)).
    `tests/editing/insert.rs` holds the cases.
17. **A cell's address counts `w:tc` elements, and its place in the grid is told beside
    it.** `c` never counts grid columns, so every `w:tc` has one address found from the
    markup alone. `Block::grid` gives the grid column, the spans and whether the cell
    continues the one above, read in the streaming pass from the first `w:trPr` and
    `w:tcPr` by namespace, one step per cell: a continuation joins the cell starting at
    its grid column in the row above, as Word joins it. A row is a block of the outline
    that holds no blocks of its own: edits of text and paragraphs take its cells'
    paragraphs, `delete_block` takes it whole (rule 20), and `insert_markdown` refuses it
    (`row_block`)
    ([ADR 0008](docs/adr/0008-table-structure.md)). `tests/editing/tables.rs` and the long
    vertical merge in `tests/hostile/main.rs` hold the cases.
18. **Extracted text is what opening reads, and extraction refuses what opening
    refuses.** A document without tables extracts byte for byte as `Document::text`
    reads it, and every cell of a table stands at the grid column `Block::grid` gives:
    the pass shares the index's classification, paragraph reader and `RowReader`, so
    hidden text, field codes, deleted text and the properties that place a cell are read
    the same way, and a change to what the index reads as a block, a row or a cell is
    made in both loops. The package goes through the same `Directory::read`,
    relationships, styles and length check, and is refused with the same `OpenError`,
    but for a main part whose paragraphs name more distinct style ids than fit in 32
    bits: only opening numbers them, so only opening refuses it. Of the main part the
    pass holds the paragraph and the XML event being read, never a row; the styles part
    and the main part's relationships cost it what they cost
    opening, but for the names of the styles in use, which only opening reads. The
    styles part costs what its styles say about hiding, not how many there are: while it
    is read, the ids of the styles that set `w:vanish` or name a base and of the bases
    they name, and for the whole pass, each style whose answer differs from what an id
    naming no style gets. A style that sets nothing and names no base costs nothing,
    unless the default style of its kind sets something: then every such style of that
    kind is kept, and the part is read a second time, up to the last of them. A million
    styles that say nothing are opened and extracted under a quarter of a mebibyte in
    `tests/hostile/main.rs`, where keeping every style took 203 MiB, and fifty thousand
    are read once or twice within its deadline
    ([docs/performance.md](docs/performance.md)). A row writes at most 63 empty cells,
    only before a cell they keep in its column or to make the first row as wide as
    `w:tblGrid`, so the text is at most seven times the main part; a new way of writing
    empty cells needs its shortest form in the hostile test. The text of a cell that a
    vertical merge covers is left out and flagged as hidden
    ([ADR 0009](docs/adr/0009-streaming-text-extraction.md)). `tests/editing/extract.rs`
    holds the text to the one built from the opened document (`extract/expected.rs`) over
    the fixtures, the corpus and generated documents (`extract/generated.rs`), broken
    ones included; `tests/hostile/extract.rs` holds the refusals, the memory cap and the
    output bound.
19. **A fill writes only into what is empty, and only where Word shows the text.** Empty is
    read from the markup, not from the outline's text: a paragraph from its tree, and a
    cell's own children, its properties and its row's by the streaming pass, which records
    what a fill needs in the padding of the cell's index entry, so that a fill reads no
    bytes of the cell. Content a block's text does not show, such as hidden text, a picture,
    alternate content or an imported document, refuses the fill, and so does a cell that
    continues a merge, vertically or by `w:hMerge`, or whose insertion, deletion or change
    of merge is tracked, or whose row's insertion or deletion is, with every block inside
    it. A fill reads a cell's paragraphs in one pass over the main part, and a batch the
    paragraphs its fills parse ahead, in the order of its fills and a mebibyte at a time, so
    that a batch that applies, in any order, reads no more of the part than its fills alone
    ([ADR 0010](docs/adr/0010-filling-empty-blocks.md)). `tests/editing/fill.rs` holds the
    cases, and `tests/hostile/main.rs` large cells and batches of fills, shuffled ones
    included.
20. **A new row is an empty copy of its template, and a row edit keeps the table's merges.**
    A new row takes the template's row, cell and first paragraph properties and one empty
    paragraph per cell, and leaves out the attributes of `w:tr`, `w:tc` and `w:p` (ids such
    as `w14:paraId`), tracked changes, a section break, `w:cnfStyle`, `mc:AlternateContent`,
    `w:hMerge` and the template's `w:vMerge`; the rest of the properties is copied as
    written, streamed into one string without a tree or the bindings in scope, so a copy
    costs what the row's bytes and cells cost. Each prefix keeps its meaning, the default
    namespace included, edited paragraph or not: a namespace the row binds for its cells is
    declared once on the new `w:tr`, all a copy declares is held to the row's bytes, and
    markup compatibility's attributes on an element the copy leaves out are refused
    (`malformed_block`). It is written where the template ends or starts, so where it lands
    depends only on its address and position, and a table's rows keep the order of their
    offsets.
    A new cell continues a merge only where the merge runs from the row above into the
    row below; an insertion or deletion that would cut, end or join a merge otherwise is
    refused (`vertical_merge`), and so is a row held by a row-level content control or
    custom XML (`wrapped_row`) and the only row of a table (`required_block`). A new row
    repeats as a header only when the row below it and every row above do. The row is
    read back by the index's own pass before it reaches the document. It holds nothing
    but properties and empty paragraphs, so an edit that refuses content it does not know
    has nothing in it to refuse; a continuation is told by `Block::grid`, not by its
    bytes ([ADR 0012](docs/adr/0012-rows-inserted-and-deleted.md)).
    `tests/editing/rows.rs` and `tests/hostile/rows.rs` hold the cases.
21. **While tracking, an edit is recorded as a tracked change, or refused.** An edit that
    has no tracked form calls `Document::refuse_while_tracking` before anything else and
    is refused with `tracking_unsupported`, never applied untracked. A tracked
    replacement refuses what the untracked one refuses, and also a fragment inside a
    change that is not the tracking author's own insertion or in a run whose formatting is
    a tracked change (`cuts_tracked_change`). `w:del` and `w:ins` wrap runs, with the
    empty proofing marks and comments between them, inside the paragraph or a wrapper
    docxee knows to hold them, never around a hyperlink, a field or a content control;
    runs under different parents, ruby text and wrappers docxee does not know are
    refused, so that no text stays live in a deletion. The text of a deleted run is
    `w:delText`. A new change takes its id from
    `Document::new_change_ids`: above every `w:id` of the main part, which the scanner
    records while indexing, and of the headers, footers, notes and comments its
    relationships name, read once; `Document::keep_change_ids` records the counter, so a
    refused batch leaves later ids as they were. An edit that writes a `w:id` any other
    way could repeat one. A run docxee writes carries no `w:rsid*`, and the settings part
    is read, never changed ([ADR 0015](docs/adr/0015-tracked-changes.md), D4 to D10).
    `tests/editing/tracking.rs` holds the cases.

## Rules for changes

- Public API is semver: public enums and structs that may grow are `#[non_exhaustive]`, and
  so is every variant with fields; a foreign type does not appear in a public signature or
  a public trait implementation (`ArchiveError` wraps `zip`'s error and converts from
  nothing). A derive is a promise too: a public error derives at most `Clone` and
  `PartialEq`, which a later variant can still keep.
- Errors are typed and say what was refused and where (part name, block address). A
  message is complete on its own: an error that wraps another includes its message and
  returns no `source()`, so a reporter that walks the chain prints each message once.
- A change that users see adds a line under "Unreleased" in `CHANGELOG.md`.
- A release is a pull request that moves the "Unreleased" lines under a heading with the
  version and the date, and bumps `version` in `Cargo.toml` when it changes. After the
  merge the owner tags the merge commit `v<version>` and runs `cargo publish`.
- Before adding or updating a dependency, check the current version on crates.io rather than
  relying on memory. `zip` stays `default-features = false` with the deflate codec only.
- Unsafe code is forbidden (`[lints.rust] unsafe_code = "forbid"`).
- Keep unrelated changes of other people intact; add dependencies only for the task at hand.

## Verification

Run the [`check`](.agents/skills/check/SKILL.md) skill before finishing. CI
(`.github/workflows/ci.yml`) runs formatting, clippy with `-D warnings` with the default
features and with all of them, tests on Linux, macOS and Windows with all features (the
README's example among the doc tests), docs, `cargo deny`, a build with the minimum
supported Rust version, the tests of the crate as it would be published, unpacked
from `cargo package`, and, on nightly, a build of the fuzz targets and a minute of each.
