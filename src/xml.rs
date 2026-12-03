//! XML of parts: a streaming scanner for reading and indexing, and a serializer for the
//! elements an edit rebuilds as trees.

mod scan;
mod serialize;

pub(crate) use scan::{
    Binding, MC, Namespaces, ScanError, Scanned, Scanner, Space, reference_char,
    skip_byte_order_mark,
};
pub(crate) use serialize::{escape_attribute, escaped_attribute_len, write_node};
