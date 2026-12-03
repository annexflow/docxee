//! Prints the text of a document as `docxee::extract_text` writes it.
//!
//! ```sh
//! cargo run --example extract -- file.docx
//! ```

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let path = std::env::args().nth(1).ok_or("usage: extract FILE.docx")?;
    let bytes = std::fs::read(path)?;
    let out = std::io::BufWriter::new(std::io::stdout().lock());
    let extracted = docxee::extract_text(&bytes, &docxee::Limits::default(), out)?;
    if extracted.has_hidden_text() {
        eprintln!("\nThe document holds text that Word does not show; it is left out.");
    }
    Ok(())
}
