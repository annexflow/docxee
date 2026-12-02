//! Writes a DOCX file from a Markdown file and prints its blocks with their addresses.
//!
//! ```sh
//! cargo run --features markdown --example markdown -- notes.md notes.docx
//! ```

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    let (Some(input), Some(output)) = (args.next(), args.next()) else {
        return Err("usage: markdown <in.md> <out.docx>".into());
    };
    let document = docxee::Document::from_markdown(&std::fs::read_to_string(input)?)?;
    for block in document.blocks() {
        println!("{:<16} {:?}", block.address().to_string(), block.text());
    }
    std::fs::write(output, document.save()?)?;
    Ok(())
}
