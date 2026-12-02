//! Test documents: files in `tests/fixtures` and an optional external corpus.

use std::io::{Cursor, Write};
use std::path::{Path, PathBuf};

use zip::write::{FullFileOptions, SimpleFileOptions};

/// Environment variable naming a directory of extra `.docx` files to run the round-trip
/// tests over, such as documents whose licence keeps them out of this repository.
pub const CORPUS_VARIABLE: &str = "DOCXEE_CORPUS";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

/// The Word-style fixture, zipped from the readable parts in `tests/fixtures/word-like`.
pub fn word_like() -> Vec<u8> {
    zip_directory(&fixtures().join("word-like"))
}

/// A DOCX written by macOS `textutil` from the HTML file of the same name.
pub fn textutil(name: &str) -> Vec<u8> {
    let path = fixtures().join("textutil").join(name);
    std::fs::read(&path).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every fixture of this repository.
pub fn bundled() -> Vec<(String, Vec<u8>)> {
    vec![
        ("word-like".to_owned(), word_like()),
        (
            "textutil/contract-ru.docx".to_owned(),
            textutil("contract-ru.docx"),
        ),
        (
            "textutil/report-en.docx".to_owned(),
            textutil("report-en.docx"),
        ),
    ]
}

/// Every `.docx` of the external corpus, if one is configured.
pub fn corpus() -> Vec<(String, Vec<u8>)> {
    let Some(directory) = std::env::var_os(CORPUS_VARIABLE) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = std::fs::read_dir(&directory)
        .expect("the corpus directory is readable")
        .map(|entry| entry.expect("a directory entry").path())
        .filter(|path| {
            path.extension()
                .is_some_and(|extension| extension == "docx")
        })
        .collect();
    paths.sort();
    paths
        .into_iter()
        .map(|path| {
            let bytes = std::fs::read(&path).expect("a corpus file is readable");
            (path.display().to_string(), bytes)
        })
        .collect()
}

/// Every fixture, then every document of the external corpus.
pub fn all() -> Vec<(String, Vec<u8>)> {
    let mut documents = bundled();
    documents.extend(corpus());
    documents
}

/// Zips a directory tree, `[Content_Types].xml` first as Word writes it. Every entry has
/// a modification time and an extended timestamp field, as archives made on macOS do, so
/// that a save that drops either shows.
fn zip_directory(root: &Path) -> Vec<u8> {
    let mut names = Vec::new();
    collect(root, root, &mut names);
    names.sort_by_key(|name| (name != "[Content_Types].xml", name.clone()));
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let time = zip::DateTime::from_date_and_time(2026, 12, 2, 10, 30, 0).expect("a valid time");
    let mut options = FullFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated)
        .last_modified_time(time);
    // Info-ZIP extended timestamp: the modification time, 2026-12-02 10:30 UTC.
    let mut timestamp = vec![1];
    timestamp.extend_from_slice(&1_796_207_400_u32.to_le_bytes());
    options
        .add_extra_field(0x5455, timestamp, false)
        .expect("a valid extra field");
    for name in names {
        let bytes = std::fs::read(root.join(&name)).expect("a fixture file is readable");
        writer
            .start_file(name, options.clone())
            .expect("an entry starts");
        writer.write_all(&bytes).expect("an entry is written");
    }
    writer
        .finish()
        .expect("the archive is finished")
        .into_inner()
}

fn collect(root: &Path, directory: &Path, names: &mut Vec<String>) {
    for entry in std::fs::read_dir(directory).expect("a fixture directory is readable") {
        let path = entry.expect("a directory entry").path();
        if path.is_dir() {
            collect(root, &path, names);
        } else if path.file_name().is_some_and(|name| name != ".DS_Store") {
            let relative = path.strip_prefix(root).expect("inside the root");
            let name = relative
                .components()
                .map(|component| component.as_os_str().to_string_lossy())
                .collect::<Vec<_>>()
                .join("/");
            names.push(name);
        }
    }
}

/// `docx` with the part `name` holding `bytes`, added when it has no such part.
pub fn with_part(docx: &[u8], name: &str, bytes: &[u8]) -> Vec<u8> {
    let mut parts = crate::compare::parts(docx);
    parts.insert(name.to_owned(), bytes.to_vec());
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in parts {
        writer.start_file(name, options).expect("an entry starts");
        writer.write_all(&bytes).expect("an entry is written");
    }
    writer
        .finish()
        .expect("the archive is finished")
        .into_inner()
}

/// A DOCX around `body`, with `styles` as its styles part when given, which the main
/// part's relationships name as `styles_target`. The root declares `w`, `mc` and `x`
/// (bound to `urn:x`, ignorable).
pub fn with_body(body: &str, styles: Option<&str>, styles_target: &str) -> Vec<u8> {
    const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
    let document = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<w:document xmlns:w="{w}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" "#,
            r#"xmlns:x="urn:x" mc:Ignorable="x"><w:body>{body}</w:body></w:document>"#
        ),
        w = W,
        body = body
    );
    let relationships = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">"#,
            r#"<Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="{target}"/>"#,
            r#"</Relationships>"#
        ),
        target = styles_target
    );
    let mut parts: Vec<(String, Vec<u8>)> = vec![
        (
            "[Content_Types].xml".to_owned(),
            br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="xml" ContentType="application/xml"/></Types>"#.to_vec(),
        ),
        (
            "_rels/.rels".to_owned(),
            br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.to_vec(),
        ),
        ("word/document.xml".to_owned(), document.into_bytes()),
        (
            "word/_rels/document.xml.rels".to_owned(),
            relationships.into_bytes(),
        ),
    ];
    if let Some(styles) = styles {
        let styles = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?><w:styles xmlns:w="{W}" xmlns:x="urn:x">{styles}</w:styles>"#
        );
        parts.push(("word/styles.xml".to_owned(), styles.into_bytes()));
    }
    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for (name, bytes) in parts {
        writer.start_file(name, options).expect("an entry starts");
        writer.write_all(&bytes).expect("an entry is written");
    }
    writer
        .finish()
        .expect("the archive is finished")
        .into_inner()
}
