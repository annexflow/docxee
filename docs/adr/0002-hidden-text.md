# ADR 0002: Hidden text is left out and flagged

- **Status:** accepted
- **Date:** 2026-12-02

## Context

docxee is read by programs that act for a person, such as an assistant that edits a
contract on request. Word hides text formatted with `w:vanish`, directly on a run, through
its character style or through its paragraph's style. The person does not see that text;
a program reading raw `w:t` content does. Hidden text is therefore a channel for
instructions the person cannot see and did not write, and an edit could also change text
the person cannot check.

## Options considered

1. **Include hidden text, as before.** Simple, and faithful to the bytes, but the reading
   program sees more than the person, which is exactly the problem.
2. **Include hidden text with inline markers.** The program could tell hidden from shown,
   but every consumer must handle the markers correctly, and one that forgets passes the
   hidden text on as if it were shown.
3. **Leave hidden text out and flag it.** Text, search and edits see what Word shows;
   `Block::has_hidden_text` and `Document::has_hidden_text` tell the program that something
   was left out, so it can warn the person.

## Decision

Option 3. A run with `w:specVanish` is hidden. Otherwise it is hidden by the first of these
that says anything: its own `w:vanish`, its character style, its paragraph's style, its
table's style, the document defaults. Style values follow `w:basedOn`; a style without a
type is a paragraph style; a paragraph without a style, or naming one that does not exist,
has the default paragraph style, and a table likewise has the default table style.
`w:val="0"`, `"false"` and `"off"` turn hiding off; any other value turns it on.

Some details decide whether hidden text can be smuggled past a reader:

- Attributes count by namespace: `w:val` is a `val` attribute in the WordprocessingML
  namespace, not any attribute whose local name is `val`.
- Properties count only where the schema puts them, as the first child of the paragraph
  (`w:pPr`) or the run (`w:rPr`), and nothing nested inside a property element is read.
  The streaming index and the paragraph tree follow the same rules, so they cannot read a
  paragraph differently.
- `w:vanish` in a paragraph's own run properties hides only the paragraph mark and is
  ignored, as is the old formatting kept in `w:rPrChange`.
- The styles part is found as a reader of relationships finds it: the relationship type
  is compared whole, and the target is a URI, so a fragment is dropped and each segment's
  `%XX` escapes are decoded. A second styles relationship, a target that names no part
  (an escaped separator, an empty segment, `..` above the root), and a styles part that is
  named but missing or malformed refuse the document.

## Consequences

- Hidden text cannot be found, searched or replaced, and a replacement whose fragment has
  hidden text between its ends is refused (`cuts_hidden_text`): the visible text around
  it would move while the hidden text stayed in place.
- `w:vanish` is a toggle property in OOXML: a character style turning it on over a
  paragraph style that turns it on cancels out, and Word shows that text. docxee reads it
  as a plain switch and hides it, which errs on the safe side.
- A table style that hides text in any conditional part (first row, banded columns) counts
  as hiding all of its table's text: working out which cells a part covers is left for
  later, and hiding too much is the safe error.
- Properties out of their schema position are ignored, so a document that puts `w:rPr`
  after a run's text shows that text. Such a document breaks the schema; how Word treats
  it was not checked.
- Other ways to hide text are not detected: white text on a white background, tiny font
  sizes, text outside the page. A program that needs those must look at formatting itself.
- Text in the code of a complex field is treated the same way: Word shows the field's
  result, so a `w:t` between `fldChar begin` and `separate` is left out and flagged
  ([ADR 0003](0003-edits-refuse-what-they-would-move.md)).
- Reading properties costs about 5% of the time to open a document.
