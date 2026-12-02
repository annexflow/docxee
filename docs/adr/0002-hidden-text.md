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

Option 3. A run is hidden by the first of these that says anything: its own `w:vanish` or
`w:specVanish`, its character style, its paragraph's style (or the default paragraph
style), the document defaults; style values follow `w:basedOn`. `w:val="0"`, `"false"` and
`"off"` turn hiding off. `w:vanish` in a paragraph's own run properties hides only the
paragraph mark and is ignored, as is the old formatting kept in `w:rPrChange`.

## Consequences

- Hidden text cannot be found, searched or replaced. A replacement that spans a hidden run
  leaves it in place; it is never deleted or rewritten.
- `w:vanish` is a toggle property in OOXML: a character style turning it on over a
  paragraph style that turns it on would cancel out. docxee reads it as a plain switch,
  which is how Word writes it; a document relying on the toggle would show its hidden text.
- Other ways to hide text are not detected: white text on a white background, tiny font
  sizes, text outside the page. A program that needs those must look at formatting itself.
- A malformed `styles.xml` now refuses the document on open, since hidden text could not be
  told apart without it.
