mod document;
mod index;
mod schema;

pub use index::{CodeIndex, CodeIndexWriter, IndexError, SearchHit};
pub use schema::{CodeSearchFields, build_schema};
