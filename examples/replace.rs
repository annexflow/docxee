//! Replaces a fragment of text inside one block of a DOCX file.
//!
//! ```sh
//! cargo run --example replace -- contract.docx edited.docx p2 "15 days" "30 days"
//! ```

use std::error::Error;

fn main() -> Result<(), Box<dyn Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [input, output, address, fragment, replacement] = args.as_slice() else {
        return Err(
            "usage: replace <in.docx> <out.docx> <address> <fragment> <replacement>".into(),
        );
    };
    let mut document = docxee::Document::open(std::fs::read(input)?)?;
    document.replace_text(&address.parse()?, fragment, replacement)?;
    std::fs::write(output, document.save()?)?;
    Ok(())
}
