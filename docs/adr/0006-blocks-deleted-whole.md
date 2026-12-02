# ADR 0006: A block is deleted whole, and a batch addresses the revision it was planned on

- **Status:** accepted
- **Date:** 2026-12-03

## Context

[ADR 0004](0004-one-editing-core.md) left inserting and deleting blocks open. It asked
that such an edit keep what every edit keeps: untouched paragraphs keep their bytes, the
main part is never held whole, and a refused batch leaves the block structure as it was.
Deleting is the first edit that changes the block structure, and it raises two questions.

What a deletion may take out. A block can hold one end of something whose other end lies
outside it: a bookmark, a permission range, a complex field, a comment's range and the mark
its text is anchored to, the two halves of a tracked move. A paragraph can carry the
properties of the section it ends. And Word expects a paragraph at the end of a table cell
and of the body.

What an address means once an edit renumbers blocks. Addresses count the blocks of each
kind in their container, so after `p2` is deleted the old `p3` is `p2`. A caller, a
language model above all, plans a batch from one reading of the outline.

## Options considered

For what a deletion takes out:

1. **Repair what the deletion breaks.** Move a bookmark's end to a neighbouring block,
   merge the section's properties into the next paragraph, remove the comment from the
   comments part, add an empty paragraph after a table. Each repair guesses at what the
   author meant and changes content the caller did not name.
2. **Refuse, with a code that names what is in the way**, as
   [ADR 0003](0003-edits-refuse-what-they-would-move.md) refuses edits of text.

For addresses in a batch:

1. **Each address names a block as the edits before it left the document.** The caller
   renumbers by hand: a batch that deletes `p2` and then edits the old `p5` has to say
   `p4`, and a mistake lands on the wrong block without an error.
2. **Every address names a block of the revision the batch was planned against.**
3. **A stable id for every block in the public API.** A new concept for callers to carry,
   for a problem that only batches have.

## Decision

Option 2 for both.

A deletion takes out a paragraph, a table or a block-level content control with
everything inside it. Rows and cells belong to the table edits of the plan, so a cell's
address is refused (`cell_block`). Saving leaves the block's bytes out of the main part,
as it splices edited paragraphs in: the index records the byte range of tables and
content controls as it does of paragraphs. Edits and deletions inside the block are
dropped with it, so no two ranges the save splices overlap. What the block referred to,
such as media, notes and their relationships, stays in the package, where readers ignore
it; removing it would be a repair.

A deletion is refused:

- when the block holds one end of a bookmark, a permission range, a complex field or a
  tracked change of custom XML whose other end lies outside it (`cuts_bookmark`,
  `cuts_permission_range`, `cuts_field`, `cuts_tracked_change`). Only the block's own
  bytes are read, as they stream past: starts and ends are counted for each kind of range
  and their ids summed as keyed hashes, and field characters are counted as they nest. A
  block that lies wholly inside a range may go, such as a line of a table of contents,
  which lies in a field's result.
- when the block holds a comment's range or the mark its text is anchored to
  (`cuts_comment`), or either half of a tracked move (`cuts_tracked_change`). The
  comment's text and the move's other half lie outside the block, and the deletion would
  leave them without their anchor.
- when the block holds a section break (`section_break`): the section's page setup,
  headers and footers would be lost.
- when the block ends its container and the body, a cell or a content control would be
  left empty, or the body or a cell would end with a table (`required_block`). A content
  control may end with a table, unless it ends the body or a cell, which it then ends
  with its own last block. Only the deletion of a container's last block is checked, so
  a document that already ends with a table loses its other blocks freely.

A note reference may go with its block. The note stays in its part, unreferenced, and
readers show no note that nothing refers to.

In a batch that deletes, every address is first resolved on the base revision to an
anchor: the offset where the block's element starts in the original main part, which no
edit changes, and the cell an address names inside a table. Once a deletion has applied,
each later edit finds its block by its anchor and runs at the block's present address,
and a refusal names the address the caller gave. An edit of a block that an earlier edit
deleted, or of a block inside one, is refused as `no_such_block`. A batch without a
deletion resolves no anchors. Blocks that a batch inserts, the next step of the plan,
have no address in the base revision, so later edits of the same batch cannot name them.

## Consequences

- A caller plans a batch from one reading of the outline and sends it as it is.
- A deletion reads the main part up to the end of the block, as a paragraph edit reads up
  to its paragraph. Its memory does not grow with the block: a paragraph of fifty
  thousand bookmarks is checked in constant memory.
- Deleting what is refused here waits for edits that do it on purpose: a comment removed
  with its anchor, sections merged, rows and cells removed from a table, parts nothing
  refers to removed.
