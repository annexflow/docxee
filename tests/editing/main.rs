//! Reading and editing documents: block structure, text, replacement, formatting,
//! paragraph styles, pictures, new documents from Markdown and what an edit leaves
//! untouched.

mod batch;
mod blocks;
mod compare;
mod fixture;
mod format;
mod hidden;
mod inline;
#[cfg(feature = "markdown")]
mod markdown;
mod picture_edges;
mod pictures;
mod replace;
mod roundtrip;
mod styles;
