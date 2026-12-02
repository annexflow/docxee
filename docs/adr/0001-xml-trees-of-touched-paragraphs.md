# ADR 0001: Edit DOCX through XML trees of the touched paragraphs only

- **Status:** accepted
- **Date:** 2026-12-02

## Context

The first consumer is a backend where an AI agent edits DOCX files that users upload:
contracts, reports, forms. A user who asks to change one sentence expects the rest of the
document to come back exactly as it was, including formatting the agent never looked at.
The library has to live next to Rust services, so it has to be a compiled library with no
runtime of its own.

## Options considered

1. **Existing Rust crates with a document model.** A spike on 2026-12-02 tried `rdocx`
   0.17.0 and `betteroffice-docx` 0.6.0 on a corpus of Word, Cocoa and generated documents.
   Both write the whole main part back from their model on any structural edit, and
   untouched paragraphs lost formatting their models do not represent.
2. **Libraries in C, C++ or Go.** No mature open-source library edits DOCX losslessly;
   the ones that exist are converters or generators.
3. **Python (`python-docx`).** It keeps the XML tree and would work, but it brings a Python
   runtime and a process boundary next to a Rust service.
4. **Our own crate on an XML tree.** The ZIP container through `zip`, the XML an edit
   touches through the mutable tree of `xot`, and `quick-xml` for streaming.

## Decision

Option 4.

- The package keeps the source archive. Saving copies untouched entries without
  decompressing them and writes only the parts an edit changed.
- The main part is indexed, not parsed into a tree: one `quick-xml` pass straight from the
  decompressor records the block structure and each paragraph's byte range, namespace
  scope and text, so the part is never in memory whole. An edit streams out the one paragraph it changes, parses
  it with `xot` inside a wrapper that declares the inherited namespaces, and writes it
  back; saving splices the edited paragraphs into the streamed original bytes, so every
  other paragraph keeps its bytes.
- A first version kept a `xot` tree of the whole main part. On a 39 MiB main part it took
  973 ms and a peak of 1.18 GiB to open and held 597 MiB; the streamed index takes 90 ms,
  a peak of 16 MiB and holds 13 MiB ([performance](../performance.md)).
- Namespaces are resolved by the scanner itself, with a cache of the few prefixes Word
  uses, and attributes are checked in one pass that does not allocate.
- In the spike, `xot` reparsed and reserialized the main part and styles of 9 of 9 corpus
  files with no element, attribute or text lost; the bytes differed only where XML allows
  (`<a></a>` as `<a/>`, references as characters). That now applies to edited paragraphs
  only.
- docxee serializes the tree itself instead of using `xot`'s serializer, which writes tab,
  line feed and carriage return in attribute values literally. A conforming parser turns
  those into spaces, and Word keeps line breaks in attributes such as picture descriptions.
- The streaming pass checks nesting depth, refuses DTDs and checks attributes and
  references, so that a paragraph it accepts also parses as a tree. In the spike, `xot`
  took 38 seconds on a part nested 200,000 levels deep.
- Part sizes are checked against the archive directory before decompression, and reading
  stops one byte past the declared size, so a header that understates the size cannot
  drive decompression past the limit.

## Consequences

- A document in memory costs its archive plus the index, which is mostly paragraph text.
- An edit decompresses the main part up to the paragraph it changes, and saving
  decompresses it once more; both take milliseconds even for very large documents.
- Byte-level differences are limited to edited paragraphs and the normalizations above.
  Tests compare packages part by part with an independent parser, and compare the bytes
  around an edited paragraph, to hold that line.
- The text read while streaming and the text read from a paragraph's tree must agree; both
  follow one list of hidden elements, and a test compares them.
- `xot` 0.31 depends on `genawaiter`, whose build-time macro crate `proc-macro-error` is
  unmaintained (RUSTSEC-2024-0370). It leaves no code in the library; `deny.toml` carries
  a dated exception until `xot` moves off it.
- Strict OOXML documents open with the strict WordprocessingML namespace; parts in UTF-16,
  which OPC allows and Word does not write, are refused.
