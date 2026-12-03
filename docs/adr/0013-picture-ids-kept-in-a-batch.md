# ADR 0013: A batch keeps the names it gives pictures and follows its own edits

- **Status:** accepted
- **Date:** 2026-12-03

## Context

A picture that `insert_picture` adds takes three names, each the first one free:

- a media part `media/image<N>.<extension>` beside the main part, with the smallest `N`
  that no part, `Override` element or relationship of the main part uses;
- a relationship id `rId<N>`, with the smallest `N` above the largest that a reference of
  the main part names, which no relationship of the main part has;
- a drawing id, one more than the largest of the main part as edits left it and of the
  headers, footers, notes and comments that its relationships name.

Each insertion found them by reading what they depend on whole: the drawing ids of every
paragraph an edit had changed, every part name and every relationship.
[ADR 0011](0011-relationships-added-in-place.md) stopped a batch from copying the
relationships part for each picture, but each picture still read the rest, and a batch
edits one more paragraph and adds one more part and relationship with every picture. A
batch of n pictures was quadratic: 1,000 took 0.85 s, 4,000 took 13.9 s and 10,000 took
90 s, seven tenths of it in reading drawing ids.

What must not change: the names each picture takes, so that the saved package is the same
byte for byte; which edit a batch refuses and why; and that a refused batch leaves the
document as it was.

## Options considered

1. **Keep the names in the batch and drop them on every record, as ADR 0011 drops its
   parse on a write of the part.** Every insertion edits a paragraph and writes a part, so
   every insertion would drop them: nothing would be gained.
2. **Take one more than the largest number instead of the first free one.** Nothing would
   need a set of numbers in use, but a document with gaps in its numbers would get other
   names than it does now, in a batch and alone.
3. **Keep the names on the document, for its whole life.** Separate calls would gain too,
   but every write and undo of a part or a paragraph, in any batch, would have to keep
   them true: the cache ADR 0011 rejected for the relationships.
4. **Keep the names in the batch's journal, read each kind once, and follow what the
   batch records after that.**

## Decision

Option 4.

- The journal holds `PictureIds` (`src/document/picture/ids.rs`). Each kind of name is
  read from the document, as a call outside a batch reads it, the first time a picture of
  the batch needs it: the media numbers in use, the relationship numbers in use, and the
  largest drawing id with the largest of each edited paragraph.
- Before every later use, `PictureIds` follows what the batch did since: the records the
  journal gained (`Journal::since`), and the relationships and `Override` elements the
  batch added to the parts it keeps. What a record could add is noted; what it could free
  drops the kind of name it affects, which the next use reads again:
  - a paragraph an edit rewrote, or one a Markdown insertion added, is read for its
    drawing ids, which count instead of those it had; when it held the largest and holds
    less, the largest is read again;
  - a deleted block takes the edits of its paragraphs with it, and their drawing ids no
    longer count: when one of them held the largest, the largest is read again. A
    paragraph no edit changed counts through the index, which keeps the largest drawing
    id of the main part as opened, so deleting it frees nothing;
  - a part written notes its media number, and a part removed drops the media numbers; a
    header, footer, notes or comments part written drops the drawing ids;
  - the relationships part or the content types part written whole by the batch's first
    addition to it holds what it held and that addition, which the rules below note, so
    it drops nothing. The journal keeps where it recorded that write (`written_at`), to
    tell it from a write by another edit: the relationships part written whole by one
    drops every kind, the content types part written or removed by one drops the media
    numbers;
  - a relationship added notes its id and the media number of its target, and one of a
    header, footer, notes or comments drops the drawing ids;
  - an `Override` added notes the media number of the part it names.
- The content types part is kept as ADR 0011 keeps the main part's relationships: read once
  by the batch and kept in its journal (`Document::batch_content_types`), written whole by
  the first addition, which records the bytes it had, and spliced into after that
  (`Document::ensure_content_types`). `ContentTypes` answers for the `Default` and
  `Override` elements spliced in as it does for those it read, so that a picture asks for
  one only when a reading of the part would find none: the first element read for a part
  name or extension answers, even without a type, and one spliced in only when none was
  read. Unlike a relationship, an element added here cannot break the limits on XML: it has
  two attributes directly under the root, as the relationship that names the main part has
  at least, which every document that opens has read within them. Before, every picture that
  needed an element wrote the part whole and recorded the version it replaced.
