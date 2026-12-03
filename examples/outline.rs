//! Prints every block of a DOCX file with its address and text, and where each table
//! cell sits in its table's grid.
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
        let grid = match block.grid() {
            Some(place) if place.continues_above() => " [continues the cell above]".to_owned(),
            Some(place) => format!(
                " [column {}, {} wide, {} high]",
                place.column(),
                place.column_span(),
                place.row_span()
            ),
            None => String::new(),
        };
        println!(
            "{:<16} {:?}{grid}",
            block.address().to_string(),
            block.text()
        );
    }
    Ok(())
}
