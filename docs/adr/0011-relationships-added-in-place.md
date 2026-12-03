# ADR 0011: A batch reads the relationships part once and splices its additions in

- **Status:** accepted
- **Date:** 2026-12-03

## Context

[ADR 0004](0004-one-editing-core.md) edits parts other than the main part whole: an edit
reads the part, writes its bytes anew and records the old bytes in the batch's journal.
For styles and content types an edit adds at most a few elements, once. The main part's
relationships are different: every link that `insert_markdown` writes and every picture
that `insert_picture` inserts adds one, and a batch has no limit on its edits.

Each of those edits read the relationships part, as the edits before it had left it,
wrote it again with one more element, and recorded the version it replaced. A batch of n
such edits copied and parsed the part n times while it grew, and its journal held every
version: ten thousand insertions of a link took 36 seconds and 7.9 GiB.

Three things must not change. A refused batch leaves the document as it was. An edit
reads what the batch has written so far, ids included, since a new relationship's id is
one no relationship has, and is refused when that breaks the limits on XML the document
was opened with, as any read of a part is. The saved part is the same, byte for byte, as
when each edit wrote it whole.

## Options considered

1. **Record a part's bytes only the first time a batch writes it.** Undoing that record
   restores the part, so later versions need none. The journal stops growing, but each
   edit still reads and copies the whole part: the time stays quadratic.
2. **Keep the new relationships in a list and write the part when it is saved or read.**
   Saving is cheap, but every edit reads the part to choose its ids, so every edit would
   write it anyway.
3. **Keep the parsed part on the document, for its whole life.** Separate calls would
   gain too. The document would hold the parse after the batch, a cache that every write
   and undo of the part must keep true across batches, and an undo record for each
   addition.
4. **Keep the parsed part in the batch's journal, and splice additions into the bytes the
   document holds.**

## Decision

Option 4, with the record of option 1.

- The first edit of a batch that reads the main part's relationships parses them and
  keeps the result in the journal (`Document::batch_relationships`). Later edits read it
  there, with the relationships earlier edits added.
- The first addition writes the part whole through `Document::set_part`, which records
  the bytes it had, and the journal notes that the batch has written it. A later addition
  splices its elements before the root's end tag in the bytes the document holds, after
  the same size checks, and records nothing (`Document::add_relationships`): undoing the
  first record restores the part.
- An addition reads its own elements as reading the part would, under the document's
  limits on XML (`PartXml::refusal`), and the journal keeps what that refuses. The next
  edit that reads the part from the journal is refused with it, as one reading the bytes
  is; the edit that added the elements is not, as it was not before.
- An edit that writes or removes the part whole, such as replacing a picture, drops what
  the journal keeps of it (`Journal::forget`), so the next addition reads the part again
  and records it again.
- The parse keeps the relationships, where each target is written and where the next
  element goes, not the part's bytes. When the first read decompressed the part from the
  package, the journal keeps those bytes until the first addition, which gives them to
  the document rather than decompress the part again; a batch that reads the part and
  adds nothing keeps them to its end. The journal, and all it keeps, ends with the batch.

A call outside a batch is a batch of one: it reads, writes and records the part as before.

## Consequences

- A batch that adds n relationships copies the part once. Each addition writes and reads
  its elements and moves the bytes after the root's end tag, which in a part as Word
  writes it are the end tag alone: ten thousand links take 92 ms and peak at 11 MiB
  ([docs/performance.md](../performance.md)). A part with a long tail after its root pays
  for it on every addition, as it paid for the whole part before: with 4 MiB of spaces
  there, the same links take 0.72 s.
- Reading the part during a batch, through `Document::part` or
  `Document::relationships`, sees every addition.
- Separate calls still read and write the part whole each time, as every edit of a part
  does. A caller adding many links does it in one batch.
- Picture batches no longer hold every version of the part. Each picture still read the
  drawing ids of every paragraph the batch edited and listed every part and relationship
  to name its file, until the batch kept those names as well
  ([ADR 0013](0013-picture-ids-kept-in-a-batch.md)).
