#!/bin/sh
# Seeds the corpora of the fuzz targets, in `fuzz/corpus/<target>`, which git ignores:
#
# - `open_bytes`: the fixtures as DOCX files;
# - `open_main_part`: their main parts;
# - `markdown`: the repository's Markdown files and the fixtures' HTML;
# - `edits`: nothing, since the target embeds the fixtures and its input only chooses one.
#
# When `DOCXEE_CORPUS` names a directory of `.docx` files, as for the round-trip tests,
# they and their main parts are added too. Needs `zip` and `unzip`.
set -eu

fuzz="$(cd "$(dirname "$0")" && pwd)"
root="$(dirname "$fuzz")"
corpus="$fuzz/corpus"
mkdir -p "$corpus/open_bytes" "$corpus/open_main_part" "$corpus/markdown" "$corpus/edits"

# The Word-style fixture is kept as readable files; zip them as a DOCX.
rm -f "$corpus/open_bytes/word-like.docx"
(
    cd "$root/tests/fixtures/word-like"
    zip -q -X -r "$corpus/open_bytes/word-like.docx" '[Content_Types].xml' _rels docProps word \
        -x '*.DS_Store'
)
cp "$root/tests/fixtures/word-like/word/document.xml" "$corpus/open_main_part/word-like.xml"

for docx in "$root"/tests/fixtures/textutil/*.docx ${DOCXEE_CORPUS:+"$DOCXEE_CORPUS"/*.docx}; do
    [ -f "$docx" ] || continue
    name="$(basename "$docx" .docx)"
    cp "$docx" "$corpus/open_bytes/$name.docx"
    # A document whose main part has another name adds no main part.
    if ! unzip -p "$docx" word/document.xml >"$corpus/open_main_part/$name.xml" 2>/dev/null; then
        rm -f "$corpus/open_main_part/$name.xml"
    fi
done

for text in "$root"/*.md "$root"/docs/*.md "$root"/docs/adr/*.md "$root"/tests/fixtures/*.md \
    "$root"/tests/fixtures/textutil/*.html; do
    [ -f "$text" ] && [ ! -L "$text" ] || continue
    relative="${text#"$root"/}"
    cp "$text" "$corpus/markdown/$(printf '%s' "$relative" | tr / -)"
done
