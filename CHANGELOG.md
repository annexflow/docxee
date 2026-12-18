# Changelog

What each release of docxee changes for its users. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[semantic versioning](https://semver.org/): before 1.0, a minor release may break the API.

## Unreleased

## 0.1.1 - 2026-12-18

### Added

- `Document::replace_all` and `Edit::replace_all` replace all non-overlapping
  occurrences in a block atomically, including in tracking mode.

## 0.1.0 - 2026-12-17

### Added

- `Package` opens the ZIP container of a DOCX file within `Limits`, reads parts on demand
  and saves by copying every entry no edit replaced as it was stored.
- `Document` indexes the main part in one streaming pass. It lists blocks with their
  `Address`, kind and text, finds text with `find`, replaces text inside a block with
  `replace_text`, and applies batches of `Edit`s as one against a `Revision`.
- `format_text` and `Edit::format_text` turn bold, italic, a single underline or
  strikethrough on or off for a fragment of a block, given as a `Format`. Runs are split
  only where the fragment starts or ends inside them, and the text outside it keeps its
  formatting.
- `fill_text` and `Edit::fill_text` write text into an empty paragraph or table cell, in a
  run at the end of the paragraph formatted as its mark, or inside a bookmark or permission
  range that starts and ends there. A fill is refused with the codes `block_not_empty`,
  `empty_text`, `table_block`, `row_block`, `merged_cell` for a cell that continues a merge,
  `inside_boundary` and `changes_hidden_text`, and with a `cuts_*` code naming what else the
  paragraph or the cell holds, such as hidden text, a field, a link, a picture or alternate
  content, or a tracked change of the table's structure: the insertion, deletion or change
  of merge of the cell (`w:cellIns`, `w:cellDel`, `w:cellMerge`) or the insertion or
  deletion of its row (`w:ins`, `w:del`), as `cuts_tracked_change`. A batch reads the
  paragraphs its fills parse ahead, in the order of its fills and a mebibyte at a time, so
  that a batch that applies, in any order, reads no more of the main part than its fills
  alone.
- `set_paragraph_style` gives every paragraph of a block one of Word's built-in
  `ParagraphStyle`s, found in the styles part by its built-in name or added to it when
  missing; refusals have the codes `no_styles_part`, `style_conflict`, `table_block`,
  `changes_hidden_text` and, for a paragraph whose properties are a tracked change
  (`w:pPrChange`), `cuts_tracked_change`.
- `Block::style` gives a paragraph's style as a `BlockStyle`: its id, its name as the styles
  part writes it, and the `ParagraphStyle` of that name when the catalogue has one, which
  `set_paragraph_style` takes. A paragraph that names no style, or one the styles part
  lacks, has the default paragraph style, as in Word. `ParagraphStyle::from_name` finds a
  style of the catalogue by its name.
- Packages that two readers could read differently are refused, and so are edits that
  would cut a structure, move content that is not text or change text outside the
  fragment. A paragraph, table, content control, row or cell inside a tracked change
  between blocks, rows or cells (`w:ins`, `w:del`, `w:moveFrom`, `w:moveTo`), which the
  schema does not allow but Word shows, refuses the document when it opens and when its
  text is extracted, with `block_inside_change`.
- An edit that would make the saved file break the `Limits` the document was opened with
  is refused, so the file opens again under them.
- Hidden text and the code of fields are left out of the text and flagged by
  `has_hidden_text`.
- `Block::has_tracked_changes` tells whether a block holds tracked changes: text inserted,
  deleted or moved, formatting or properties changed, a paragraph's mark inserted, deleted
  or moved, and for a table, row, cell or content control the changes of its own markup,
  which leave with it when it is deleted. `Document::has_tracked_changes` counts those
  between blocks too, such as the range markers of a move. `Block::mark_change` gives what
  they record of a paragraph's mark as a `MarkChange`. The text stays what Word shows with
  every change accepted, and a paragraph whose mark is deleted stays a block of its own.
- `set_tracking` records later edits as tracked changes under a `Tracking`: an author,
  checked, and an optional date that docxee writes as given, reading no clock; a refused
  author or date is a `TrackingError` with the code `invalid_tracking`. While tracking,
  `replace_text` and `Edit::replace_text` wrap the runs of the fragment in a deletion and
  put the replacement after it, in a new run inside an insertion with the properties of
  the run where the fragment starts; inside an insertion of the same author the fragment
  is replaced in place. A fragment inside another author's change, or in a run whose
  formatting is a tracked change, is refused with `cuts_tracked_change`, one in ruby text
  with `cuts_ruby`, and every other edit with `tracking_unsupported` rather than applied
  untracked. A new change takes an id
  above every `w:id` of the main part and of its headers, footers, notes and comments, and
  a refused batch leaves later ids as they were. `word_tracks_changes` and
  `requires_tracked_changes` report what the settings part asks of Word, which docxee
  never changes; a document whose main part names two settings parts is refused when it
  opens, with `ambiguous_relationship`.
- `insert_picture` puts a PNG, JPEG or GIF `Picture` inline after a fragment of text, and
  `replace_picture` swaps the file behind a block's picture by its index, each with its
  media part, relationship and content type; both are also `Edit`s.
- `delete_block` and `Edit::delete_block` take out a paragraph, a table or a block-level
  content control whole. A deletion is refused with the codes `cell_block`,
  `required_block` and `section_break`, and with a `cuts_*` code when the block holds one
  end of a bookmark, a permission range or a field, a comment or a tracked move, or comes
  right after a paragraph whose mark is a tracked deletion or the source of a tracked
  move, which accepting the change would join to another block (`cuts_tracked_change`).
  Every address of a batch names a block of the revision the batch was planned against.
- With the `markdown` feature, `Document::from_markdown` and
  `Document::from_markdown_with_limits` write a new document from CommonMark with tables
  and strikethrough: headings in Word's built-in heading styles, hyperlinks to the web and
  to mail, list markers as text, quotes with a bar on their left, line breaks from an
  inline `<br>`, monospace code and tables with a repeating header.
  `Limits::max_markdown_bytes` bounds the text before it is parsed; a longer one is
  refused with the code `markdown_too_large`, and one whose tables the parser could pad
  with more empty cells than the text has bytes with `markdown_tables_too_sparse`.
- With the `markdown` feature, `insert_markdown` and `Edit::insert_markdown` write
  Markdown as blocks before or after a block, at a `Position`, in the document's own
  styles, and return the addresses of the new blocks. An insertion is refused with the
  codes `empty_markdown`, `markdown_insert_too_large`,
  `markdown_insert_tables_too_sparse`, `inside_boundary`, `changes_hidden_text` and
  `cell_block`, and with `cuts_tracked_change` right after a paragraph whose mark is a
  tracked deletion or the source of a tracked move. Every address of a batch still names
  a block of its base revision.
- Rows of tables have addresses such as `t1.r2` and are listed in the outline as
  `BlockKind::Row`, before their cells, with the text of their cells. Edits of text and
  paragraphs take a row's paragraphs as they take a cell's; `insert_markdown` refuses a
  row with the code `row_block`.
- `Block::grid` gives a cell's place in its table's grid as a `GridPlace`: its grid
  column, how many columns and rows it spans, and whether it continues a vertical merge
  from the cell above.
- `insert_row` and `Edit::insert_row` insert a row before or after a row, at a `Position`,
  and return its address: a copy of the row's and its cells' properties with one empty
  paragraph in each cell, without ids, tracked changes, section breaks or the conditional
  formats recorded for the row's place, written right where the row ends or starts. A
  namespace the row binds for its cells is declared once on the new row. A cell continues a
  vertical merge only where the merge runs through the place, and the row repeats as a
  header only among the table's leading header rows. `delete_block` deletes a row whole. Row
  edits are refused with the codes `not_a_row`, `wrapped_row` for a row held by a row-level
  content control or custom XML, `vertical_merge` for an edit that would cut, end or join a
  merge and `required_block` for the only row of a table, and otherwise as blocks are: a
  `cuts_*` code or `section_break` for a deletion. An insertion is also refused with
  `inside_boundary` inside a complex field, `malformed_block` for a row with no cell, with
  markup compatibility's attributes on its row, cell or paragraph elements or on custom XML
  or a content control around its cells or their first paragraphs, or whose copy would
  declare more bytes of namespaces than the row holds, and `unusable_part` for a new row
  past the document's limits. Every address of a batch names a row of its base revision.
- `extract_text` writes the text of a document to an `io::Write` in one streaming pass,
  without opening a `Document` or copying the archive, and `extract_text_to_string` appends
  it to a `String`. Paragraphs read as `Document::text` reads them, tables as Markdown rows
  whose cells keep the grid columns `Block::grid` gives, with nested tables inside their
  cell. Text that Word does not show, hidden text, field codes and cells a vertical merge
  covers, is left out and flagged by `Extracted::has_hidden_text`. A document is refused
  with the `OpenError` opening gives; a failing writer is `ExtractError::Write`, with the
  code `text_unwritable`.
- Every error a call returns has a stable `code()` and a message that is complete on its
  own.