- A kind of number is kept as the set of numbers in use and the point where the search
  for a free one stands. While the set is kept nothing frees a number, so the search
  never moves back. Numbers are compared as a name writes them, decimal with no leading
  zero: `image07` takes no number, as it took no name when names were compared as
  strings.
- `replace_picture` takes its names the same way. A copy of a picture that shares its
  relationship with other copies gets a relationship of its own, which is now spliced
  into the part as ADR 0011 splices links, instead of writing the part whole.
- The document keeps the sums the limits on parts are checked against (`Held`: the bytes
  held less those the archive declares for them, the parts added and the parts removed),
  updated as parts are written, removed and undone, so that writing a part during a batch
  no longer counts every part the batch wrote. It also keeps the name each part the
  archive lacks is held under, by that name in lower case (`added_names`), so that finding
  the name a part is kept under no longer goes through every part held.
- Like ADR 0011's parse, `PictureIds` and the content types part kept for the batch end
  with the journal: a refused batch undoes its records and keeps nothing, and a call
  outside a batch is a batch of one. `Held` and `added_names` live with the document.

## Consequences

- A batch of n pictures reads what names them once, then each picture's own paragraph:
  10,000 pictures take 0.59 s instead of 90 s. 4,000 pictures into a document whose
  content types give PNG files another type, each adding an `Override`, take 0.17 s and a
  peak of 9.6 MiB instead of 14.8 s and 558 MiB; 100 pictures into a document with 20
  headers of 50 KB each take 8 ms instead of 0.53 s; and 4,000 pictures each followed by
  the deletion of a paragraph without one take 0.43 s instead of 12.3 s
  ([docs/performance.md](../performance.md)).
- `PictureIds` holds an entry for each media number, relationship number and edited
  paragraph while the batch runs, and goes with the journal. What stays is `added_names`:
  two copies of the name of each part an edit added, for as long as the document holds the
  part. Measured with a program outside the repository, that is 128 to 148 bytes a picture,
  depending on where the doubling of the table falls: 0.14 MiB after 1,000 pictures,
  0.56 MiB after 4,000 and 1.2 MiB after 10,000. `Held` is three numbers.
- What still grows faster than the count is the editing core, which a batch of text
  replacements pays as well. The default limit on parts, 4,096, still holds a batch to
  about 4,000 pictures, since each adds one.
- Every rule above is a place a later change can break, silently: a name kept stale is a
  name taken twice. A new kind of record, or an edit that changes drawing ids, parts,
  `Override` elements or the main part's relationships without one, must be followed by
  `PictureIds` or drop what it affects. A unit test of `ids.rs` compares the kept names with
  names read afresh after each kind of record and checks that what should be kept is;
  `tests/editing/pictures.rs` compares batches with the same edits one at a time; and
  `tests/hostile/pictures.rs` applies 1,500 pictures within the suite's deadline, which took
  31 s before in an unoptimized build, and 1,500 that each add an `Override` within its
  budget, which writing the content types part whole for each would exceed.
- Some batches still read the document for each picture. Replacing a picture's file with
  one of another type writes the relationships part whole, so the next picture reads every
  name again, and removing the old file drops the media numbers; a new header, a story
  part written, or a deletion of the paragraph that holds the largest drawing id reads the
  drawing ids again. Each replacement also streams the main part to count the uses of its
  relationship and reads every relationships part to learn whether the old file is still
  named, as before: a batch of n replacements costs n readings of the document.
- A media name ignores the relationships of parts other than the main part, as it did
  before: when a header's relationships name `media/image2.png` and the package lacks it,
  the first picture inserted takes that name. Counting those targets would change the
  names pictures take, so it is left for a decision of its own.
