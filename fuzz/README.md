# Fuzzing

Fuzz targets for [cargo-fuzz](https://github.com/rust-fuzz/cargo-fuzz). Each feeds docxee
input nobody wrote for it and checks what the crate promises of any input it accepts. This
directory is a crate and workspace of its own, and the published package leaves it out.

| Target | Input | `-max_len` |
|---|---|---|
| `open_bytes` | any bytes, opened as a document, then a few edits of its first paragraphs and its first row, and fills of its first empty paragraphs and cells, alone and in a batch | 65536 |
| `open_main_part` | any bytes as the main part of the Word-style fixture, whose other parts stay valid, so that the input reaches the index, hidden text, namespaces and the paragraph trees of edits; then the edits of `open_bytes` | 32768 |
| `edits` | a fixture and a sequence of edits, fills among them, each alone or in a batch, naming blocks of the outline, empty ones among them, and fragments cut from their text, with tracking turned on and off between them | 4096 |
| `markdown` | any text, written as a new document from Markdown | 20480 |

Every document opens and is written under small limits (`limits` in `src/lib.rs`). A
document that opens or is written must read the same through every reading method, save,
and open again from the saved bytes with the same outline, block texts, paragraph styles and
text (`Reading` and `check_saved`), where only a paragraph has a style. After an edit that
applies, the revision moves by one and the saved document reads as the edited one; an edit
that is refused leaves the revision, the reading and the saved bytes as they were
(`Session::edit`). Formatting, a paragraph style and pictures leave the text as it was, a
style set alone is the style of every paragraph of its block, a replacement or a fill keeps
the outline and its block reads as replaced or filled, and a new row is an empty row of the
outline. While tracking, every edit made alone but a replacement is refused. A panic, a
failed check, a timeout and running out of memory are all findings.

## Running

Fuzzing needs a nightly compiler and cargo-fuzz. From the repository root:

```sh
cargo install cargo-fuzz --locked
fuzz/seed.sh
cargo +nightly fuzz run open_bytes -- -max_len=65536 -rss_limit_mb=2048 -timeout=10 -max_total_time=600
```

`fuzz/seed.sh` fills `fuzz/corpus/<target>`, which git ignores, from the fixtures, their
main parts and the repository's Markdown. `DOCXEE_CORPUS=~/docx-corpus fuzz/seed.sh` adds
the `.docx` files of a directory, as for the round-trip tests; documents whose licence
keeps them out of the repository stay in the ignored corpus. The `edits` target embeds the
fixtures, so its corpus starts empty.

`-jobs=4 -workers=4` after `--` runs four processes. AddressSanitizer is on by default and
guards the unsafe code of the dependencies, such as the deflate decoder; docxee has none,
and `-s none` before the target name runs more inputs a second without it.

A finding is saved under `fuzz/artifacts/<target>/`.
`cargo +nightly fuzz tmin <target> <file>` minimizes it and
`cargo +nightly fuzz run <target> <file>` replays it. A finding that is a bug of the crate
is fixed with a regression test in `tests/`, not only the artifact.

CI builds the targets and runs each for a minute from the seeded corpora (the `fuzz` job
of `.github/workflows/ci.yml`), so that they keep compiling.
