//! Reading and editing documents: block structure, tables, text and its extraction,
//! replacement, filling empty blocks, formatting, paragraph styles, pictures, deleted
//! blocks, tracked changes and recording them, new documents from Markdown and what an
//! edit leaves untouched.

mod batch;
mod block_styles;
mod blocks;
mod compare;
mod delete;
mod extract;
mod fill;
mod fixture;
mod format;
mod hidden;
mod inline;
#[cfg(feature = "markdown")]
mod insert;
#[cfg(feature = "markdown")]
mod markdown;
mod picture_edges;
mod pictures;
mod replace;
mod roundtrip;
mod rows;
mod styles;
mod tables;
mod tracked;
mod tracking;
