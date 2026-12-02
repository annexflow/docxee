//! Prints every block of a DOCX file with its address and text.
//!
//! ```sh
//! cargo run --example outline -- contract.docx
//! ```

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args()
        .nth(1)
        .ok_or("usage: outline <file.docx>")?;
    let document = docxee::Document::open(std::fs::read(path)?)?;
    for block in document.blocks() {
        println!("{:<16} {:?}", block.address().to_string(), block.text());
    }
    Ok(())
}
