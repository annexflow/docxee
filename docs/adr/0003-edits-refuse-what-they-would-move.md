# ADR 0003: An edit changes the text it names, or is refused

- **Status:** accepted
- **Date:** 2026-12-02

## Context

`replace_text` finds a fragment in a paragraph's text and writes the replacement into the
run where the fragment starts, removing the rest of the fragment from the runs after it.
A paragraph holds more than text, though: symbols (`w:sym`), note references, pictures,
formulas, permission ranges, page breaks, hyperlinks, ruby and smart tags. None of them
contributes characters, so a fragment that spans one says nothing about it. Before this
decision such content stayed where it was, which put it after the new text: "Price ±5
units" with "Price 5" replaced became "Cost: 7±", a footnote mark jumped to the end of the
sentence, a page break became a line break, and a hyperlink was deleted or stretched over
neighbouring words.

Two more things made an edit change what it did not name. The text kept around the
fragment in a reused `w:t` went through the same split as the replacement, so a literal
tab or line feed there became a `w:tab` or `w:br`. And the code of a complex field, between
`fldChar begin` and `separate`, was read as text although Word shows the field's result.

## Options considered

1. **Leave such content where it is.** What the crate did. The edit succeeds and the
   document silently means something else.
2. **Delete it with the fragment.** Notes, pictures and links disappear without a word.
3. **Show it in the text as placeholder characters** (U+FFFC for an object, say) that the
   replacement must repeat to keep it. A caller could then move or drop such content on
   purpose, but every caller would have to handle the placeholders, and one that does not
   would delete content or write the placeholder into the document.
4. **Refuse the edit with a code that names what is in the way.** The caller splits the
   edit around it, which it can do without knowing what the content is.

## Decision

Option 4, with these details:

- Between a fragment's ends only runs, their properties, text items and marks that Word
  rewrites anyway (`w:proofErr`, `w:lastRenderedPageBreak`) may lie. A field character,
  bookmark, comment, permission range or the start of a wrapper refuses the edit with its
  own boundary; anything else, including elements docxee does not know, refuses it as
  `cuts_inline_content`.
- A fragment whose ends sit in different hyperlinks, smart tags, custom XML, ruby parts,
  fields, content controls or tracked changes cuts that boundary. A fragment in
  `mc:AlternateContent` is refused: only the branch the text comes from could change. An
  element docxee does not know that holds one end of the fragment but not the other
  refuses it as `cuts_inline_content`, whichever end it holds.
- A page or column break, or a break that clears floating objects, reads as a line feed
  like any `w:br` but may not be part of a fragment, since it would be written back as a
  plain `w:br`.
- `w:noBreakHyphen` reads as U+2011 and a U+2011 in a replacement is written as one: it
  has a character, so it is text rather than content. `w:sym` stays content: its character
  is a code point in the font's private area, not text.
- The text around the fragment in the `w:t` elements it touches is kept as written. Only
  the replacement is split into `w:t`, `w:tab`, `w:br` and `w:noBreakHyphen`. A touched
  element that holds anything but text, such as an XML comment, refuses the edit as
  `cuts_inline_content`: it is written anew or removed, and what it holds would go with
  it. Formatting refuses the same for a `w:t` it splits.
- The code of a complex field is left out of the text and flagged like hidden text
  ([ADR 0002](0002-hidden-text.md)). The fields open where each paragraph starts are
  recorded while indexing, since a field can begin in one paragraph and end in another.
- After an edit the paragraph must read as the text before the fragment, the
  replacement, and the text after it. Otherwise the edit is refused as `malformed_block`.
  This catches what the rules above miss, such as run properties out of place that an
  edit would move into place.

## Consequences

- Some edits that used to succeed are refused; the caller makes one edit on each side
  of the content in the way.
- A new boundary code is a new refusal a caller may meet. `Boundary` is
  `#[non_exhaustive]`, and every code is listed in `error.rs`.
- Option 3 stays open as a later, opt-in API for callers that want to move content on
  purpose.
- Formatting (`format_text`) follows the same rule for what formatting would move, and it
  moves nothing: bookmarks, comment ranges, permission ranges, page and column breaks and
  the edges of hyperlinks, smart tags, custom XML and bidirectional embeddings may lie
  between its ends, and their runs are formatted in place. Fields, content controls,
  tracked changes, ruby, alternate content, hidden text, content that is not text and
  elements docxee does not know still refuse it, at either end of the fragment.
- An edit is refused, with `cuts_tracked_change`, when the properties it would change
  are a tracked change of formatting: formatting a run whose `w:rPr` holds `w:rPrChange`,
  and setting the style of a paragraph whose `w:pPr` holds `w:pPrChange`. Such a change
  keeps the properties as they were before it, whole, so rejecting it would undo the edit
  too, and accepting it would show the edit as part of the reviewer's change. Writing the
  new value into the recorded properties as well, or dropping the change, would alter a
  review that docxee, which does not track its own edits, took no part in. A tracked
  change of the paragraph mark's formatting (`w:rPrChange` in the paragraph's `w:rPr`)
  records no style and does not refuse one.
- Text in a field's code is no longer searchable. Documents with nested fields, such as
  mail-merge templates, now report hidden text, since the inner field's result sits in the
  outer field's code.
