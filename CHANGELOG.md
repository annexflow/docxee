# Changelog

What each release of docxee changes for its users. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and versions follow
[semantic versioning](https://semver.org/): before 1.0, a minor release may break the API.

## Unreleased

The first release, 0.1.0.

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
  fragment.
- An edit that would make the saved file break the `Limits` the document was opened with
  is refused, so the file opens again under them.
- Hidden text and the code of fields are left out of the text and flagged by
  `has_hidden_text`.
- `insert_picture` puts a PNG, JPEG or GIF `Picture` inline after a fragment of text, and
  `replace_picture` swaps the file behind a block's picture by its index, each with its
  media part, relationship and content type; both are also `Edit`s.
- `delete_block` and `Edit::delete_block` take out a paragraph, a table or a block-level
  content control whole. A deletion is refused with the codes `cell_block`,
  `required_block` and `section_break`, and with a `cuts_*` code when the block holds one
  end of a bookmark, a permission range or a field, a comment or a tracked move. Every
  address of a batch names a block of the revision the batch was planned against.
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
  `cell_block`. Every address of a batch still names a block of its base revision.
- Rows of tables have addresses such as `t1.r2` and are listed in the outline as
  `BlockKind::Row`, before their cells, with the text of their cells. Edits of text and
  paragraphs take a row's paragraphs as they take a cell's; `delete_block` and
  `insert_markdown` refuse a row with the code `row_block`.
- `Block::grid` gives a cell's place in its table's grid as a `GridPlace`: its grid
  column, how many columns and rows it spans, and whether it continues a vertical merge
  from the cell above.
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
