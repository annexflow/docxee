# Test fixtures

All fixtures are made for this repository and fall under its licence.

## `word-like/`

The parts of a Word-style document, kept as readable files and zipped by the tests
(`tests/editing/fixture.rs`), every entry with a fixed time and an extended timestamp field
that a save must keep. The main part, `word/document.xml`, puts one structure that a
text replacement must respect into each paragraph:

| Address | What it holds |
|---|---|
| `p1` | title style, plain and bold runs, `w14` paragraph IDs |
| `p2` | a bookmark around `15 days` |
| `p3` | a complex field (`PAGEREF`) with result `4` |
| `p4` | a simple field with result `1 760` |
| `p5` | bold run, hyperlink, italic run |
| `p6` | an inline content control around `ACME Ltd` |
| `p7` | a tracked deletion and insertion |
| `p8` | a comment range |
| `p9` | tab, line break, spelling markers, a text box in `mc:AlternateContent`, a picture whose description holds `&#10;` and `&#9;` |
| `t1` | a table with a merged cell, a row inside a content control, and a nested table |
| `sdt1` | a block-level content control with two paragraphs |
| `p10` | a paragraph inside `w:customXml` |
| `p11` | repeated and overlapping fragments |
| `p12` | an empty paragraph |
| `p13` | runs hidden directly and by a character style, one shown again by `w:val="0"`, a tracked formatting change and a hidden paragraph mark that hide nothing |
| `p14` | a paragraph whose style hides its runs, one shown again by `w:val="false"` |

The root element declares namespaces that the body never uses, as Word does, with
`mc:Ignorable` naming some of them. `word/styles.xml` defines the hiding styles
`HiddenNote` (character) and `HiddenPara` (paragraph).

## `textutil/`

DOCX files that macOS writes, made from the HTML files next to them:

```sh
textutil -convert docx -output contract-ru.docx contract-ru.html
textutil -convert docx -output report-en.docx report-en.html
```

The Cocoa writer turns HTML tables into plain paragraphs, so these files cover another
producer's markup and non-Latin text, not tables.
