# ADR 0004: Every kind of edit goes through one editing core

- **Status:** accepted
- **Date:** 2026-12-02

## Context

docxee edits text inside a paragraph, and nothing else. The plan in the README adds
formatting of a fragment, paragraph styles, pictures, blocks written from Markdown,
tables and tracked changes. Each of them needs some of the same things:

- changing a paragraph through its tree, with the checks `replace_text` makes: the tree
  reads as the index does, and afterwards the paragraph reads as the edit says;
- writing parts other than the main part: `styles.xml` for a style that is missing, a
  new media part, its relationship and its content type;
- undoing all of it when a later edit of a batch is refused.

Before this decision `replace_text` did all of that inline, and saving could write only
the main part anew.

## Options considered

1. **Each feature brings what it needs.** The first feature to need a part written adds
   the code, and the next one adapts it. Features built at the same time would each
   build their own, with their own rules for undo and refusal.
2. **A document model that every feature edits.** Rejected in
   [ADR 0001](0001-xml-trees-of-touched-paragraphs.md): it loses what it does not model
   and holds the whole main part.
3. **One editing core, built before the features.** A paragraph edit and a part edit
   each have one path, used by every kind of edit.

## Decision

Option 3:

- **A paragraph edit is one call.** `Document::edit_paragraph` parses the paragraph's
  current XML, checks that it reads as the index does, hands the tree to the edit,
  checks that the paragraph then reads as the edit says, writes it, and records what it
  overwrote. `replace_text` is the first edit built on it. Formatting, paragraph styles
  and inline pictures are the next.
- **Other parts are edited whole.** Styles, relationships, content types and media are
  small, so an edit replaces such a part's bytes in memory, and a name the package lacks
  is a new part. The main part is never held whole (`AGENTS.md`, rule 3): reading or
  writing it as a part is refused, since a relationship of a hostile document can name
  it. A part edit that would make the package break the limits it was opened with is
  refused, so that the saved file opens again. Every such refusal is
  `EditError::UnusablePart`.
- **The package writes several parts.** A replaced part keeps its place, time and
  permissions in the archive. A new part comes after the last entry. Every other entry
  is copied as it was stored.
- **A batch records paragraphs and parts alike.** Its journal holds what each edit
  overwrote, of either kind, and undoes it latest first.
- **A new kind of edit** is a method of `Document`, a variant of `Edit` with a
  constructor, and refusals with codes of their own. The method runs the edit through
  `Document::run_alone`, as a batch of one, so that an edit of several steps that is
  refused halfway leaves nothing behind.

What the core does not do:

- **It does not reread the styles.** The index reads every paragraph through the styles
  as they were on open, so an edit of `styles.xml`, or of the relationship that names
  it, must not change which text a style hides; such an edit refuses instead.
- **It does not follow field characters across paragraphs.** A paragraph edit is checked
  for its own text, but the index records the fields open where each later paragraph
  starts, so an edit that would add or remove a field character refuses instead.
- **It does not remove parts.** A part an edit no longer needs stays in the package.
- **It does not hold paragraph edits to the limits.** The main part counts at its
  original size, so a long replacement can grow it past `Limits::max_part_bytes`.

Inserting and deleting blocks is not decided here, because no edit of this decision
needs it. It changes the block structure, so it has to keep these:

- addresses of the blocks before the edit do not change, and the revision moves;
- an untouched paragraph keeps its bytes, and the main part is never held whole;
- a refused batch leaves the block structure as it was.

## Consequences

- Formatting, paragraph styles, the Markdown writer and pictures use this core and can
  be built side by side. Inserting blocks, tables and tracked changes come after them,
  in that order.
- Until a feature uses part edits, the code for them is used only by its tests. The
  compiler holds it to that: each item carries an `expect(dead_code)`, which becomes a
  warning, refused by CI, once a feature uses that item, and is removed then.
- Every kind of paragraph edit gets the same refusals for a paragraph that does not
  parse or reads differently as a tree, and the same undo.
